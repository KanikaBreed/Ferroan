# script-link

A separate binary that depends on `ferroan-scripting` and runs `return 40 + 2` on the script thread.

The scripting crate publishes the engine as one static library (`ferroan_slua`) plus the system libraries for the target. This binary does not name those archives. Linking it is the check that a downstream crate inherits them.

Linux is where that link is run. The macOS and Windows archive names are selected in the scripting build and are not linked on this host.
