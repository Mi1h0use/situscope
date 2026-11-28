cmake_minimum_required(VERSION 3.20)

# Static C runtime on MSVC, so the plugin DLL needs no redistributable.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

project(SituscopeBridge VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

if(MSVC)
  add_compile_options(/W4 /utf-8)
else()
  add_compile_options(-Wall -Wextra -Wpedantic)
endif()

find_package(Threads REQUIRED)

# Everything that does not need EuroScope: builds and is tested on any OS.
add_library(situ_bridge_core STATIC
  src/protocol/messages.cpp
  src/protocol/messages.h
  src/net/server.cpp
  src/net/server.h
)
target_link_libraries(situ_bridge_core PUBLIC Threads::Threads)
if(WIN32)
  target_link_libraries(situ_bridge_core PUBLIC ws2_32)
endif()

add_executable(fixture_gen tests/fixture_gen.cpp)
target_link_libraries(fixture_gen PRIVATE situ_bridge_core)

add_executable(protocol_test tests/protocol_test.cpp)
target_link_libraries(protocol_test PRIVATE situ_bridge_core)

add_executable(selftest_server tests/selftest_server.cpp)
target_link_libraries(selftest_server PRIVATE situ_bridge_core)

enable_testing()
add_test(NAME protocol_test COMMAND protocol_test)

# The plugin itself. EuroScope is a 32-bit Windows program, so the DLL must be
# 32-bit too, and it needs the EuroScope plugin SDK (see third_party/euroscope).
set(EUROSCOPE_SDK_DIR "${CMAKE_CURRENT_SOURCE_DIR}/third_party/euroscope"
    CACHE PATH "Folder with EuroScopePlugIn.h and EuroScopePlugInDll.lib")

set(_sdk_ok FALSE)
if(EXISTS "${EUROSCOPE_SDK_DIR}/EuroScopePlugIn.h" AND
   EXISTS "${EUROSCOPE_SDK_DIR}/EuroScopePlugInDll.lib")
  set(_sdk_ok TRUE)
endif()

if(NOT WIN32)
  message(STATUS "Not on Windows: building the portable bridge code and tests only.")
elseif(NOT CMAKE_SIZEOF_VOID_P EQUAL 4)
  message(WARNING "64-bit build: the plugin DLL is skipped. Configure with -A Win32.")
elseif(NOT _sdk_ok)
  message(WARNING "EuroScope SDK not found in ${EUROSCOPE_SDK_DIR}: the plugin DLL is "
                  "skipped.")
else()
  # Version information for the DLL's Properties, filled in from PROJECT_VERSION.
  enable_language(RC)
  configure_file(src/version.rc.in "${CMAKE_CURRENT_BINARY_DIR}/version.rc" @ONLY)

  add_library(SituscopeBridge SHARED
    src/bridge_plugin.cpp
    src/bridge_plugin.h
    "${CMAKE_CURRENT_BINARY_DIR}/version.rc"
  )
  target_include_directories(SituscopeBridge PRIVATE "${EUROSCOPE_SDK_DIR}")
  target_link_libraries(SituscopeBridge PRIVATE
    situ_bridge_core
    "${EUROSCOPE_SDK_DIR}/EuroScopePlugInDll.lib"
  )
  target_compile_definitions(SituscopeBridge PRIVATE
    SITU_BRIDGE_VERSION="${PROJECT_VERSION}"
    _CRT_SECURE_NO_WARNINGS
  )
  # The SDK header is not warning-clean at /W4. It also relies on MSVC's
  # permissive mode, so /permissive- (implied by C++20) must stay off here.
  target_compile_options(SituscopeBridge PRIVATE /W3)
endif()
