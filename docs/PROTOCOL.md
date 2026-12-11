# LLUDP messages

Ferroan follows Tranquillity's observable datagrams. This note records the generator's template sources, the one block added to libopenmetaverse's layouts, and the framing and fixture checks.

## Which template

The generator reads [crates/ferroan-protocol/message_template.msg](../crates/ferroan-protocol/message_template.msg). Its base is libopenmetaverse `data/message_template.msg` at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`: all 478 messages, their numbers, flags and existing fields remain. One message adds one block: `ImprovedInstantMessage` ends with `EstateBlock` (Single, `EstateID` U32), the four bytes Tranquillity writes after `BinaryBucket` (below). Nothing comes from the Second Life viewer template. Until Q409 eight messages appended nine blocks from it; Q409 re-derived each from what Tranquillity sends and reads at Pin10 and kept only `EstateBlock`. The oracle validates that the committed template is the pinned libopenmetaverse base plus exactly this block. Provenance and licences are recorded in [NOTICE.md](../NOTICE.md) and the crate headers.

Aurora Viewer `crates/aurora-msg/message_template.msg` at `48cb76e830a13965ac080128bb874afedda86d69` has 483 messages. Its differences from the libopenmetaverse base are summarized below. Ferroan does not import that whole template. Tranquillity links libopenmetaverse but also writes some packets directly, so its wire layout can include viewer blocks missing from the linked library's generated classes.

The generator, codec and reliability window were rewritten for Ferroan from the C# sources (Q406) and contain no Aurora code: libopenmetaverse `ProtocolManager.LoadMapFile`, `_Packets_.cs`, `Header`, `Helpers.ZeroDecode` and `Quaternion` at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`, and Tranquillity `LLUDPServer` and `UnackedPacketCollection` at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` (unchanged at Pin10 in the parts followed). The original behavior reference is Tranquillity `858321883f5487a5d192d36ea9d7b90fa468310c`, together with its pinned libopenmetaverse implementation. A template-only comparison does not replace checking actual C# sends.

## Messages only Aurora has

These five messages are in the viewer template and not in libopenmetaverse. Ferroan does not define them. `reencode_datagram` returns an error for an unknown message number.

| Message | Aurora header |
| --- | --- |
| `RetrieveIMsExtended` | Low 427, Trusted, Unencoded |
| `JoinGroupRequestExtended` | Low 428, Trusted, Unencoded |
| `CreateGroupRequestExtended` | Low 429, Trusted, Unencoded |
| `ObjectBypassModUpdate` | Low 431, NotTrusted, Zerocoded |
| `GameControlInput` | High 32, NotTrusted, Zerocoded |

`GameControlInput` is the only one on the viewer-to-simulator path. The other four are trusted (simulator or grid) messages. None of them share a number with a libopenmetaverse message of the same frequency.

## Header flags

On the 478 shared messages, frequency, number, trust and zero-coding agree. Three Aurora headers add `UDPDeprecated` and the libopenmetaverse header does not:

| Message | Shared header | Aurora only |
| --- | --- | --- |
| `ParcelProperties` | High 23, Trusted, Zerocoded | `UDPDeprecated` |
| `RoutedMoneyBalanceReply` | Low 315, Trusted, Zerocoded | `UDPDeprecated` |
| `SetSimPresenceInDatabase` | Low 23, Trusted, Unencoded | `UDPDeprecated` |

The flag is a viewer annotation. It does not change the message number or the body. Ferroan follows libopenmetaverse and does not treat the messages as deprecated. `OpenCircuit` is `UDPBlackListed` in both templates.

## Blocks added to libopenmetaverse

Q409 re-derived the trailing blocks from Tranquillity at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`: its `Source/` senders and handlers, and the OpenMetaverse classes it links. Pin10 does not build libopenmetaverse from source; `Directory.Build.props` references the `UtopiaSkye.OpenMetaverse` 1.2.9 package. Reflection over that package's `OpenMetaverse.dll` lists these block fields:

