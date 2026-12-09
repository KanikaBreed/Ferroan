# Viewer cache oracle

`cargo xtask viewer-cache generate` writes [fixtures/viewer-cache](../../fixtures/viewer-cache/README.md).
`cargo xtask viewer-cache verify` rebuilds that record and requires the same bytes.

The tool builds the pinned region, SQLite store and test helpers at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`. It stores ordinary boxes, admits them with `AddRestoredSceneObject`, logs in two circuits and records what `FlushPrimUpdates`, `CheckGroupsInView` and `RequestPrim` queue for each of them across 26 steps: the eligibility predicate and every exclusion, the stored revision, the handshake flags, the culling range, the in-view set and every datagram either send path produced. That is the production sender. The tool does not transcribe a packet.

Three things make the record repeat. `Scene.cs` 870 draws the local-id start from `Random.Shared` and `AttachToScene` allocates from it, so the tool sets `m_lastAllocatedLocalId` to 730000. The group rows are sorted by name, because .NET does not specify a `Dictionary`'s enumeration order: on .NET 10 it enumerates in insertion order, while a `Hashtable` enumerates in bucket order that changes per process, and the record must not depend on either. The eligibility age is not recorded at all: `IsViewerCachable` compares `DateTime.UtcNow.Ticks - timeLastChanged` against 3000000000, so the tool stamps a one-second margin on either side of the boundary and records the decision instead.

The groups are admitted before the two circuits log in. `SceneGraph.AddSceneObject` asks for client updates (523) and `ScheduleGroupForUpdate` returns only at zero clients (4096–4114), so admitting into a region that already has viewers would advance every stored `PseudoCRC` and stamp every group.

A kill leaves by `OutPacket` and an object update by `SendUDPPacket`. `TestLLUDPServer.SendPacket` records the packet in `PacketsSent` instead of sending it, while its `SendUDPPacket` records and sends. Each viewer therefore gets its own server, because `PacketsSent` does not carry the client, and the tool reads both lists. Reading only the client outbox records no kill at all.
