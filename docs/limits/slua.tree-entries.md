# `slua.tree-entries`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `slua.tree-entries` | 32,768 entries | `xtask/src/slua_conformance.rs` | hard | no | No C# counterpart. The fingerprint walk counts every directory entry it visits, files and directories alike, and refuses past this while it enumerates, before the list is built or a file is read. The walk is iterative, so the cap also bounds the stack a deeply nested tree would otherwise need. The pinned tree holds 2,956 files in 193 directories. |
