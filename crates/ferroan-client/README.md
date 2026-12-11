# ferroan-client

The region side of one LLUDP circuit, the seed capability and the event queue, on tokio. `ferroan-region` serves one per viewer circuit. The frame thread the circuit posts to is in [`ferroan-scene`](../ferroan-scene/README.md).

## Circuit

One LLUDP circuit on tokio: `UseCircuitCode`, `RegionHandshake`, the viewer's reply, movement, throttle and window, pings, and `LogoutReply`.

The region starts at a 1000 ms retransmission timeout, samples ping round trips using C#'s filter, and retains unacked packets until ACK or circuit inactivity. Defaults are 60 seconds of silence, or 300 seconds while paused; active traffic can keep a circuit alive indefinitely.

The region's immediate `UseCircuitCode` ACK has sequence zero; established ACKs use ordinary sequence numbers. Its handshake announces configured region name/type/owner and typed region settings matching C#'s fresh-region defaults. A valid `CompleteAgentMovement` triggers reliable `AgentMovementComplete`, using the accepted login position and region identity. A Default-flag child stays unclamped at the posted start, with no physics actor, and that packet does not send `AgentMovementComplete`, mark the session root, or notify Presence.

Terrain adjustment remains planned. Datagram errors do not tear down the listener. Same-agent re-login cancels the old serving future and replaces its generation-scoped CAPS lease; a different agent still encounters the one-login bound. Logout sends C#'s reliable, zero-coded reply without waiting for an ACK.

## Teleports and animations

A local teleport sends its start immediately and queues its landing behind previously built avatar updates on Task. `AvatarAnimation` (`SendAnimations`) is built per viewer from the frame's set: the avatar's own viewer gets the animations that name another object first, with those objects, and every other viewer gets the set in order with none; it goes on the task outbox reliable and unencoded. `AgentAnimation` is checked for the circuit's ids and posted to the frame as one post carrying every block in order. A refused post stays on the circuit, oldest first, and is posted again on the next animation packet, the next motion flush and each maintenance pass (`region.inbound-retry`, 64 waiting posts). Only unsent local teleport replies count toward the teleport queue limit.

## Appearance edits

