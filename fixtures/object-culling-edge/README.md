# Distance culling at a range edge and across the 160 m bucket

The estate owner and a second viewer logged in on the [stored-object scene](../prim-updates/README.md). `ObjectsCullingByDistance` is on and `SupportViewerObjectsCache` is off.

Draw is 32 beside the objects. Both viewers fly, then the owner and the observer teleport to (214.5, 128, 40). Flight holds that height. The terrain there is about 2 m, and from the ground the 80 m range reaches every stored root. At z 40 the linkset is outside the range and the tree is inside. Draw rises to 512 and the killed groups return. Each viewer then stops flying, teleports to (20, 20, 30), and stands on the ground before draw drops to 32. Distances from that stand straddle the 160 m static priority bucket. A root in a better bucket is sent before an earlier one.

The bot finishes one viewer before it moves the other. Each file is that viewer's packets in arrival order. A kill line is the aliased root ids in one `KillObject`. A return line is the aliased part numbers of the re-entry blocks.

| File | What |
| --- | --- |
| `owner-kills.txt` | The owner's kill packets, one packet a line |
| `other-kills.txt` | The observer's kill packets |
| `owner-returns.txt` | The owner's re-entry part numbers |
| `other-returns.txt` | The observer's re-entry part numbers |

Before any alias is applied, the harness re-encodes each `ObjectUpdate` and `KillObject` datagram and requires the captured bytes. Prim ids use the Q65b map. An avatar logout kill is left out.

## Reproduce

Run `cargo xtask live run object-culling-edge grid --physics basicphysics` under the shared live lock with a free port base and `UseSharedCompilation=false`. Copy the four text files here.

`cargo xtask live run object-culling-edge grid --region ferroan` compares these orders and does not publish new files.
