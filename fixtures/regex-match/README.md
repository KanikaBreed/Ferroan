# What a match captures

`cases.json` is the corpus: a pattern, a subject and a UTF-16 start. `digest.json` is the SHA-256 of the canonical text, and `literals.json` is every case. .NET 10.0.14 wrote both result files, with the culture at `en-US`. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`, whose build targets `net10.0`. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A canonical record is the pattern, the subject and the start, then one line per successful group of every `Match` and `NextMatch` (`Index`, then the UTF-16 units of `Value`), then `END`. A miss has no group lines. A start past the subject is `ERR` and `ArgumentOutOfRangeException.Message`. Newlines in the pattern or the subject are written as the two characters `\` and `n` so each header stays one line. The group order is `foreach (Group g in match.Groups)` with the unsuccessful entries left out, which is the sequence `osMatchString` pushes.

Regenerate from this repository:

```
dotnet run --project tools/regex-oracle -- --matches fixtures/regex-match/cases.json fixtures/regex-match/digest.json fixtures/regex-match/literals.json
```

[tools/regex-oracle](../../tools/regex-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-regex` checks the committed digest and the literal records against [ferroan-regex](../../crates/ferroan-regex/README.md).
