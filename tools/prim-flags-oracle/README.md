# Prim flags oracle

Observations of `UpdatePrimFlags`, `UpdateExtraPhysics`, `UpdatePermissions` and `ApplyNextOwnerPermissions` at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`.

`cargo xtask prim-flags generate` writes `fixtures/prim-flags`. `cargo xtask prim-flags verify` rebuilds those observations and compares them. The build uses `.scratch/oracle-sources` and `.scratch/prim-flags-oracle/artifacts`.

Flag cases call `SceneObjectPart.UpdatePrimFlags` with no scene, using the volume-detect choice from `SceneGraph.UpdatePrimFlags`. Extra physics calls `UpdateExtraPhysics` on the addressed part. Permission cases attach a scene only so `Scene.Permissions` can answer, then call `SceneObjectGroup.UpdatePermissions` before any presence exists. Viewer flags come from `Scene.Permissions.GenerateClientFlags` with `DefaultPermissionsModule` and `serverside_object_permissions` true. One case has no module, so `IsGod` stays at its default.
