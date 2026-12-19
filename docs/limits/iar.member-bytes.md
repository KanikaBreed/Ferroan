# `iar.member-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `iar.member-bytes` | 1,610,612,736 bytes (1536 MiB) | `crates/ferroan-scene/src/oar/tar.rs` (the shared reader, with the IAR caps) | hard | no | The same value and the same reason as `oar.member-bytes`: above the garbage size a 200-byte header declares, so that short header still reports the pin's short read, and a larger declaration is refused before the body is read, kept or skipped. The Q682 load stores no `assets/` body, but a skipped member's declared size is still charged here. Amended by Q686: the load now keeps one `assets/` body, an `_object.xml` member, and charges it here first and then under the tighter `iar.object-bytes`; every other `assets/` member is still charged here alone. |
