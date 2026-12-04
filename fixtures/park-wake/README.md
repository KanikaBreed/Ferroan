# Park and wake

`header.txt`, `source.lua`, `replay.txt` and `digest.sha256` are written by `tools/park-wake-oracle` from Tranquillity at `7dbaf74dd6d4c520d31875b7e37a31fade29323a` (Pin10) and SLua at `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1`.

`source.lua` is the body of the quanta preemption test in SLua `tests/SLExecutor.test.cpp` at `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1` (MIT). `replay.txt` is a constructed trace of the wake rule in `PhloxExecutionScheduler.CheckSleepingScripts`. It is not a captured scheduler log. The digest is SHA-256 over the header, the source and the replay, in that order. The resume cap of 32 is Ferroan's. The native test still asserts that the Resident policy preempts `source.lua`.
