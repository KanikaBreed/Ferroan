# Park and wake

`header.txt`, `source.lua`, `replay.txt` and `digest.sha256` are written by `tools/park-wake-oracle` from Tranquillity at `41f18f983bb2bfc82e033fed410d361ba57d5aa4` and SLua at `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1`.

`replay.txt` is the scheduler's wake rule on a short injected clock. `source.lua` is the body of the pin's quanta preemption test. The digest is SHA-256 over the header, the source and the replay, in that order. The resume cap of 32 is Ferroan's.
