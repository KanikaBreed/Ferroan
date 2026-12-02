# Pin9 compressed threshold packets

Fifteen stored boxes cross the compressed payload cut inside Pin9 `ProcessEntityUpdates`. The bytes are the task datagrams `FlushPrimUpdates` queued after `AddRestoredSceneObject`, at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. The region handle is `1099511628032000` (region 1000, 1000). Time dilation is 65535. `MAXPAYLOAD - 200` is position 1000.

Each box is an ordinary prim. Its compressed block is 119 bytes and declares 113 data bytes. The fifteenth block crosses position 1000 while four zeros are still pending, so that run stays on the first packet and the block is encoded again on the second. `Scene.cs` 869 draws a random local-id start. The oracle sets the counter so the first admitted part is local id 846599900.

| File | What it holds |
| --- | --- |
| [packet-0.bin](packet-0.bin) | The first datagram, 1000 bytes. Its count is 14. It ends with the carried run `00 04` |
| [packet-1.bin](packet-1.bin) | The second datagram, 90 bytes. Its count is 1. It is the fifteenth block encoded again, and it ends with `00 04` |
| [blocks.bin](blocks.bin) | The fifteen decoded blocks. Each record is a little-endian `u32` length and then the block bytes |
| [split.txt](split.txt) | Region handle, dilation, counts 14 and 1, carried zeros 4 and 4, and the threshold part UUID `71000000-0000-4000-8000-00000000000f` |
| [meta.json](meta.json) | The pin, packet lengths, membership, local ids 846599900–846599914, and SHA-256 `6fcf641d3a017899c7b5e9e4d3b8ec2d7672c96bc2a94a2fa4b118c1262b7ec3` of the two datagrams |

The first packet is what Pin9 queues after restoring the pending zero run. The second packet is the threshold part encoded again from a clear zero run. That part is only on the second packet.

## Reproduce

From the repository root:

```sh
cargo xtask compressed-split verify
```

`cargo test -p ferroan-client pin9_compressed_threshold_keeps_both_packets_and_the_pending_zeros` compares both bodies, the block counts and the carried zeros with these datagrams. `generate` rewrites the directory from the same pinned sender.
