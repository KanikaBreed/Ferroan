# Pin8 compressed prim updates

The scene is the [prim-updates store](../prim-updates/scene.db). The harness applies [extend.sql](extend.sql) to the disposable copy only, after the copy is made, and leaves the committed store at eight parts. The script adds a spinning child of the box, a root whose particle system is 86 bytes, and a root whose particle system is 87 bytes. A C# region reopened that copy with BasicPhysics and `[ClientStack.LindenUDP] SupportViewerObjectsCache=true`. One bot received all eleven stored prims. Ten left as compressed blocks. The animated mesh root stayed a full `ObjectUpdate` because its root carries extended mesh flags, so `IsViewerCachable` is false for that group. The region's setting chooses compression. The viewer's handshake flags do not. The sender is `Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs`, `CreateCompressedUpdateBlockZC` (8134–8441), at Tranquillity `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`.

| Block | Stored part | Captured fields |
| --- | --- | --- |
| [part-1.bin](part-1.bin) | Box, root of the mesh linkset | Texture entry, texture animation, UTF-8 text and color, media URL, particle system, sound and owner |
| [part-2.bin](part-2.bin) | Mesh child, offset (1, 2, 0.5) | Parent id, relative transform, sculpt and glTF material extra parameters |
| [part-3.bin](part-3.bin) | Tree, separate root | Vegetation layout, 113 data bytes, species byte 4 |
| [part-4.bin](part-4.bin) | Grass with a stored X rotation | Species 3 and zero rotation bytes |
| [part-5.bin](part-5.bin) | NewTree with the same stored X rotation | Species 3 and the normalized rotation |
| [part-6.bin](part-6.bin) | Rotated glass root with a sit click action and particles only | Owner, signed path fields, UTF-8 hover text, flexible, light, projected light image and reflection-probe parameters |
| [part-7.bin](part-7.bin) | Root with looping sound only | Owner, sound UUID, flags and gain, bounded hover text and media URL |
| [part-9.bin](part-9.bin) | Spinning child of the box, link 3, offset (0.5, 0, 0) | Parent id and angular velocity (0, 0, 0.25) |
| [part-10.bin](part-10.bin) | Root with an 86-byte legacy particle system | Owner and the legacy particle section. The stored angular velocity stays under the spin threshold |
| [part-11.bin](part-11.bin) | Root with an 87-byte particle system | The new particle section at the end of the block |

Part 8, the mesh root with AnimeshEnabled, is the full block and is not in this directory. The mesh child still compresses with its cachable root. The wire CRCs, in block order, are 6502, 6502, 6504, 6505, 6506, 6507, 6508, 6509, 6511 and 6512. The first seven match the full-update capture for those parts. The stored sound radius is absent, so the sound block carries 0.

Each binary contains one re-encoded `ObjectUpdateCompressed.ObjectData` block: the update flags, then the variable data. Extraction checks the reliable and zero-coded flags and checks the decoded block against the original C# bytes before replacing any identifiers. It verifies that the captured prim UUIDs match the reopened store, that their local IDs are distinct and nonzero, and that the child's raw parent ID names the correct root. Full `ObjectUpdate` prims stay in that identity check and are not published. [map.json](map.json) maps each synthetic store UUID and its root to the redacted compressed block. Local IDs and full UUIDs are numbered in store UUID order across every stored part, including the part that stayed full. The parent ID follows the same mapping. The test account's nonzero owner UUID becomes UUID 100 (decimal), and a zero owner stays zero. Asset UUIDs, flags, transforms and payloads are preserved.

## Reproduce

From the repository root on Linux, run the capture under the shared live lock with a free port base and `UseSharedCompilation=false`. The live run opens a disposable copy of `fixtures/prim-updates/scene.db`.

```sh
cargo xtask live build
cargo xtask live run prim-compressed grid --physics basicphysics
cargo xtask live run prim-compressed grid --region ferroan
```

The ten stored blocks fit without crossing the payload cut. The cut itself, both packet bodies and the pending zero run, is the [threshold fixture](../compressed-split/README.md). The Pin8 run prints the directory containing the extracted blocks and UUID map. Compare its binary files and `map.json` with this directory. The Ferroan run compares each compressed block with these files and does not publish a replacement. The raw capture and live database stay under `.scratch/`. `cargo test -p ferroan-scene stored_parts_match_every_byte_of_the_pin8_compressed_updates` applies `extend.sql` to a copy of the prim-updates store and compares each encoded block with these bytes. `cargo test -p xtask published_blocks_round_trip_and_keep_alias_order` checks the committed blocks offline.
