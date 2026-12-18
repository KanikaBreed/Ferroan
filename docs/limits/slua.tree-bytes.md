# `slua.tree-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `slua.tree-bytes` | 536,870,912 bytes (512 MiB) | `xtask/src/slua_conformance.rs` | hard | no | No C# counterpart. The fingerprint walk sums the file lengths it meets while it enumerates and refuses past this before it reads any of them, so a tree that is not the pin cannot make the check read an unbounded amount of disk. The pinned tree is 23,917,162 bytes over its 2,956 files. |