| Message | Blocks in the OpenMetaverse 1.2.9 class Pin10 links |
| --- | --- |
| `AlertMessage` | `AlertData`, `AlertInfo[]` |
| `AvatarAppearance` | `Sender`, `ObjectData`, `VisualParam[]`, `AppearanceData[]`, `AppearanceHover[]` |
| `ChildAgentUpdate` | `AgentData`, `GroupData[]`, `AnimationData[]`, `GranterBlock[]`, `NVPairData[]`, `VisualParam[]`, `AgentAccess[]`, `AgentInfo[]` |
| `ImprovedInstantMessage` | `AgentData`, `MessageBlock` |
| `RegionInfo` | `AgentData`, `RegionInfo`, `RegionInfo2`, `RegionInfo3[]` |
| `InviteGroupResponse`, `SimStatus`, `TransferInventory` | no class |

Each class ends where the libopenmetaverse template at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b` ends. Its `ToBytes` writes nothing more and its `FromBytes` stops there, ignoring any bytes after.

### Kept: `ImprovedInstantMessage.EstateBlock`

`LLClientView.SendInstantMessage` writes the IM by hand. After `BinaryBucket` it writes four zero bytes, under the comment `//EstateBlock does not seem in use TODO` and a commented-out `Utils.UIntToBytesSafepos(m_scene.RegionInfo.EstateSettings.EstateID, data, pos)`. So the block is named `EstateBlock`, it is Single, and its one field `EstateID` is a little-endian U32. Nothing follows it. The datagram is reliable and unencoded although the template marks the message Zerocoded (`ImprovedInstantMessageHeader`: "not doing spec zeroencode on this"). The header and method, 99 lines, are identical at Pin10 and at `858321883f5487a5d192d36ea9d7b90fa468310c`, where the [trailing-block capture](../fixtures/trailing/README.md) was taken. `HandlerImprovedInstantMessage` reads the library class, which stops at `BinaryBucket`: Tranquillity never reads `EstateID`. The four zero bytes are why the block is kept: without them Ferroan's re-encode of the C# IM was four bytes short (the Q10 capture failure).

Ferroan's IM default writes `EstateID` 0, as C# does. Q10's companion bot in `xtask/src/ferrobot.rs` sends that default. No region server sender exists yet.

### Dropped

None of these is written or read by Pin10: no `Source/` file names the block or a field only it has, and the linked classes above do not have it. Ferroan's own senders left all of them absent, so dropping them changes no byte Ferroan writes.

| Message | Dropped block | Pin10 sender | Pin10 reader |
| --- | --- | --- | --- |
| `AlertMessage` | `AgentInfo` | `SendAlertMessage` writes `AlertInfo` (count 0 or 1) through the class. Three commented-out `AgentInfo` lines are not a send path. | No UDP handler |
| `AvatarAppearance` | `AttachmentBlock` | `SendAppearance` writes the body by hand and ends after one `AppearanceHover` vector | No UDP handler |
| `ChildAgentUpdate` | `AgentInventoryHost` | No UDP sender. The HTTP agent update is a different format | No UDP handler |
| `ImprovedInstantMessage` | `MetaData` | `SendInstantMessage` ends at `EstateID` | Class stops at `BinaryBucket` |
| `InviteGroupResponse` | `GroupData` | No sender | No class, no handler |
| `RegionInfo` | `RegionInfo5`, `CombatSettings` | `SendRegionInfoToEstateMenu` writes the class with `RegionInfo3` empty | No handler (`RequestRegionInfo` and `GodUpdateRegionInfo` are other messages) |
| `SimStatus` | `SimFlags` | No UDP sender. `/simstatus` is HTTP | No class, no handler |
| `TransferInventory` | `ValidationBlock` | No sender | No class, no handler |

A peer that sends more bytes after the last block Ferroan defines is read as Tranquillity reads it: the defined blocks are decoded and the rest is left unread. A re-encode of such a datagram is shorter than what arrived, so a client datagram carrying those bytes does not pass the capture check's length comparison ([CAPTURES.md](CAPTURES.md)). No committed capture has one.

