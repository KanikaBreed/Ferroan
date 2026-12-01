# Script stats

`tools/script-stats-oracle` runs the Pin9 formulas for `ActiveScripts`, `ScriptMS` and `ScriptEps` on .NET 10.0.14, culture en-US. Each frame's stopwatch ticks become milliseconds with `(ticks * 1000) / frequency`, that `long` becomes `float`, and those floats are added before `perframefactor` scales them. `ScriptEps` is `Math.Round` of the `float` product, ties to even. The block is three little-endian pairs, viewer-slot order: active scripts (id 15), script events per second (id 31), script milliseconds (id 10).

```sh
MSBUILDDISABLENODEREUSE=1 dotnet run --project tools/script-stats-oracle -- fixtures/script-stats/cases.json fixtures/script-stats/digest.json fixtures/script-stats/literals.json
```

The command is not part of `cargo xtask check`. `cargo test -p ferroan-scripting --test script_stats` rebuilds the canonical text and compares the digest and the literals. The live smoke checks that `ScriptMS` and `ScriptEps` move when a script runs and return to zero when none does. It does not compare those live numbers bit for bit.
