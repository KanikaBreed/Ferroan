# Prim appearance

`cases.json` is the output of [the prim-edit oracle](../../tools/prim-edit-oracle/README.md) at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. `digest.txt` is the SHA-256 of that file. Twenty-one cases cover a texture colour change, an unchanged texture, a material-id-only texture, a one-sided face compacted to the default, an empty texture entry, hollow and sculpt and mesh side counts, one path cut, flexi on and off, a probe and a short probe that keeps the previous probe, render materials and a short payload that keeps them, a short mesh-flags payload, a click action, and material values 0, 3 and 9.

`cargo test -p ferroan-scene --lib the_prim_edit_fixture_matches_pin9` checks the digest and recomputes each case. Regenerate with `cargo xtask prim-edit generate` and check with `cargo xtask prim-edit verify`. The build uses `.scratch/oracle-sources` and `.scratch/prim-edit-oracle/artifacts`.