### Preserving an absent suffix

Generated messages with an optional trailing block sequence expose `omitted_trailing_blocks`. This records how many whole blocks at the end were absent. An absent Variable count and an explicitly encoded count of zero both decode to an empty collection, but have different omission metadata and therefore different re-encoded bytes. An entirely absent `EstateBlock` is recorded the same way. Appended ACKs remain outside the message body and cannot be mistaken for a trailing block.

The encoder omits a requested trailing suffix only while those blocks are empty, walking from the end and stopping at the first block that holds data. A block that holds data is written, and so is everything before it. An empty block is still written when `omitted_trailing_blocks` is zero, including an explicit zero Variable count. Variable emptiness is an empty collection; a collection of default elements is data. Single emptiness is `Default::default()`. The `ImprovedInstantMessage` default writes `EstateBlock` with zero, matching the C# server. Existing blocks retain their normal default emission. Q10's companion uses the IM default for its client-to-server test message.

A partly present trailing Single is not an error and is not zero-filled. That block and every later optional block are treated as omitted, and the leftover bytes are ignored, so re-encoding equals the prefix without the partial suffix. This matches libopenmetaverse `FromBytes`, which ignores bytes past its template, and Tranquillity, which never reads `EstateID`. A partial Variable block still returns `DecodeError::Eof`.

The region transfer module decides who receives an instant message and builds the grid XML-RPC fields. It does not send the viewer packet. That sender must pass `zerocoded: false` into the framer. C# `LLClientView.SendInstantMessage` uses a reliable header and leaves `MSG_ZEROCODED` commented out ("not doing spec zeroencode on this"), even though the template marks `ImprovedInstantMessage` Zerocoded. `Circuit` `send_message` takes the flag from `M::ZEROCODED`, so that sender has to override it.

This presence tracking also keeps an older `RegionHandshake` without a `RegionInfo4` count byte unchanged on replay. The old implementation decoded that missing count as zero but re-encoded a zero byte, which was not lossless. `Reader::take` is unchanged: a fixed-field read of up to 64 bytes at the exact end returns zero-filled bytes, while a partially available field returns an error. The message decoder does not ask `Reader` to read a short optional Single; it records that block as omitted instead.

## Message numbers

| Frequency | On the wire |
| --- | --- |
| High | one byte |
| Medium | `0xFF`, then one byte |
| Low | `0xFF 0xFF`, then a big-endian u16 |
| Fixed | the same four bytes as Low, with the low 16 bits of the template number |

The fixed messages in this template are `PacketAck` `0xFFFFFFFB` (Low `0xFFFB`), `OpenCircuit` `0xFFFFFFFC` (Low `0xFFFC`) and `CloseCircuit` `0xFFFFFFFD` (Low `0xFFFD`). Low numbers in the template stop at 430, so they do not collide with those three. The oracle stores the template number as a signed 32-bit integer, which is why `PacketAck`'s manifest `number` is `-5`. The wire bytes are `FF FF FF FB`.

## Framing

```text
[flags u8][sequence u32 BE][extra_len u8][extra...][message number][body...][ack u32 BE...][ack count u8]
```

| Flag | Bit | Meaning |
| --- | --- | --- |
| `APPENDED_ACKS` | `0x10` | ack list is present |
| `RESENT` | `0x20` | the sender is repeating the packet |
| `RELIABLE` | `0x40` | the receiver should ack it |
| `ZEROCODED` | `0x80` | the message number and body are zero-coded |

Zero-coding covers the message number and the body. The 6-byte header and the ack trailer stay raw. A run is `0x00` and a count. A count of 0 adds nothing, matching `Helpers.ZeroDecode`. A run of 256 zeroes is `00 FF` and a new run that starts at 1, because Tranquillity's `LLUDPServer.ZeroEncode` keeps the count in a `byte`.

