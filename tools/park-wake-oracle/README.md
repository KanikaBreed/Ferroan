# Park and wake oracle

Reads the pinned Phlox scheduler and the pinned SLua quanta test. It writes `fixtures/park-wake`. It does not build Phlox or SLua, and it does not change either checkout. It is not part of `cargo xtask check`. The revisions it requires are read from the `OpenSim-Tranquillity` and `slua` rows of [REFERENCES.md](../../docs/REFERENCES.md) by `tools/oracle-pins/ReferencePins.cs`, so a pin move needs no change here.

The sleep heap cap of 64 is Phlox `MAX_EVENT_QUEUE_DEPTH`. Phlox's own sleep heap has no cap. The resume cap of 32 is Ferroan's, so one stuck slice cannot spin the script thread. The quanta numbers, the script body and the wake rule come from the pin.
