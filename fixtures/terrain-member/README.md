# Terrain-member fixture

`cases.txt` is Pin9 `RAW32.LoadStream` on a generated buffer of 75,759,615 bytes (`4352²·4 − 1`). The file records the pin, the byte count, and the channel edge. Each `baked` line gives the destination scene and its stored height at (0, 0) immediately after a Pin9 terrain load. `digest.txt` is the SHA-256 of `cases.txt`. The buffer is not stored.

Regenerate with `cargo xtask terrain-member generate`. `cargo xtask terrain-member verify` rebuilds the oracle and diffs the files.