`Packet.ToBytes` sets the zerocoded flag and writes the body raw. Encoding happens in `LLUDPServer.ZeroEncode`. The send path keeps the coded form when `coded length <= raw length`. Ferroan's `build_raw` does the same for every packet it sends. Acks are appended after that decision, so the trailer is never coded. A viewer decides differently: OpenMetaverse `Simulator.SendPacketData` keeps the coded form whenever `Helpers.ZeroEncode` fits `Packet.MTU` (1200), so a client datagram can be coded and longer than raw. A `ClassifiedInfoRequest` from the pinned client is 58 bytes raw and 59 on the wire with flags `0xC0`; `packet_tests.rs` carries those bytes.

`reencode_datagram` follows the zerocode flag on the datagram, not the template bit. Tranquillity sets the flag on messages the template marks Unencoded: `LLClientView.SendViewerTime` sets `Header.Zerocoded` on `SimulatorViewerTimeMessage`, and `terseUpdateHeader` is `MSG_RELIABLE | MSG_ZEROCODED` for `ImprovedTerseObjectUpdate` with the comment "zero code is not as spec". A capture round-trip has to reproduce those bytes. Packets this crate sends still take the flag from the template, except the viewer instant-message packet, which must pass `zerocoded: false` as described with the appended IM blocks. The region transfer module does not send that packet.

The extra header sits before the message number. Tranquillity writes `extra_len` 0. Ferroan skips extra before the number, which matches `Header.ToBytes` when the length is 0. `reencode_datagram` rejects a non-empty extra. A non-zero extra combined with zero-coding is not claimed: C# zero-codes everything after the 6-byte header, including the extra, and this crate zero-codes only the message number and body.

Appended acks stay in wire order. OpenMetaverse `Header.FromBytes` stores them reversed, so `FromBytes` then `ToBytes` swaps the ack bytes. Ferroan does not. Acks are a set for `Acknowledge`; the order does not change which packets are retired. Do not use that C# round trip as the ack oracle. The generated oracle packet fixtures have no acks.

`build_raw` appends as many caller-supplied acks as fit:

```text
while n < acks.len() && n < 255 && out.len() + 4 * n + 5 < MTU { n += 1 }
```

`MTU` is `LLUDPServer.MTU`, 1400. The final datagram is at most 1399 bytes when acks were appended. Tranquillity's `SendPacketFinal` uses that loop only when the flags byte is exactly `RELIABLE` (a still-set `ZEROCODED` bit skips it) and `UnackedMethod` is null. Reliable packets usually have `UnackedMethod` set, so they leave with no appended acks. This crate does not model that policy. It frames the acks it is given, including on a reliable or zerocoded packet. A circuit that wants Tranquillity's send policy passes an empty ack list in those cases.

`reencode_datagram` keeps the received flags byte's high nibble (`flags & 0xF0`) and clears `APPENDED_ACKS` before framing again. It codes the body exactly when the received datagram had `ZEROCODED` set, even when the coded form is longer, and leaves an unflagged body raw. That keeps the received coding choice, so a viewer datagram coded one byte longer than raw re-encodes as it arrived. For a datagram Tranquillity sent this is the same as its send path's rule, because `SendPacketData` already cleared the flag when coding would have been longer. It appends the received acks with the same loop, and sets `APPENDED_ACKS` only when at least one ack was written. Tranquillity's own loop runs while `ackCount < 256`, so a 256th ack can be appended and its count byte written as 0 ([TB252](TRANQUILLITY_BUGS.md)); Ferroan stops at 255.

A received datagram longer than 4096 bytes is rejected (`UDPPacketBuffer.BUFFER_SIZE`). Zero-expansion is capped at 256 KiB. OpenMetaverse does not cap it. A datagram of `00 FF` pairs that would grow past the cap is `DecodeError::Malformed`. An honest packet under 1400 bytes expands to well under the cap.

`OpenMetaverse.Packet.MTU` is 1200 and is the size at which `ToBytesMultiple` splits a variable block. This crate does not split messages. `CoarseLocationUpdate` cannot be split in C# either. Splitting waits for the circuit.

## Field layout

