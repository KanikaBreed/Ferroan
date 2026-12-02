# Seated linkset crossing

The source is Tranquillity Pin9 (`41f18f983bb2bfc82e033fed410d361ba57d5aa4`). The two grid regions run in separate C# processes with BasicPhysics. Home loads a fresh copy of the [two-part prim fixture](../prim-updates/README.md). The rider sits on that linkset. An observer on the neighbour watches the eastbound arrival and logs out before the rider's circuit there becomes root. `EnableStandingRiderCrossing` stayed off for this run. The held-crossing posts are absent.

At this pin, `LLClientView.HandleMultipleObjUpdate` handles the edit. `SceneObjectGroup.CrossAsyncCore` unparents the seated avatar, posts the linkset, and then crosses the agent. `SimulationServiceConnector.CreateObject` posts the XML, and `ObjectHandlers.RespondWithBool` writes the answer. `SimulationServiceConnector.UpdateAgent` carries the rider. The source sends the event-queue `CrossedRegion` after that update returns. `ScenePresence.CompleteMovement` sends `AgentMovementComplete` and, because the crossing flags are set, does not send a second `RegionHandshake`.

The rider sends `AgentRequestSit` and `AgentSit`. The prim is lowered to the rider before the sit. A local group move is confirmed with `ImprovedTerseObjectUpdate`. The crossing edits are type 9: (264, 128, 27.94) in home coordinates, then (−8, 128, 27.94) in neighbour coordinates. The neighbour observer sees the root at (8, 128, 27.94). The rider sees the return at (248, 128, 27.94).

## Reproduce

Build the pinned server with `cargo xtask live build`. From the worktree, run `cargo xtask live run seated-cross grid --physics basicphysics` under the shared live lock with a free port base and `UseSharedCompilation=false`. Set `FERROAN_LIVE_PORT_BASE` to that base and keep `TMPDIR` and `CARGO_TARGET_DIR` under the worktree's `.scratch/`.

The last report line names the extracted directory. To repeat extraction from the same stopped grid, use `cargo xtask live seated-cross-fixtures <grid-capture-directory>`. Raw proxy and UDP captures stay in scratch.

To install a new capture, set `capture_dir` to the extracted directory. From the worktree root, copy the thirteen redacted files and regenerate their manifest in replay order.

```sh
set -- eastbound.access.json eastbound.agent.json eastbound.crossed.json eastbound.request.http eastbound.response.http observer.cap rider-away.cap rider-home.cap westbound.access.json westbound.agent.json westbound.crossed.json westbound.request.http westbound.response.http
for file
do
  cp "$capture_dir/$file" "fixtures/seated-cross/$file" || exit 1
done
(cd fixtures/seated-cross && sha256sum "$@" > SHA256SUMS)
```

## Files and replay

The eastbound and westbound HTTP files contain the object POST and its paired answer as seen by the destination proxy. The request body retains the destination region name and includes the original XML2 in `sog` and the inventory item XML in `extra`. The seeded linkset has no script state and no sit target. Extraction checks both region proxy streams before selecting the object exchanges. Each object reply is HTTP 200 with the four-byte body `True`. The captured `modified` field is the JSON boolean true in both directions. The posted linkset is one root and one child. The root's group position is (130, 128, 27.94) eastbound and (8, 128, 27.94) westbound. The child offset is (1, 2, 0.5).

Each direction also keeps the rider's `QueryAccess`, the `AgentData` PUT, and the source's `CrossedRegion`. The border-cross `QueryAccess` body has no `viaTeleport` key. The fixture stores that as null. Login queries, which set `viaTeleport` true, stay out of these files. `AgentData` reports success with the body `true`, crossing flags 3 (crossing and sitting), and `parent_part` equal to the root. The appearance blob is a SHA-256 digest. `CrossedRegion` names the destination handle and the arrival position.

The three viewer files use the repository's FERROCAP1 format. `rider-home.cap` keeps the sit request, the sit response, the eastbound edit, and the linkset updates on the rider's home circuit, including the return at x=248. `rider-away.cap` keeps the westbound edit and the seated avatar on the neighbour. `observer.cap` keeps the linkset at x=8 and no edit. Packet order, local IDs and parent references are evidence. Extraction checks that each decoded datagram to be filtered or redacted re-encodes to the original bytes before removing unrelated blocks or replacing identifiers. The edit's session ID is cleared, test-account IDs are replaced by aliases, and the HTTP files omit endpoint and authentication headers. Object and asset UUIDs came from the synthetic seed.

`cargo test -p xtask replay_pin9_seated_crossing_both_ways` reads both HTTP exchanges, both agent transfers, both event-queue messages and the three viewer streams, and verifies the thirteen files against SHA256SUMS. `one_byte_in_the_sit_datagram_fails_reencode` changes one byte of a full update and requires the extractor to reject it. A fresh capture can have different packet sequences, local IDs and timing. Notes from this capture are in [docs/found/Q76b.md](../../docs/found/Q76b.md).