`AgentSetAppearance` is decoded and posted to the frame as one post carrying the size, the visual-parameter bytes and the texture entry; `SerialNum` is not read (C# ignores it) and the `WearableData` blocks are not read either — they feed the wearable cache [D171](../../docs/DECISIONS.md) records as unported. A refused post waits on the circuit and only the newest is kept, a viewer sending the packet once per bake without resending; `flush_motion` posts it again on the next motion or animation packet and each maintenance pass, as the coalesced posts do ([D39](../../docs/DECISIONS.md)). The frame runs the pin's conversion, stores and rebroadcasts the `GetBakesBytes` form and queues the deferred row write ([`ferroan-scene`](../ferroan-scene/README.md)); the recorded bytes are the `set_appearance` and `attribute_bits` sections of [fixtures/viewer-bakes](../../fixtures/viewer-bakes/README.md).

## Chat

A validated `UseCircuitCode` registers a local-chat listener. Each chat line retains its recipients while the frame supplies their positions. An object say on channel 0 is queued on those seats, and the circuit sends that `ChatFromSimulator`. `CircuitServer::chat_audience_source` gives a deliverer outside the serves the seats live at the moment it delivers (the region's start chat uses it for a script's later says); it holds the server weakly. `the_default_script_matches_the_phlox_recording` runs the default script and compares the datagram the near viewer's circuit sends with the one the pin's `LLClientView.SendChatMessage` makes of the call a real Phlox engine and the pin's `ChatModule` gave that viewer; the far viewer must get nothing (`fixtures/script-oracle/default.txt`, written by `tools/script-oracle`, P4.19).

## Seed capability and event queue

The seed answers a POST of capability names with `EventQueueGet`. The event queue holds an empty poll for 58 seconds and answers 502; delivered events use a randomly initialized id and `application/xml`.

## Throttles

The `AgentThrottle` category buckets gate resends, land, task and wind sends under one scene bucket per listener, with the `[ClientStack.LindenUDP]` client and scene caps. The wind bucket is the pin's `ThrottleOutPacketType.Wind` slot at the shipped 1750 B/s default; its `LayerData` leaves reliable and zero-coded, waits in the retry window like the land path's, and a newer wind update replaces one still waiting. A child `AgentPosition` scales that circuit's buckets by the distance factor. An arriving `AgentData` keeps its blob on the child slot, and the serve applies that blob at factor one when it publishes the tree, before a viewer `AgentThrottle`. The root packs `GetThrottlesPacked(1)` onto child positions and the hop `AgentData`.

## Name lookups

`UUIDNameRequest` is answered from a region name cache, or after a lookup on one bounded region queue with two workers (the account service, then GridUser's universal identifier, through `ferroan-region`'s `GridNames`); each `UUIDNameReply` goes on the task outbox. `AddCreatorUser` caches a Hypergrid creator with no expiry until the lookup replaces it. An id neither service knows gets no reply, then `Unknown` from the cached miss, as `UserManagementModule` does. The lookups never run on the circuit or the frame thread. The seed sets the PBR flag, and the material datagram goes on Task.

## Group agent data

A 386 `AgentDataUpdateRequest` whose packet ids match the circuit — the template's id check covers the agent and the session — routes to the login scene as `SceneCall::AgentDataUpdateRequest`. The bridge runs on a spawned task rather than the serve loop, as C#'s async registration does (`LLClientView.cs` 8568; `ProcessPacketMethod` 795–806 queues the handler on the client's job queue): the finished `SceneReply::AgentDataUpdate(SceneAgentData)` — the account name and the agent's active group id, name, title and powers — returns through a bounded channel to a select-loop arm, which queues one reliable zero-coded 387 `AgentDataUpdate` on the task outbox, the four strings NUL-terminated and capped at 255 bytes as `Util.StringToBytes256` does. At most 8 bridges run per circuit (`client.group-updates`); a request past that is dropped with a readout and its 386 gets no 387, and neither does one whose answer finds the channel full. Any other scene answer — including the region's no-group answer with the groups module off, or a failed lookup — sends nothing. The circuit does not cache the answer's group ids the way C#'s `LLClientView.SendAgentDataUpdate` does; [docs/found/Q745.md](../../docs/found/Q745.md) records the differences.

## Objects

`RequestObjectPropertiesFamily` and `ObjectSelect` are posted to the frame. A `DeRezObject` whose destination is Delete is collected by `TransactionID` and posted once every packet of that transaction has arrived. Property replies and `KillObject` leave on the task outbox. The circuit posts `ObjectAdd`, `ObjectName`, `ObjectDescription`, `ObjectDeselect`, `MultipleObjectUpdate`, `ObjectShape`, `ObjectExtraParams`, `ObjectClickAction`, `ObjectMaterial` and `ObjectFlagUpdate` onto the frame. `ObjectLink`, `ObjectDelink` and `ObjectDuplicate` post the same way, one post each and nothing back to the viewer: `ObjectLink` takes its first block as the parent and the rest as the children, as `HandleObjectLink` reads them, and a packet with fewer than two blocks posts nothing; `ObjectDelink` takes every requested id and the frame decides which is the root; `ObjectDuplicate` takes every block with the packet's raw group, offset and duplicate flags, and the frame folds the group through the login membership cache as the client's `IsGroupMember` check does. The scene's [link, unlink and duplicate paths](../ferroan-scene/README.md#link-unlink-and-duplicate) answer with the queued updates. Object-update, compressed, cached-probe and terse region words are FloatZeroOneToushort of the scene dilation, which starts at 1; one send pass samples it once and every packet of the pass, split or not, carries that word. `ObjectPermissions` is posted only when the packet agent and session match the circuit. `ObjectImage` is posted the same way after a per-circuit sequence check: a local id whose packet sequence is not newer is dropped, and the map resets after 30 seconds. The map keeps at most 100,000 local ids (`udp.image-sequences`); a new id past that is refused.

## Money

`EconomyDataRequest` and `MoneyBalanceRequest` are posted to the frame. A `MoneyBalanceRequest` passes the circuit's id check first: the pin's packet sets `NeedValidateIDs`, so `LLUDPServer` drops one whose agent or session disagrees with the circuit's before the event fires, and the module's own mismatch alert is unreachable from the wire — the frame keeps the branch as the module's behaviour. The economy data, the balance reply and the alert leave on the task outbox through the viewer feed. The circuit test compares each against the datagram the [money oracle](../../tools/money-oracle/README.md) captured (`fixtures/money/`), byte for byte.

## Viewer object cache

When `[ClientStack.LindenUDP] SupportViewerObjectsCache` is on, cachable groups leave as message 13 `ObjectUpdateCompressed`, reliable and zero-coded. The viewer feed rechecks selection and the five-minute edit clock before sending. A group is cachable at admission when its root is not an attachment, not temporary and not physical, and has no mesh-flag extra and no keyframe motion. Tree, grass and new tree estimate 64 bytes and other compressed parts 120, plus 18 on the first compressed list. A compressed packet splits at zero-encoder position 1000 once it already holds a block: the earlier packet keeps its pending zero run, and the block that crossed the limit is encoded again ([threshold packets](../../fixtures/compressed-split/README.md)). A handshake whose empty-cache bit is clear, with that setting, sends message 14 `ObjectUpdateCached` instead: the local id, the revised PseudoCRC and the client flags, reliable and not zero-coded, splitting after 98 records. When only an open probe datagram has room, the feed checks the next queue entry under the dequeue lock and leaves a full update for the next pass.
