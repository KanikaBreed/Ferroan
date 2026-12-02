# Compressed split oracle

`cargo xtask compressed-split generate` writes [fixtures/compressed-split](../../fixtures/compressed-split/README.md).
`cargo xtask compressed-split verify` rebuilds those bytes and requires the same files.

The tool builds the pinned `OpenSim.Region.ClientStack.LindenUDP` project and
runs `LLUDPZeroEncoder` through the compressed split in `LLClientView.cs`
(5441–5525) at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. The two blocks
are fixed: 979 bytes of `0x11` and four trailing zeros, then five bytes of
`0x22` and two trailing zeros. The first block stops at encoder position 997
with four zeros still pending. The second reaches position 1000, so Pin9 writes
that pending run onto the first packet and encodes the second block again.
The tool does not start a region.
