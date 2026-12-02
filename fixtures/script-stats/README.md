# Script stats

`tools/script-stats-oracle` runs the pinned `SimStatsReporter` and `LLClientView.SendSimStats` on .NET 10.0.14, culture en-US. Each frame's ticks go through `Scene.GetAndResetScriptExecutionTime`. This runtime's `Stopwatch.Frequency` is 1000000000, and every case uses that frequency. A tick count of 999999 is still under one millisecond. 12500000 ticks is 12 milliseconds. 16777217000000 ticks is 16777217 milliseconds. The reporter scales that sum and rounds the event product. The datagram is the buffer `SendSimStats` queues, sequence still 0. The three-pair block is active scripts (id 15), script events per second (id 31), then script milliseconds (id 10), taken from the reporter's array.

```sh
MSBUILDDISABLENODEREUSE=1 dotnet run --project tools/script-stats-oracle -- fixtures/script-stats/cases.json fixtures/script-stats/digest.json fixtures/script-stats/literals.json
```

The command is not part of `cargo xtask check`. `cargo test -p ferroan-scripting --test script_stats` rebuilds the canonical text and compares the digest and the literals. The live smoke checks that `ScriptMS` and `ScriptEps` move when a script runs and return to zero when none does. It does not compare those live numbers bit for bit.
