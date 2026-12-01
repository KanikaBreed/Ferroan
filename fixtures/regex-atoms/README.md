# .NET regex atoms

`patterns.json` is the corpus. `digest.json` is the SHA-256 of the canonical lines, and `literals.json` is every pattern's atom list. .NET 10.0.14 wrote both result files under culture `en-US`. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`, whose build targets `net10.0`. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14` and the current culture is `en-US`.

A canonical record is the pattern, then the atom tags. A tag is one interpreter opcode after `Reduce`: `one`, `not`, `set`, `multi`, `ref`, `refi`, `cond`, `else`, an anchor, or `ahead`, `behind`, `notahead`, `notbehind` and `atomic` after the atoms they wrap. `refi` is a backreference parsed under `(?i)`. `else` is the jump between the yes and no of a backreference conditional. A quantified character is absent, the way `Oneloop` drops it. The tags are not a Ferroan round trip. The parser still does not match.

Regenerate from this repository:

```
dotnet run --project tools/regex-oracle -- --atoms fixtures/regex-atoms/patterns.json fixtures/regex-atoms/digest.json fixtures/regex-atoms/literals.json
```

[tools/regex-oracle](../../tools/regex-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-regex` checks the committed digest and the literal tags against [ferroan-regex](../../crates/ferroan-regex/README.md).
