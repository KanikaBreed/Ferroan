# `slua.expanded-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `slua.expanded-bytes` | 536,870,912 bytes (512 MiB) | `xtask/src/slua_conformance.rs` | hard | no | No C# counterpart. The archive listing is read and summed before `tar` unpacks anything, so an archive that would expand past this is refused before a member is written. The pinned tree is 22.8 MiB over its 2,956 files. |
