# `load oar` console options

`cases.txt` is one already-split `HandleLoadOarConsoleCommand` line per case, generated at the pin named on its first line. `digest.txt` is the SHA-256 of `cases.txt`. `cargo xtask load-oar-options verify` rebuilds both and requires the same bytes.

`ready` logged `Loading archive`. `aborted` is an unresolved `--default-user`: the error is logged and the load does not start. `option` is `OptionException` (a missing value or a bad short bundle) and the load does not start. Floats are en-US `float.Parse` bits after `Math.Clamp` to −359..359. The known user is `11111111-2222-3333-4444-555555555555`.

Regenerate with `cargo xtask load-oar-options generate`. The scene is in-process and the command does not start a region.
