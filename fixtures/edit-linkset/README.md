# Edit a stored two-part linkset

One estate-owner circuit and one observer logged in to Pin9. The home region opened the stored prim scene, whose root box `65000000-0000-4000-8000-000000000001` sits at (130, 128, 40) with scale 0.5 and whose mesh child `65000000-0000-4000-8000-000000000002` has offset (1, 2, 0.5), scale 0.75 and a stored yaw. The owner waited until both circuits had both parts, then sent five `MultipleObjectUpdate` blocks: child position (1, 2, 0.5) to (3, 2, 0.5), child rotation to a quarter turn about Z, group position to (140, 128, 40), group rotation to that same quarter turn, and uniform group scale to (1, 1, 1). The root grows from 0.5 to 1, so the child scale becomes 1.5 and its offset becomes (6, 4, 1). Linking is not part of this capture.

| File | What | Bytes |
| --- | --- | ---: |
| `child-position.bin` | Child terse `Data` after the offset edit, both circuits | 44 |
| `child-rotation.bin` | Child terse `Data` after the quarter turn, both circuits | 44 |
| `group-move-root.bin` | Root terse `Data` after the group move, both circuits | 44 |
| `group-move-child.bin` | Child terse `Data` in that same window, both circuits | 44 |
| `group-rotation.bin` | Root terse `Data` after the group rotation, both circuits | 44 |
| `scale-root-owner.bin` | Owner full update of the root after the group scale | 444 |
| `scale-root-observer.bin` | Observer full update of the root after the group scale | 444 |
| `scale-child-owner.bin` | Owner full update of the child after the group scale | 325 |
| `scale-child-observer.bin` | Observer full update of the child after the group scale | 325 |

The child position block stays at (3, 2, 0.5) and keeps the stored yaw, about 0.247. The child rotation block is the quarter turn about Z at that same offset. The group move leaves the child block unchanged, so `group-move-child.bin` is the same 44 bytes as `child-rotation.bin`, and moves the root to (140, 128, 40) still unturned. The group rotation turns only the root; the window has no child terse. Byte 4 is 0 on every terse block. The scale window is a full update of each part and contains no child terse packet. The root full blocks are scale (1, 1, 1) at (140, 128, 40). The child full blocks are scale (1.5, 1.5, 1.5) at offset (6, 4, 1), parent local id 1, with the quarter turn. Owner flags are `0x1002093c` (`YouOwner`, not `CreateSelected`). Observer flags are `0x20810`. Owner and observer differ only in those flags.

Before any alias is applied, the harness re-encodes each datagram and requires the captured bytes. The published terse file is the `Data` field. The published full update is the block. Local ids, the part uuids, the parent id and the CRC are aliased. A nil owner stays nil. The estate owner becomes UUID 100. Asset UUIDs are not aliased.

Pin9 schedules a group move twice on the root (`UpdateGroupPosition` calls `RootPart.ScheduleTerseUpdate`, then the group terse) and a group scale twice on the child (`UpdateOffSet`, then the group full). Each of those steps changes the CRC. Ferroan adds one for the applied block. Viewers only need the value to change. The published blocks set CRC to 0, so the extra step is not part of the byte compare.

Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. `MultipleObjectUpdate` reaches `HandleMultipleObjUpdate` (`LLClientView.cs` 12623), `ClientChangeObject` (`SceneGraph.cs` 1494) and `doChangeObject` (`SceneObjectGroup.cs` 6030). The child position is `OffsetPosition` and one terse (`SceneObjectGroup.cs` 6101). The child rotation is `UpdateRotation` (`SceneObjectPart.cs` 5188, called at `SceneObjectGroup.cs` 6106). The group move is `UpdateGroupPosition` (5792, called at 6057) and a terse of every part. The group rotation is `RootPart.UpdateRotation` only (6051), not `UpdateRootRotation`. The group scale is `GroupResize` (5499, called at 6072) and a full update of every part. The terse position is `RelativePosition` (`SceneObjectPart.cs` 973), which reads `IsAttachment` (`m_isAttachment`). A restored group never sets that flag, so the root writes its group position.

## Reproduce

Run 31232-2402312 published the nine bodies from Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. `cargo xtask live run edit-linkset grid --physics basicphysics` runs under the shared live lock with a free port base and `UseSharedCompilation=false`. The home region is the stored prim scene.

## Ferroan compare

`cargo xtask live run edit-linkset grid --region ferroan` (run 31264-2422264) compares these nine bodies. It requires the terse packets on both circuits and one full body for each part on each circuit. It does not publish new files. It runs under the shared live lock with a free port base and `UseSharedCompilation=false`.
