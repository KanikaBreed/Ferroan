# Prim flags oracle

Observations of `UpdatePrimFlags`, `UpdateExtraPhysics`, `UpdatePermissions`, `ApplyNextOwnerPermissions` and `AdjustChildPrimPermissions` at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`.

`cargo xtask prim-flags generate` writes `fixtures/prim-flags`. `cargo xtask prim-flags verify` rebuilds those observations and compares them. The build uses `.scratch/oracle-sources` and `.scratch/prim-flags-oracle/artifacts`.

Flag cases call `SceneObjectPart.UpdatePrimFlags` with no scene, using the volume-detect choice from `SceneGraph.UpdatePrimFlags`. Extra physics calls `UpdateExtraPhysics` on the addressed part. Permission cases attach a scene only so `Scene.Permissions` can answer, then call `SceneObjectGroup.UpdatePermissions` before any presence exists. Viewer flags come from `Scene.Permissions.GenerateClientFlags` with `DefaultPermissionsModule` and `serverside_object_permissions` true. One case has no module, so `IsGod` stays at its default.

Adjust cases attach a scene and call `SceneObjectGroup.AdjustChildPrimPermissions(false)` — the edit `DeRezObjects` runs on every admitted take candidate (`Scene.Inventory.cs` 2924) — and record each part's `PseudoCRC` steps: the root always steps (`ScheduleFullUpdate`), and a child steps only when `ClonePermissions` (`SceneObjectPart.cs` 4883–4900) changes one of the four masks it writes (`SendFullUpdateToAllClients`). One case pre-sets the child's masks to what the clone writes, so a child that always or never schedules disagrees with the recording.
