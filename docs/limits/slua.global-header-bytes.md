# `slua.global-header-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `slua.global-header-bytes` | 4,096 bytes | `xtask/src/slua_conformance.rs` | hard | no | No C# counterpart. The extended header member's records are read through this cap before they are buffered or parsed, so a header past it is refused while the listing is read. The pinned archive's header is 52 bytes (`comment=<pin>`). |
