# Memory oracle

Reads the Tranquillity pin and the slua pin. It checks `kDefaultMemoryLimit`, Phlox `llGetMemoryLimit` and `llSetMemoryLimit`, the resize test, and the co-resident test. It writes `fixtures/script-memory`. It does not run Ferroan. Ordinary `cargo xtask check` does not run it. The revisions it requires are read from the `OpenSim-Tranquillity` and `slua` rows of [REFERENCES.md](../../docs/REFERENCES.md) by `tools/oracle-pins/ReferencePins.cs`, so a pin move needs no change here.

```
dotnet run --project tools/memory-oracle -c Release -- fixtures/script-memory
```