Numeric fields are little-endian. `BOOL` is a byte, 1 or 0. `LLUUID` is 16 bytes in network order. `LLVector3` is 12 bytes, `LLVector3d` 24, `LLVector4` 16, each component little-endian. `Fixed` is N raw bytes with no length (the template uses 4 and 32). `Variable 1` is a u8 length and then that many bytes. `Variable 2` is a little-endian u16 length and then that many bytes. The codec copies the bytes. It does not require a trailing NUL. `str_field` appends a NUL for a caller that wants the C# string shape.

A variable block is a count byte and then that many blocks. A multiple block is N copies and no count.

`IPADDR` is a little-endian u32. The template comment calls it "U32 encoded IP". The four bytes are stored in the order they appear on the wire, which is little-endian, not network order. `IPPORT` is a big-endian u16.

`LLQuaternion` uses `Quaternion.ToBytes` and `FromBytes(..., normalized: true)`, 12 bytes, not `GetBytes`. `ToBytes` writes `scale * X, Y, Z` with `scale = -1/sqrt(norm)` when W is negative and `1/sqrt(norm)` otherwise, when `norm > 1e-6 || norm < 0.9999`. `norm` is `LengthSquared`. On x86-64 with SSE4.1 that is `Sse41.DotProduct(q, q, 0xf1)`, and `DPPS` adds the products in pairs, `(x² + y²) + (z² + w²)`; the scalar branch other machines take adds left to right, and differs in the last bit of the written floats for about one quaternion in eleven. `quat_length_squared` and `ferroan-types`' `length_squared` use the x86-64 order ([D71](DECISIONS.md)). The oracle's `fixtures/oracle/bytes/quaternion-batch.bin` holds 4096 quaternions with their `ToBytes` and `GetBytes` bytes from OpenMetaverse on x86-64: raw components, normalized ones, normalized ones read back with `FromBytes`, scaled ones, and eight fixed edges including the zero quaternion, which C# on x86-64 writes as three `0xFFC00000` NaNs; Ferroan writes those bits on every machine, ARM64 included. Both crates' tests encode every record and compare the bytes, and check that the left-to-right sum would write other bytes for some of them and that some read-back records are not a fixed point. The other branch writes three zeroes and is the non-finite path. `FromBytes` sets W to `sqrt(1 - x² - y² - z²)` when that sum is greater than `1e-6`, and 0 otherwise. `pack_quat` is that rescaling for every outbound quaternion, including region packets. The rebuilt `w` is not the `w` that was scaled, so bytes just written are not always what a second call writes. Identity `(0, 0, 0, 1)` encodes as three zeroes. Ferrobot normalizes with glam and writes `x`, `y`, `z`. Some headings are not a fixed point of the rescaling. The capture check re-encodes a packet the server sent byte for byte, with each packed quaternion's x, y and z kept as read, so a valid C# packet cannot fail on its quaternions. A packet the client sent is compared field by field: a quaternion component may differ by at most `2e-6`, the header, the body length and every other byte must match, and the zero-coding must be canonical ([CAPTURES.md](CAPTURES.md)). A mismatch still writes `reencode-mismatch.log`. The bytes-family fixtures in `ferroan-types` still cover `GetBytes`. Packet fixtures use `ToBytes`.

## Fixtures

`cargo xtask oracle generate` retains the 478 libopenmetaverse datagrams under `fixtures/oracle/packet/` byte-for-byte and adds one extended datagram, `ImprovedInstantMessage`, under `fixtures/oracle/packet-extension/`. The original family is `packet`, the format is `datagram`, and the id is `packet/{Name}`. Each body is filled the same way:

| Field | Value |
| --- | --- |
| u8, i8 | `0x2A` |
| u16, i16 | `0x1234` |
| u32, i32, IPADDR | `0x01020304` |
| u64 | `0x0102030405060708` |
| f32, f64 | 1.5 |
| BOOL | true |
| LLUUID | `00112233-4455-6677-8899-aabbccddeeff` |
| LLVector3, LLVector3d | (1, 2, 3) |
| LLVector4 | (1, 2, 3, 4) |
| LLQuaternion | (0, 0, 0, 1), through `ToBytes` |
| IPPORT | `0x1234` |
| Variable | `11 22 33` |
| Fixed | `0xA5` repeated |
| Variable block | one element |
| Multiple block | the template count |

