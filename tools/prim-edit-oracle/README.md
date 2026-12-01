# Prim appearance oracle

`cargo xtask prim-edit generate` writes [fixtures/prim-edit](../../fixtures/prim-edit/README.md). `cargo xtask prim-edit verify` repeats the observations and checks the digest and the pin. The runner builds `OpenSim.Region.Framework` from a clean scratch checkout at the revision in [REFERENCES.md](../../docs/REFERENCES.md). The reference checkout is not modified.

Each case calls one method on a part that has no parent group. `UpdateTextureEntry`, `UpdateShape` and the `Material` setter throw `NullReferenceException` after the fields are stored, when they touch `ParentGroup`. The oracle records the fields after that throw. `GetNumberOfSides`, `ReadInUpdateExtraParam` and `ClickAction` do not need a parent.
