# Viewer cache decisions and packets

Q387's record: what the pinned C# sender decides about the shared viewer object cache, and what it puts on the wire, for one region and two viewers. The decisions are the point. The wire forms of messages 12, 13, 14 and 16 are already covered byte for byte by [prim-probes](../prim-probes/README.md), [compressed-split](../compressed-split/README.md) and [object-culling](../object-culling/README.md); this fixture adds the choice between them and the stored revision each one carries.

`tools/viewer-cache-oracle` admits stored boxes through `SceneHelpers` and `SQLiteSimulationData`, logs in two circuits at Tranquillity `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, and records what `FlushPrimUpdates`, `CheckGroupsInView` and `RequestPrim` produce. The region object cache is on in both runs. Run A has `ObjectsCullingByDistance` on and drives the distance exit and the re-entry; run B has it off and drives the eligibility itself.

| File | What it holds |
| --- | --- |
| [states.json](states.json) | The pin, the two handshake masks, the five-minute constant and its margin, and the 26 steps. Each step names its scene, then one row per group and one row per viewer |
| [digest.txt](digest.txt) | SHA-256 of `states.json` |

A group row is `name`, `local_id`, `uuid`, `pseudo_crc`, `cachable`, `selected`, `physics`, `temporary`, `attachment_check`, `mesh`, `keyframe`, `stamped`, `backup` and `in_transit`: the whole of `SceneObjectGroup.IsViewerCachable` (199–210) plus the stored revision. A viewer row is `Viewer`, `Handshake` (`m_viewerHandShakeFlags`), `Range` (`DrawDistance + ReprioritizationDistance + 16`, 5872), `InView` (the group names in `GroupsInView`) and `Events`. The range and the in-view set are there because a step with no packet is otherwise indistinguishable from a step whose group the range still covers.

An event is `id`, the throttle `category` it queued under and `length`, then its body: message 14 gives `handle`, `dilation` and 12-byte `records` of local id, CRC and client flags; message 13 gives `blocks` of local id and revised CRC; message 12 gives `count` and the first block's local id and CRC; message 16 gives `ids`. Any other message id is recorded with `unrecognised` set, so the comparison, not the recording, decides what is missing. Messages 13, 14 and 16 are recorded in full and the oracle checks their counts against the records it walked; message 12 reads only the first block, so the oracle refuses a packet whose `count` is not 1 rather than recording one block of a batch. Every group in this scenario is single-part and every step concerns at most one group, so no packet here batches.

## Four things the record cannot carry

The age is not recorded. `IsViewerCachable` compares `DateTime.UtcNow.Ticks - timeLastChanged` against 3000000000 with a strict `>`, and both sides of that subtraction move between two runs. The steps that stand on the boundary stamp a known margin instead (`margin_ticks`, one second on each side), and Ferroan's own unit test holds the strict comparison on a pinned clock.

The local ids are seeded. `Scene.cs` 870 takes `SceneBase.m_lastAllocatedLocalId` from `Random.Shared`, and `AttachToScene` allocates from it, so the oracle fixes the counter (`LocalIdBase`) the way the [compressed-split](../compressed-split/README.md) oracle does. The group rows are sorted by name for a different reason: .NET does not specify a `Dictionary`'s enumeration order, so the row order must not depend on it or on the order the groups were admitted.

The attached group is excluded from run A. Ferroan skips a group whose `IsAttachmentCheckFull` is true while `CheckGroupsInView` skips `m_isAttachment` (5887), which a restored group never sets, so the two would disagree about a group that is shaped as an attachment but not attached. Run B records it, and the disagreement stays open.

The order of a kill against an update is not the wire order. A kill leaves by `SendKillObject`'s `OutPacket` (2401, 2415–2418) and an update by `SendUDPPacket` (5521, 5582, 5597); `TestLLUDPServer.SendPacket` records the first in `PacketsSent` without calling the base, while its `SendUDPPacket` records and calls it, so `Events` holds every update of a step followed by every kill. That join is an artifact of the harness and not of what the viewer receives. The replay therefore compares each path in its own order and not across the join. A step that sends twice does record two datagrams, because the oracle's `Send` is `SendEntityUpdate` followed by `FlushPrimUpdates`; Ferroan's entity queue holds one slot per object, so its replay drains between the two sends where the oracle flushed.

## Reproduce

From the repository root, with `FERROAN_REF` pointing at the read-only reference checkouts:

```sh
cargo xtask viewer-cache generate
cargo xtask viewer-cache verify
```

`generate` rewrites the directory from the same pinned sender; `verify` re-runs it and compares both files byte for byte. `cargo test -p ferroan-scene the_viewer_cache_fixture_matches_the_pinned_sender` replays the same 26 steps in Ferroan and compares every group row and every event the two sides share.
