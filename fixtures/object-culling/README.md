# Distance culling, cache off

The estate owner and a second viewer logged in to Pin9 on the [Q65b stored-object scene](../prim-updates/README.md). `ObjectsCullingByDistance` is on and `SupportViewerObjectsCache` is off. Draw drops to 32 while both stand beside the objects, both teleport to (5, 5, 30), then draw rises to 512 and the objects are sent again.

That landing is past 170 m from every stored root, so the seven roots share one distance-priority bucket. The kill order is the scene walk. A landing near (20, 20) straddles the 160 m static bucket: some roots are inside it and some are past it, and each viewer's distance picks the queue. Run 28064-1185840 showed that. The owner kill was 1, 3, 6, 4, 5, 7, 8 and the observer kill was 1, 3, 4, 5, 6, 7, 8. The same queue stays in scene-walk order. `object-culling-edge` flies to (214.5, 128, 40) at draw 32, where the linkset leaves and the tree stays, and then records that 160 m landing from the ground.

Each file is the message body after the id, or one `ObjectData` block. Sequence numbers stay in the capture.

| File | What | Bytes |
| --- | --- | ---: |
| `kill.bin` | One `KillObject` for roots 1, 3, 4, 5, 6, 7 and 8 | 29 |
| `part-1-owner.bin` | Re-entry block for store part 1, the linkset root, estate owner | 444 |
| `part-1-other.bin` | The same block for the other viewer | 444 |
| `part-2-owner.bin` | The linkset child, estate owner | 325 |
| `part-2-other.bin` | The linkset child, other viewer | 325 |
| `part-3-owner.bin` | Root part 3, estate owner | 214 |
| `part-3-other.bin` | Root part 3, other viewer | 214 |
| `part-4-owner.bin` | Root part 4, estate owner | 214 |
| `part-4-other.bin` | Root part 4, other viewer | 214 |
| `part-5-owner.bin` | Root part 5, estate owner | 214 |
| `part-5-other.bin` | Root part 5, other viewer | 214 |
| `part-6-owner.bin` | Root part 6, estate owner | 480 |
| `part-6-other.bin` | Root part 6, other viewer | 480 |
| `part-7-owner.bin` | Root part 7, estate owner | 785 |
| `part-7-other.bin` | Root part 7, other viewer | 785 |
| `part-8-owner.bin` | Root part 8, estate owner | 311 |
| `part-8-other.bin` | Root part 8, other viewer | 311 |

The child of the linkset is part 2. It is not a kill target. The kill lists the seven roots. The owner blocks are the same bytes as [part-1.bin](../prim-updates/part-1.bin) through [part-8.bin](../prim-updates/part-8.bin). The other viewer's block differs only in the flag word: it keeps `ObjectAnyOwner`, `InventoryEmpty` and `ObjectTransfer`.

Before any alias is applied, the harness re-encodes each datagram and requires the captured bytes. The published kill is the message after the id. Each re-entry file is one `ObjectData` block. Prim and owner UUIDs use the Q65b map. A kill local id uses the alias of the part whose full update carried that live id. An avatar logout kill is left out.

Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. `CheckGroupsInView` (`LLClientView.cs` 5857–5973) kills a root that leaves and, with the cache off, sends a full update for each part that enters. The update loop (`LLClientView.cs` 5160–5180) drops a part that is outside the view. `SendInitialData` (`ScenePresence.cs` 4349–4358) uses that check instead of sending every part. `SendKillObject` (`LLClientView.cs` 2374) puts the ids in one reliable packet.

## What the capture proves

These bytes are the Q65b scene after the uuid alias in [map.json](../prim-updates/map.json):

- one kill body, the seven roots in scene-walk order, the same body for both viewers
- eight re-entry blocks for the estate owner, identical to the Q65b full blocks
- eight re-entry blocks for the other viewer, the same bytes apart from the flag word

## Reproduce

Build Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` with `cargo xtask live build`. Run `cargo xtask live run object-culling grid --physics basicphysics` under the shared live lock with a free port base and `UseSharedCompilation=false`. The home region reopens a copy of the scene with `ObjectsCullingByDistance=true` and `SupportViewerObjectsCache=false`. The harness prints the kill ids, the part count and the scratch directory. Run 28064-2678684 wrote these seventeen files.

## Ferroan compare

`cargo xtask live run object-culling grid --region ferroan` runs under the shared live lock with a free port base and `UseSharedCompilation=false`. Run 28064-2681375 checked these seventeen bodies and did not publish new files.
