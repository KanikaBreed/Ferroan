# Map tile oracle

Records the pre-encode map tile bitmap the pinned C# generator answers, for P5.57 (Q672). It builds a real `Scene` through `SceneHelpers`, sets that scene's heightmap and region settings, stores each case's terrain textures through the scene's asset service, reads the five colour keys and `TextureOnMapTile` from an ini the way the region does, and calls `MapImageModule.CreateMapTile`. What it writes per case is the SHA-256 of the bitmap in logical RGBA row major from the top left, and the SHA-256 of the heightmap it was drawn from.

```
cargo xtask maptile generate
cargo xtask maptile verify
```

The bitmap is digested a pixel at a time through `SKBitmap.GetPixel`, so the figure does not depend on the colour type Skia chose; the run records the colour type and alpha type it saw on the fixture's `layout` line, and refuses a bitmap whose rows are not packed. Each case asserts the scene holds no entities before it renders, because `CreateMapTile` draws prims whenever it does (`MapImageModule.cs` 130–132) and that pass is P5.57a, Q673.

`fixtures/maptile/textures.txt` is an **input**, read in both modes, so a fixture cannot be regenerated against bytes the run invented. Each line's SHA-256 is checked before the run stores the bytes.

The task clones the pin under the worktree's `.scratch` and does not use the shared reference checkout. It does not start the live harness, and `cargo xtask check` does not build it; the Linux live workflow runs `verify`.

## The clone has to carry history

The shared Pin10 checkout at `~/Git/reference/OpenSim-Tranquillity` is a depth-1 clone, and a clone made from it fails the build in Nerdbank.GitVersioning, which walks history to the last version-height reset (`aaa519076af3`) and cannot: `Shallow clone lacks the objects required to calculate version height`. Deepen the task clone before building, without touching the shared checkout:

```sh
git -C .scratch/oracle-sources/OpenSim-Tranquillity fetch --depth=2000 \
  <a sibling lane's full clone at the same pin> refs/heads/develop:refs/remotes/deep/develop
```

or, with no sibling to borrow from,

```sh
git -C .scratch/oracle-sources/OpenSim-Tranquillity fetch --depth=2000 \
  https://github.com/OpenSim-NGC/OpenSim-Tranquillity.git develop
```

The pin is 260 commits behind `develop` today, so 2000 reaches both it and the reset commit. `HEAD` stays at the pin and the tree stays clean, which is what `pinned_and_checked` and `restore_clone` require. [docs/found/Q264.md](../../docs/found/Q264.md) and [Q225.md](../../docs/found/Q225.md) record the same fix for other rows.