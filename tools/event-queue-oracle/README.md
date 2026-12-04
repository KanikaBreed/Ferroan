# Event queue oracle

Reads Phlox `RuntimeState.QueueEvent` and `PhloxExecutionScheduler`'s queue pre-check at the Tranquillity pin. It fails if the depth, the half-depth other-answer limit, or the four overflow events are not the ones those files name. It writes a short accept/drop fixture. It does not build the Phlox project. It is not part of `cargo xtask check`. The revisions it requires are read from the `OpenSim-Tranquillity` rows of [REFERENCES.md](../../docs/REFERENCES.md) by `tools/oracle-pins/ReferencePins.cs`, so a pin move needs no change here.
