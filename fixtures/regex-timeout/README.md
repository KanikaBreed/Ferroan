# What a 250 ms match writes

`cases.json` is the corpus: a pattern, a subject and a UTF-16 start. `digest.json` is the SHA-256 of the canonical text, and `literals.json` is every case. .NET 10.0.14 wrote both result files, with the culture at `en-US` and `Regex` constructed with a 250 ms timeout. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`, whose `ScriptRegex.MatchTimeout` is that same 250 ms. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A canonical record is the pattern, the subject and the start, then each successful group's index and UTF-16 units, then `END`, or `ERR` and `RegexMatchTimeoutException.Message`. One case finishes. `(a+)+b` on 24 `a` characters is the case the runtime still backtracks until the deadline. `x|(a+)+b` on `x` followed by 30 `a` characters matches the first alternative at once and then times out on the next search. The record is the timeout error: `osMatchString` drops groups already gathered. The script shout is not this text. `Regex.IsMatch` for that subject is in [fixtures/regex-is-match](../regex-is-match/README.md).

Regenerate from this repository:

```
dotnet run --project tools/regex-oracle -- --timeout fixtures/regex-timeout/cases.json fixtures/regex-timeout/digest.json fixtures/regex-timeout/literals.json
```

[tools/regex-oracle](../../tools/regex-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-regex` checks the committed digest and the literal records against [ferroan-regex](../../crates/ferroan-regex/README.md).
