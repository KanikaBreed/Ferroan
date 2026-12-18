# `sculpt-j2k.stock-files`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `sculpt-j2k.stock-files` | 512 files | `xtask/src/sculpt_j2k.rs` | hard | no | No C# counterpart: the pin decodes whatever `TexturesAssetSet` holds, however many codestreams it holds. `cargo xtask sculpt-j2k` refuses a stock directory holding more than this many `.j2c` files rather than decoding a prefix of it, so a pin that adds textures fails the run instead of silently narrowing the record it commits. The pin ships 51. |