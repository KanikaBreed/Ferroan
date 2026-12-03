# Pin8 cached object probes

The scene is the [prim-updates store](../prim-updates/scene.db). The harness applies [extend.sql](../prim-compressed/extend.sql) to the disposable copy only, after the copy is made, and leaves the committed store at eight parts. The script adds a spinning child of the box, a root whose particle system is 86 bytes, and a root whose particle system is 87 bytes. The probe scenario then applies [physical.sql](physical.sql), which the compressed capture does not. That script inserts root `65000000-0000-4000-8000-00000000000c` with `ObjectFlags` 1 (`PrimFlags.Physics`), `SceneGroupID` equal to its own UUID, and the looping-sound root's shape (no mesh extra and no particles). A C# region reopened that copy with BasicPhysics and `[ClientStack.LindenUDP] SupportViewerObjectsCache=true`. The bot answered `RegionHandshakeReply` with `0x5`, which is its usual `0x7` with the empty-cache bit (value 2) clear. That value is not a captured Firestorm mask. Ten cachable parts arrived as `ObjectUpdateCached`. The animated mesh root stayed a full `ObjectUpdate` because its root carries extended mesh flags, so `IsViewerCachable` is false for that group. The physical root stayed a full `ObjectUpdate` because `UsesPhysics` is set. The bot then sent one `RequestMultipleObjects` naming each probed local id, and the region answered with `ObjectUpdateCompressed`.

`ObjectUpdateCached` is message 14. The packet is reliable and not zero-coded. Each record is 12 bytes: the local id, the revised `PseudoCRC` and the client flags. The revision is the same value `CreateCompressedUpdateBlockZC` writes. A root gains one on the first permission pass, and a child does not. The sender is `Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs`, the probe assembly at 5528–5602, at Tranquillity `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`. The packet splits after 98 records. This capture fits in one packet.

| Record | Stored part | CRC |
| --- | --- | --- |
| [probe-1.bin](probe-1.bin) | Box, root of the mesh linkset | 6502 |
| [probe-2.bin](probe-2.bin) | Mesh child | 6502 |
| [probe-3.bin](probe-3.bin) | Tree | 6504 |
| [probe-4.bin](probe-4.bin) | Grass | 6505 |
| [probe-5.bin](probe-5.bin) | NewTree | 6506 |
| [probe-6.bin](probe-6.bin) | Particle emitter | 6507 |
| [probe-7.bin](probe-7.bin) | Looping sound | 6508 |
| [probe-9.bin](probe-9.bin) | Spinning child of the box | 6509 |
| [probe-10.bin](probe-10.bin) | Legacy 86-byte particles | 6511 |
| [probe-11.bin](probe-11.bin) | New 87-byte particles | 6512 |

Part 8, the mesh root with AnimeshEnabled, is a full block and is not in this directory. Part 12, the physical root, is the other full block. `IsViewerCachable` is false for it because `UsesPhysics` is set (`SceneObjectGroup.cs` 199–210 and 510–514). It is not probed. [physical.bin](physical.bin) is that `ObjectUpdate` block after the local id, the full id and the owner are aliased the way the full-update fixture aliases them. [physical.json](physical.json) names the store UUID. The Pin9 run `25088-3626516` wrote it, and the ten probe files from that run match the records already in this directory. Every probe record's client flags are `0x1002093c`. [map.json](map.json) maps each synthetic store UUID and its root to the redacted probe. Local ids are numbered in store UUID order across every stored part, including the part that stayed full. The map records the test account's owner as UUID 100 (decimal). The compressed replies are not republished. They match the blocks in [prim-compressed](../prim-compressed/README.md). A root's permission pass can send that compressed block before the request. The miss replies are the copies that follow `RequestMultipleObjects`.

## Reproduce

From the repository root on Linux, run the capture under the shared live lock with a free port base and `UseSharedCompilation=false`. The live run opens a disposable copy of `fixtures/prim-updates/scene.db`.

```sh
cargo xtask live build
cargo xtask live run prim-probes grid --physics basicphysics
cargo xtask live run prim-probes grid --region ferroan
```

The Pin9 run prints the directory containing the extracted probe records, the physical-root block and the UUID map. Compare its binary files and `map.json` with this directory. The Ferroan run compares each probe, the physical root's full block and each compressed reply with the committed fixtures and does not publish a replacement. Run `25088-3626516` is the Pin9 capture and run `25120-3645754` is the Ferroan compare. The raw capture and live database stay under `.scratch/`. `cargo test -p xtask published_probes_round_trip_and_keep_alias_order` checks the committed probe records offline, and `the_physical_root_block_round_trips_and_names_alias_12` checks `physical.bin`.
