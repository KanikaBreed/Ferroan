# `slua.archive-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `slua.archive-bytes` | 134,217,728 bytes (128 MiB) | `xtask/src/slua_conformance.rs` | hard | no | No C# counterpart: the conformance task is a Ferroan test tool. The download checks the server-declared size with `curl --max-filesize` before it starts, and the file on disk is checked again before `tar` unpacks it. A larger archive is refused. The git archive of the pinned tree is about 26 MB. |
