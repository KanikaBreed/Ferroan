# Move, rotate and scale a rezzed box

One estate-owner circuit and one observer logged in to Pin8. The owner rezzed a default wood box with the ray start and end at (128, 130, 22), waited until both circuits had the prim, drained the rez follow-up, deselected it, then moved it, turned it a quarter turn about Z and scaled it. The move is an improved terse update. The rotation and the scale are full updates. Each update file is one block. Sequence numbers stay in the capture.

| File | What | Bytes |
| --- | --- | ---: |
| `move-terse.bin` | Terse `Data` after the move, both circuits | 44 |
| `rotate-owner.bin` | Owner full update after the quarter turn | 277 |
| `rotate-observer.bin` | Observer full update after the quarter turn | 277 |
| `scale-owner.bin` | Owner full update after the scale | 277 |
| `scale-observer.bin` | Observer full update after the scale | 277 |

The terse block is one packet on each circuit. After the local id is aliased the two bodies match, so one file is kept. Its position is (140, 130, 22.25). The velocity and angular velocity are still, and the rotation is the identity. The full blocks keep that moved position. The rotate blocks have scale 0.5 on each axis and a quarter turn about Z. The scale blocks are (1.5, 0.5, 2.0) and keep the quarter turn. They differ from the rotate blocks only in the X and Z scale. The owner flags are `0x1002093c` (`YouOwner`, not `CreateSelected`). The observer flags are `0x20810`. Owner and observer differ only in those flags. The capture has no `ObjectProperties` reply and no `ObjectPhysicsProperties` event.

Before any alias is applied, the harness re-encodes each datagram and requires the captured bytes. The published terse file is the `Data` field. The published full update is the block. The prim uuid, local id and CRC are aliased.

Pin8 `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`. `MultipleObjectUpdate` reaches `HandleMultipleObjUpdate` (`LLClientView.cs` 12623), `ClientChangeObject` (`SceneGraph.cs` 1494) and `doChangeObject` (`SceneObjectGroup.cs` 6030). The move is `UpdateRootPosition` (5862) and one improved terse block (`CreatePartImprovedTerseBlock`, `LLClientView.cs` 7170). The rotation is `UpdateRootRotation` (5993). The scale is `Resize` (`SceneObjectPart.cs` 3304). An edit restarts the five-minute viewer-cache clock (`SceneObjectGroup.cs` 199–210).

## Reproduce

Run 28576-723 published the five bodies from Pin8 `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`, and run 28576-1622219 reproduced those bytes. Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` changes only Jolt. `cargo xtask live build` at that pin and `cargo xtask live run edit-transform grid --physics basicphysics` (run 30080-390472) reproduced the same five bodies. The command runs under the shared live lock with a free port base and `UseSharedCompilation=false`. The home region is the standard estate.

## Ferroan compare

`cargo xtask live run edit-transform grid --region ferroan` (run 30080-399630) runs under the shared live lock with a free port base and `UseSharedCompilation=false`. The compare checks these five bodies. It requires two terse packets, one owner rotate packet, one observer rotate packet, one owner scale packet and one observer scale packet, and no property reply or physics event. It does not publish new files.
