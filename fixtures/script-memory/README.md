# Script memory

`header.txt` names the pin, the default limit, and the comparisons the executor test records. `grow.lua` is the resize that cannot fit. `pair.lua` is two scripts from one image. `host.lua` calls `ll.GetMemoryLimit`, `ll.SetMemoryLimit`, `ll.GetFreeMemory` and `ll.GetUsedMemory`. `digest.sha256` is SHA-256 over those four files in that order. `tools/memory-oracle` reads the pin and writes them. The Rust test runs the three sources and compares the integers.

Phlox records `llGetMemoryLimit` as 131072 and `llSetMemoryLimit` as 1 only for that value. Its `MemoryCalc` byte count is a different account and is not compared. YEngine's default `ScriptHeapSize` is 1024 shifted left by 10, and that heap is not compared.
