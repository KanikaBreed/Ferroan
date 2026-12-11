# ferroan-protocol

LLUDP messages and packet framing for the template Tranquillity speaks.

The generator, codec and reliability window were written for Ferroan from C# sources and contain no Aurora Viewer code (Q406): libopenmetaverse `ProtocolManager.LoadMapFile` (template grammar), `_Packets_.cs` (block layout, `ValidIDs`), `Header`, `Helpers.ZeroDecode` and `Quaternion` at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`, and Tranquillity `LLUDPServer.ZeroEncode`, `SendPacketFinal` and `UnackedPacketCollection` at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. `message_template.msg` keeps all 478 messages, headers and existing blocks from libopenmetaverse `data/message_template.msg` at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`, and appends one block: `ImprovedInstantMessage`'s `EstateBlock` (Single, `EstateID` U32), the four bytes Tranquillity's `LLClientView.SendInstantMessage` writes after `BinaryBucket` at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`. Since Q409 nothing in the crate comes from the Second Life viewer template: the eight viewer layouts it used to append were re-derived from Tranquillity, and only that one is kept.

[docs/PROTOCOL.md](../../docs/PROTOCOL.md) lists the template differences and the C# sender and reader audit behind the added block. Generated `omitted_trailing_blocks` metadata preserves missing Single blocks and absent Variable counts without turning them into explicit zero-count bytes. The five Aurora-only messages remain undefined.

`build.rs` emits encode and decode for every message. `scrub_datagram` replaces session UUIDs; UUIDs whose names end in `ID`/`Id` and name an agent, user, owner, creator, abuser or reporter; circuit codes; every `IPADDR`, and variable fields named Name, FromName, FromAgentName, FirstName, LastName, UserName, NameValue or ObjectOwner. A variable field whose name contains password, passwd, secret, token or email is replaced the same way. The placeholders are fixed. Other object UUIDs stay. `SourceID` stays. Chat text stays. Quaternion fields use `Quaternion.ToBytes` / `FromBytes`, not `GetBytes` and not a glam normalize-and-flip. `IPADDR` is stored as the four little-endian wire bytes. `IPPORT` is big-endian.

## Overview

LLUDP messages generated from libopenmetaverse's `message_template.msg`, plus framing, zero-coding, appended acks and capture redaction. See [docs/PROTOCOL.md](../../docs/PROTOCOL.md).

The bot and region circuit share bounded sequence, duplicate-history and retry-window accounting in `ferroan-protocol::reliability`; each keeps its own ACK timing and retry policy.

## Fixtures

`tests/oracle_fixtures.rs` re-encodes every `family = packet` file under `fixtures/oracle` and requires the same bytes. There are 478 of them. `cargo xtask oracle generate` writes them and checks each class packet against `Packet.ToBytes`. `cargo xtask oracle verify` repeats that check in the [Linux live workflow](../../.github/workflows/live.yml). Ordinary CI runs the Rust fixture tests; fixture generation remains an explicit update step.

One `packet-extension` case, `ImprovedInstantMessage`, checks the extended layout and its unchanged raw libopenmetaverse prefix. The separate [C# IM capture](../../fixtures/trailing/README.md) shows the actual server writes `EstateBlock` and nothing after it; it re-encodes at exactly 191 bytes. `tests/estate_block.rs` checks both, the default message's four zero bytes, a partial block, and bytes after the block, which are left unread as the C# library leaves them.

387 messages have an OpenMetaverse packet class and match `ToBytes`. `TestMessage` and `ViewerStats` then throw inside `BuildPacket` because a fixed-count block is left as nulls. The oracle does not require `BuildPacket`. The other 91 messages have no class. They use the same encoder, which the class matches justify.

## Limits

A datagram over 4096 bytes, or a zero-code expansion over 256 KiB, is `DecodeError::Malformed`. OpenMetaverse does not apply the expansion cap. Appended acks stop at 255 or when another ack would make the datagram reach `LLUDPServer.MTU` (1400). The framer appends the acks it is given. Tranquillity's send path usually does not append acks on a reliable or still-zerocoded packet. That policy belongs to the circuit.

`protocol-fuzz` reads one datagram from stdin and parses it. `cargo xtask check` compiles it.

## Not claimed

No viewer has been shown these datagrams. Message splitting (`ToBytesMultiple`, the 1200-byte variable-block size) is not implemented. A non-empty extra header is rejected on re-encode. Zero-coding with a non-empty extra is not claimed.
