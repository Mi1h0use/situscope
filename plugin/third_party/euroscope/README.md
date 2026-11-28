# EuroScope plugin SDK

`EuroScopePlugIn.h` and `EuroScopePlugInDll.lib` are the EuroScope plugin
development kit, as shipped in the `PlugInEnvironment` folder of a EuroScope
installation. They are kept unmodified.

To build against a different SDK version, replace both files or point CMake
at another folder with `-DEUROSCOPE_SDK_DIR=<folder>`.
