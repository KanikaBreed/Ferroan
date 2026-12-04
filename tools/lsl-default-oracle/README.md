# Default script oracle

Compiles `Constants.cs` and `DefaultLuaScript.cs` from the pinned Tranquillity checkout and writes the two default script texts. The stubs exist only so that compile does not build the rest of the tree. The C# sources are not copied.

`FERROAN_REF` is the parent of that checkout. When it is unset, the program uses `Git/reference` under the home directory. The checkout must be at the `OpenSim-Tranquillity` revision in [REFERENCES.md](../../docs/REFERENCES.md), which `tools/oracle-pins/ReferencePins.cs` reads, and clean. The runtime must report `10.0.14`. Build output goes under `.scratch/lsl-default-oracle/`.

```
MSBUILDDISABLENODEREUSE=1 dotnet run --project tools/lsl-default-oracle -c Release -- fixtures/script-default
```

The command is not part of `cargo xtask check`.
