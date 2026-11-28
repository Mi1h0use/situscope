# EuroScope plugin SDK

The bridge DLL needs two files from the EuroScope plugin development kit:

- `EuroScopePlugIn.h`
- `EuroScopePlugInDll.lib`

They ship with EuroScope, in the `PlugInEnvironment` folder of the
installation (typically `C:\Program Files (x86)\EuroScope\PlugInEnvironment`).
Copy both into this folder, or point CMake elsewhere with
`-DEUROSCOPE_SDK_DIR=<folder>`.

Without them the build still succeeds but only produces the portable bridge
code and its tests, not the DLL.
