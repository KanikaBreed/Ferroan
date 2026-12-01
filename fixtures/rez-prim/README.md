# Rez a default box and select it

One estate-owner circuit and one observer logged in to Pin8. The owner rezzed a default wood box with the ray start and end at (128, 130, 22), selected it, named it `Ferroan Box`, set the description `rez prim`, selected it again and deselected it. Each update file is one `ObjectData` block. Each object file is the `ObjectProperties` body after the id. Sequence numbers stay in the capture.

| File | What | Bytes |
| --- | --- | ---: |
| `update-1.bin` | Owner full update with `CreateSelected` | 277 |
| `update-2.bin` | The same block after that bit is consumed | 277 |
| `observer-1.bin` | Observer full update, sent twice | 277 |
| `object-1.bin` | Properties while the name is still `Object` | 187 |
| `object-2.bin` | Properties after the name and description | 201 |
| `physics-1.xml` | `ObjectPhysicsProperties` for the new prim | 368 |

The two owner blocks differ only in `UpdateFlags`: `0x1002093e`, then `0x1002093c`. They are two packets. The observer's block carries neither `YouOwner` nor `CreateSelected` (`0x20810`) and is also two packets; both copies alias to `observer-1.bin`. The compare counts those sends before it drops a repeated body. The placed position is (128, 130, 22.25) and the scale is 0.5 on each axis. The default name is `Object` with an empty description. Empty integers use Encode2's `<integer />`. A zero real is `<real>0</real>`.

Before any alias is applied, the harness re-encodes each datagram and requires the captured bytes. The published update is the block. The published properties body is the message after the id. The prim uuid, local id, CRC and creation date are aliased. A physics `LocalID` uses the alias of the new prim.

Pin8 `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`. `ObjectAdd` reaches `HandleObjectAdd` (`LLClientView.cs` 9659) and `AddNewPrim` (`Scene.cs` 2682). `ObjectSelect` reaches `SelectPrim` (`Scene.PacketHandlers.cs` 196). `ObjectName` and `ObjectDescription` reach `PrimName` and `PrimDescription` (`SceneGraph.cs` 1808 and 1826). `ObjectDeselect` reaches `DeselectPrim` (272). A still prim schedules no terse update.

## Reproduce

The six bodies were published from Pin8 `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`. Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` changes only Jolt. `cargo xtask live build` at that pin and `cargo xtask live run rez-prim grid --physics basicphysics` (run 30080-388989) reproduced the same six bodies. The command runs under the shared live lock with a free port base and `UseSharedCompilation=false`. The home region is the standard estate.

## Ferroan compare

`cargo xtask live run rez-prim grid --region ferroan` (run 30080-390878) runs under the shared live lock with a free port base and `UseSharedCompilation=false`. The compare checks these six bodies. It requires two owner blocks in two packets, two observer blocks in two packets, two property replies and one physics event, counted before a repeated body is dropped. It does not publish new files.
