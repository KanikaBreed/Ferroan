# Pin9 compressed threshold packets

Two fixed blocks cross the compressed payload cut. The bytes come from Pin9 `LLUDPZeroEncoder` and the split transcribed from `Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs` 5441–5525 at `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. The region handle is `0x0102030405060708` and the time dilation is 65535, so the header itself leaves no pending zeros. `MAXPAYLOAD - 200` is position 1000.

| File | What it holds |
| --- | --- |
| [block-0.bin](block-0.bin) | 979 bytes of `0x11`, then four zero bytes. Encoding stops at position 997 with those four zeros still pending |
| [block-1.bin](block-1.bin) | Five bytes of `0x22`, then two zero bytes. Encoding this block reaches position 1000 |
| [packet-0.bin](packet-0.bin) | The datagram of the first block. Its count is 1. It ends with the carried run `00 04` and does not contain `0x22` |
| [packet-1.bin](packet-1.bin) | The datagram of the second block, encoded again from a clear zero run. Its count is 1 and it ends with `00 02` |
| [meta.json](meta.json) | The pin, the cut at position 997, counts 1 and 1, carried runs 4 and 2, packet lengths 999 and 25, and SHA-256 `c760a51415ad1db0f60c4bee1803769531f595b012a4ba96df8636fb96e727f2` of the two datagrams |

The first packet is the bytes Pin9 would hand to `SendUDPPacket` after restoring the pending run. The second packet is the bytes after `Finish` on the re-encoded block.

## Reproduce

From the repository root:

```sh
cargo xtask compressed-split verify
```

`cargo test -p ferroan-client pin9_compressed_threshold_keeps_both_packets_and_the_pending_zeros` compares both bodies, the block counts and the carried zeros with these datagrams. `generate` rewrites the directory from the same pinned encoder.
