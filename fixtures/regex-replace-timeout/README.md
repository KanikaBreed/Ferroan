# What a 250 ms replacement writes

`cases.json` is the corpus: a pattern, a subject, a replacement, a count and a UTF-16 start. `digest.json` is the SHA-256 of the canonical text, and `literals.json` is every case. .NET 10.0.14 wrote both result files, with the culture at `en-US` and `Regex.Replace` on a `Regex` constructed with a 250 ms timeout. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. `osReplaceString` uses that call. One deadline covers the whole replacement. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A canonical record is the pattern, the subject, the replacement, the count and the start, then `OK` and the UTF-16 units of the result, or `ERR` and the exception message. A count of 0 returns the subject and does not search. `(a+)+b|x` on 64 copies of 16 `a` characters and one `x` passes each `Match` inside 250 ms and raises the timeout from `Replace`. `(a+)+b` on 24 `a` characters raises it on the first search. The script shout is not this text.

Regenerate from this repository:

```
dotnet run --project tools/regex-oracle -- --replace-timeout fixtures/regex-replace-timeout/cases.json fixtures/regex-replace-timeout/digest.json fixtures/regex-replace-timeout/literals.json
```

[tools/regex-oracle](../../tools/regex-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-regex` checks the committed digest and the literal records against [ferroan-regex](../../crates/ferroan-regex/README.md).
