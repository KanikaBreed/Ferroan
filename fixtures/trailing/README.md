# C# trailing-block capture

`improved-instant-message.bin` is the 191-byte reliable datagram captured from
Tranquillity `858321883f5487a5d192d36ea9d7b90fa468310c` during the preserved Q10
Ferrobot standalone scenario. `LLClientView.SendInstantMessage` writes the
187-byte libopenmetaverse prefix, then four bytes for `EstateBlock.EstateID = 0`,
and nothing after them. This is not a C# bug: Ferroan's template adds that one
block to libopenmetaverse's layout (docs/PROTOCOL.md). The manifest's
`metadata_count_present: false` records that no byte follows `EstateID`.

Pin10 (`7dbaf74dd6d4c520d31875b7e37a31fade29323a`) has the same
`ImprovedInstantMessageHeader` and `SendInstantMessage`, 99 lines, as the capture
revision (Q409).

Pin3 (`40432e0f83d3802434f898a4e28687bd977d5cf5`) leaves the complete `SendInstantMessage` method unchanged. Pin4 (`f67db54399c027fd74e5aefcb2193905b4dc1646`) changes `LLClientView.cs` only in `Kick` throttle category and `PartsInLinkOrder` iteration; `SendInstantMessage` is not in that diff. This historical fixture retains its original capture revision and bytes; `audited_reference_revision` records the source audit, not a new capture. The selector accepts fresh traffic that carries the current pin's channel, so the historical raw capture cannot be passed off as Pin4 evidence.

Regenerate from the private raw UDP capture under `.scratch/`:

```sh
cargo xtask live trailing-fixtures <udp-capture>
```

The selector first checks every raw datagram for lossless re-encoding. It requires
a preceding arrival with the exact pinned C# channel/version for the IM recipient
and the harness's synthetic IM text marker. It then replaces identities,
timestamp and text directly in the captured bytes, preserving their lengths.
The manifest records these replacements and the selected record. No serializer
constructs the fixture. Raw captures and generated test credentials stay ignored.

`captured_csharp_im_keeps_its_estate_block_and_nothing_after_it` checks the exact
captured framing, the four-byte suffix and a complete byte-for-byte re-encoding.
`crates/ferroan-protocol/tests/estate_block.rs` also reads this capture. The
generated template extension fixture under `fixtures/oracle` is a separate layout
test, not captured server traffic.
