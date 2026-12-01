# Rez with a ground ray and a prim hit

One estate-owner circuit and one observer logged in to Pin8. The owner sent three `ObjectAdd`s for a default wood box. The first ray starts at (210, 50, 40) and ends at (210, 50, 22) with no target, so the box is placed at (210, 50, 22.25). The second is a coincident ray at (200, 40, 22) and becomes the target at (200, 40, 22.25). The third names `11111111-1111-1111-1111-111111111111`, which is not a part, and runs from (200, 40, 40) to (200, 40, 10). `GetClosestIntersectingPrim` hits the second box and the third is placed at the intersection (200, 40, 22.5), with no face offset. The anchor is not published. Each update file is one `ObjectData` block. Sequence numbers stay in the capture.

| File | What | Bytes |
| --- | --- | ---: |
| `ground-update-1.bin` | Owner full update for the ground ray, with `CreateSelected` | 277 |
| `ground-update-2.bin` | The same block after that bit is consumed | 277 |
| `ground-observer-1.bin` | Observer full update for the ground ray, sent twice | 277 |
| `trace-update-1.bin` | Owner full update for the prim hit, with `CreateSelected` | 277 |
| `trace-update-2.bin` | The same block after that bit is consumed | 277 |
| `trace-observer-1.bin` | Observer full update for the prim hit, sent twice | 277 |

Each prim is two owner blocks in two packets and two observer blocks in two packets. The compare counts those sends before it drops a repeated body. The observer block carries neither `YouOwner` nor `CreateSelected`. The two owner blocks differ by `CreateSelected`. Empty integers and the default name stay as in the rez-prim capture. The prim uuid, local id and CRC are aliased. The ground prim's full id becomes `00000000-0000-0000-0000-000000000001` and the traced prim's becomes `00000000-0000-0000-0000-000000000002`.

Before any alias is applied, the harness re-encodes each datagram and requires the captured bytes. The published update is the block.

Pin8 `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`. `ObjectAdd` reaches `HandleObjectAdd` (`LLClientView.cs` 9659) and `AddNewPrim` (`Scene.cs` 2682). Placement is `GetNewRezLocation` (2508). A nil target with a non-zero ray uses `RayEnd` plus half of the 0.5 m scale (2658–2666). An unknown target uses `GetClosestIntersectingPrim` (`SceneGraph.cs` 1182) and keeps the intersection point (2636–2652). `basicphysics` does not support the filtered physics ray, so that branch stays with P3.16b. `bypassRayCast` is unused.

## Reproduce

The six bodies were published from Pin8 `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`. Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` changes only Jolt. `cargo xtask live build` at that pin and `cargo xtask live run rez-ray grid --physics basicphysics` (run 30080-389394) reproduced the same six bodies. The command runs under the shared live lock with a free port base and `UseSharedCompilation=false`. The home region is the standard estate.

## Ferroan compare

`cargo xtask live run rez-ray grid --region ferroan` (run 30080-393253) runs under the shared live lock with a free port base and `UseSharedCompilation=false`. The compare checks these six bodies. It requires, for each prim, two owner blocks in two packets and two observer blocks in two packets, counted before a repeated body is dropped. It does not publish new files.
