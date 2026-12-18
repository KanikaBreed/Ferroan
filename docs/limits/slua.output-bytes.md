# `slua.output-bytes`

| id | value | where | soft or hard | configurable | C# at the pin |
| --- | --- | --- | --- | --- | --- |
| `slua.output-bytes` | 64 MiB per captured stream | `xtask/src/slua_conformance.rs` | hard | no | No C# counterpart. One doctest run's stdout and stderr are each read through a capped reader as the child writes them, so neither captured file grows past the cap, and a run past it is reported with the bytes consumed on every exit path: the child is stopped by handle while it runs, and a child that exits between two polls is still caught, because both streams are drained to the end before the run is read and its exit does not hide the overrun. The full doctest run writes under 1 KiB. |
