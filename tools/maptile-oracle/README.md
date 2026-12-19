# Map tile oracle

Records the pre-encode map tile bitmap the pinned C# generator answers, for P5.57 (Q672) and its prim pass, P5.57a (Q673). It builds a real `Scene` through `SceneHelpers`, sets that scene's heightmap and region settings, stores each case's terrain textures through the scene's asset service, reads the five colour keys and `TextureOnMapTile` from an ini the way the region does, and calls `MapImageModule.CreateMapTile`. The terrain cases write, per case, the SHA-256 of the bitmap in logical RGBA row major from the top left and the SHA-256 of the heightmap it was drawn from. The prim cases write their bitmaps' pixels as base64 into `prims.txt` instead of a digest, because the two rasterizers' antialiasing is not bit-identical and the comparison is [section 5 item 1](../../docs/plans/PHASE5-REGION-FEATURES.md)'s tolerance of 2 per channel; each prim case builds its own scene and adds its parts through the pinned scene types, and the line carries the read-back of each part after the scene holds it.

```
cargo xtask maptile generate
cargo xtask maptile verify
```

The bitmap is digested a pixel at a time through `SKBitmap.GetPixel`, so the figure does not depend on the colour type Skia chose; the run records the colour type and alpha type it saw on the fixture's `layout` line, and refuses a bitmap whose rows are not packed. Each terrain case asserts its scene holds no entities before it renders, because `CreateMapTile` draws prims whenever it does (`MapImageModule.cs` 130–132) and a case that reached the pass would not be evidence for the terrain rows; the prim cases are that pass's recording and each renders in a scene of its own.

Every run also re-runs the rotation sweep the prim pass's transcription rests on: 200,000 fixed-seed draws compare the shipped `UtopiaSkye.OpenMetaverse` 1.2.9 `Vector3 * Quaternion` operator with the exact form `crates/ferroan-modules/src/prim_pass.rs` reproduces — the operator's own products and association — and any bit mismatch fails the run. The verdict and 64 of the operator's own answers go to `fixtures/maptile/rotprobe.txt` and its digest, and the Rust test compares `rotate` against those samples bit for bit.

Q674 (P5.58) adds the terrain and parcel **assets**. Seven cases each build a fresh scene, register the real `MapImageModule` behind a capturing `IMapImageGenerator` and the pinned `WorldMapModule`, and call the module's public `GenerateMaptile()` — the deletes, the scale, the two JPEG encodes, the two stores and the settings row — end to end. What goes to `fixtures/maptile/assets.txt` and its digest is the pre-encode bitmap's digest or pixels (the same comparison the terrain and prim cases make), the two stored JPEGs' bytes, the stored assets' metadata, and the four confirmations the run reads back: whether each settings id was set and whether the asset service still answers each old id. The header carries the pin and the five measured constants the Rust test compares against the module's own — `AssetType.Texture`, `AssetFlags.Maptile`, `Constants.LandUnit`, `Constants.RegionSize` and `ParcelFlags.ForSale`. The last is recorded because the sale case's `SaleLandChannel` proxy sets the overlay's bit through the enum and the test's channel answers the module's constant, so a constant that drifted from the pin's would still paint the recorded rect and verify. The asset ids are `UUID.Random()` per run, so the recording carries whether each id was set, not the ids themselves; the three ids it does carry — the scene's region id, which names both assets, and the two previous ones — are derived from the case index, because `verify` byte-compares the recording and ids drawn per run would answer a different digest on every regeneration. The seventh, `asset-scale-checker-512`, is the resize kernel's comparison: a 512 by 512 checkerboard at the block scale, whose every destination pixel's resample window holds a boundary, so a box filter over the same window fails the item's whole-image MAE of 3 — 5.03 against the committed kernel's 2.21 — where `asset-scale-512`'s four block edges are diluted past it ([docs/found/Q674.md](../../docs/found/Q674.md) measures the boards and the bilinear masking).

The asset cases need a wiring the harness does not give them. `SceneHelpers` fires the asset connector's `RegionLoaded` before the scene's module interfaces are registered, so `LocalAssetServiceConnector.m_Cache` stays null; with no cache, `Store` returns a `Local` asset's id without storing it and the local case reads back nothing, and the harness's storage provider (`MockAssetDataPlugin`) removes nothing on a delete, so no case could confirm one. Each asset case therefore wires an `Oracle.RecordingAssetCache` — an in-memory `IAssetCache` whose `Get` answers a miss with false and whose `Expire` removes — through its `AddRegion` and re-fires the connector's `RegionLoaded`, the order a production region gives it. [docs/found/Q674.md](../../docs/found/Q674.md) records both facts and the overlay's premultiplied-colour measurement.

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