The header is sequence 0, reliable, extra length 0, no acks. Zero-coding is applied when the template says so, and the coded form is kept when it is not larger than the raw form.

387 messages have an `OpenMetaverse.Packets.{Name}Packet` class. For each original `packet` fixture, the generic encoder's datagram equals `ToBytes` plus the same zero-coding. These comparisons are unchanged by the added block. 385 of them also survive `Packet.BuildPacket`. Two do not, and that is an OpenMetaverse decoder bug, not a byte mismatch: the constructor allocates a fixed-count block as an array of nulls, and `FromBytes` fills the elements only when the length is not already the template count.

- `TestMessage.NeighborBlock` is `new NeighborBlockBlock[4]`.
- `ViewerStats.NetStats` is `new NetStatsBlock[2]`.

`ToBytes` still matches for both. The oracle counts the `BuildPacket` successes and does not require them. The decode recorded in the manifest checks the name and that the datagram is at least 7 bytes. It does not call `BuildPacket`.

The other 91 messages have no generated class. They use the same layout rules. The check that those rules match OpenMetaverse is the 387 class comparisons. The messages are `AddCircuitCode`, `NeighborList`, `AvatarTextureUpdate`, `SimulatorMapUpdate`, `SimulatorSetMap`, `SubscribeLoad`, `UnsubscribeLoad`, `SimulatorReady`, `SimulatorPresentAtLocation`, `SimulatorLoad`, `SimulatorShutdownRequest`, `RegionPresenceRequestByRegionID`, `RegionPresenceRequestByHandle`, `RegionPresenceResponse`, `UpdateSimulator`, `LogDwellTime`, `FeatureDisabled`, `LogFailedMoneyTransaction`, `UserReportInternal`, `SetSimStatusInDatabase`, `SetSimPresenceInDatabase`, `AvatarPickerRequestBackend`, `DirFindQueryBackend`, `DirPlacesQueryBackend`, `DirClassifiedQueryBackend`, `DirLandQueryBackend`, `DirPopularQueryBackend`, `GroupNoticeAdd`, `DataHomeLocationRequest`, `DataHomeLocationReply`, `NearestLandingRegionRequest`, `NearestLandingRegionReply`, `NearestLandingRegionUpdated`, `TeleportLandingStatusChanged`, `KickUserAck`, `SystemKickUser`, `AvatarPropertiesRequestBackend`, `RequestParcelTransfer`, `UpdateParcel`, `RemoveParcel`, `MergeParcel`, `LogParcelChanges`, `CheckParcelSales`, `ParcelSales`, `StartAuction`, `ConfirmAuctionStart`, `CompleteAuction`, `CancelAuction`, `CheckParcelAuctions`, `ParcelAuctions`, `ChatPass`, `EdgeDataPacket`, `SimStatus`, `AtomicPassObject`, `KillChildAgents`, `DataServerLogout`, `RequestInventoryAsset`, `InventoryAssetResponse`, `TransferInventory`, `TransferInventoryAck`, `FormFriendship`, `EventLocationRequest`, `EventLocationReply`, `MoneyTransferBackend`, `SetStartLocation`, `NetTest`, `SetCPURatio`, `SimCrashed`, `NameValuePair`, `RemoveNameValuePair`, `UpdateAttachment`, `RemoveAttachment`, `EmailMessageRequest`, `EmailMessageReply`, `InternalScriptMail`, `ScriptDataRequest`, `ScriptDataReply`, `InviteGroupResponse`, `TallyVotes`, `LogTextMessage`, `CreateTrustedCircuit`, `DenyTrustedCircuit`, `RequestTrustedCircuit`, `ParcelRename`, `SystemMessage`, `RpcChannelRequest`, `RpcChannelReply`, `RpcScriptRequestInbound`, `RpcScriptRequestInboundForward`, `RpcScriptReplyInbound` and `ScriptMailRegistration`.

