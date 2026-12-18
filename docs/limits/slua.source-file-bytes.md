# `slua.source-file-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `slua.source-file-bytes` | 16,777,216 bytes (16 MiB) | `xtask/src/slua_conformance.rs` | hard | no | No C# counterpart. The fingerprint walk reads every file of the given tree to hash it, so one file past this is refused while the tree is enumerated and again while it is read; a directory that is not the pin cannot exhaust memory through the walk. The largest file in the pinned tree is 1,273,247 bytes. |