The `packet-extension` fixture fills `EstateBlock` with the same field values. Its manifest records the Tranquillity revision and method, the appended block name and the original raw-prefix length before zero-coding. Its raw prefix must equal the original libopenmetaverse fixture. The appended bytes are template-generated layout evidence, not evidence that a C# server sent those values; the capture below is that evidence. Until Q409 there were eight such fixtures, one per viewer layout; the seven for dropped blocks were removed and the IM fixture lost its `MetaData` block.

`crates/ferroan-protocol/tests/oracle_fixtures.rs` calls `reencode_datagram` on every original and extended fixture, requiring identical bytes, exactly 478 original cases and one extension case. It also checks the extended body's original prefix. `tests/estate_block.rs` checks `EstateBlock` against the oracle and capture bytes: present, absent, partial, the default message, and bytes after it. The ordinary CI jobs run those Rust tests. `cargo xtask oracle verify` encodes each case again with the C# tool and compares; the [Linux live workflow](../.github/workflows/live.yml) runs that command with the pinned references and .NET SDK.

The separate [trailing-block capture](../fixtures/trailing/README.md) contains an actual 191-byte C# `ImprovedInstantMessage`: its 187-byte library prefix is followed by four zero bytes for `EstateBlock`, and nothing after them. `cargo xtask live trailing-fixtures <udp-capture>` requires the private raw capture to round-trip losslessly before replacing identities, timestamp and text directly at their existing lengths. The test `captured_csharp_im_keeps_its_estate_block_and_nothing_after_it` checks the recorded suffix, its presence metadata and complete byte-for-byte re-encoding. This captured evidence is separate from the generic oracle's extension fixtures.

Malformed datagrams return `DecodeError`. `Reader::take` and `Reader::var2` return `Eof` on a short tail and do not consume it. Generated decoders propagate that with `?` and loop only for a template count, at most 255 variable blocks. The unit tests cover a short header, an ack count that runs past the buffer, a zero-expansion bomb, and a zero run whose count is 0. `protocol-fuzz` reads stdin, truncates to 4096 bytes and calls `reencode_datagram`. `cargo xtask check` compiles it. It is not a coverage-guided fuzzer.

## Redaction

`scrub_datagram` is the capture scrub. It decodes one datagram, replaces session UUIDs with `00000000-0000-0000-0000-000000000002`, and replaces UUIDs whose name ends in `ID` or `Id` (compared case-insensitively) and contains Agent, User, Owner, Creator, Abuser or Reporter, plus the circuit block's `ID`, with `00000000-0000-0000-0000-000000000001`. `SimOwner`, `OwnerRole` and other names without the `ID` ending stay. U32 fields whose names end in `CircuitCode`, and `CircuitCode.Code`, become 1. Every `IPADDR` becomes `127.0.0.1`. Variable fields named Name, FromName, FromAgentName, FirstName, LastName, UserName, NameValue or ObjectOwner, and variable fields whose names contain password, passwd, secret, token or email, become the bytes of `Redacted`. Ports, other object UUIDs and chat text stay. `SourceID` stays, because that field is an agent id on some messages and an object id on others. The datagram is then encoded again, so a redacted capture is a Ferroan encoding of the scrubbed fields. [CAPTURES.md](CAPTURES.md) says to prove the raw datagram round-trips before that replacement.

## Not claimed

The oracle compares against libopenmetaverse's encoder and Tranquillity's zero-coding on Linux; a Windows oracle run was not done. Captured datagrams add C# send-path evidence, while the bot and region live scenarios are recorded in [LIVE.md](LIVE.md). Firestorm validation remains pending. The shared `reliability` module supplies bounded resend accounting. Category token buckets gate resends, land and task sends; the rates come from the viewer's `AgentThrottle`. Message splitting and the rest of the `SendPacketFinal` policy remain unimplemented. A non-empty extra header is rejected rather than re-encoded.
