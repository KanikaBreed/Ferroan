# What a 250 ms first match writes

`cases.json` is the corpus: a pattern, a subject and a UTF-16 start. `digest.json` is the SHA-256 of the canonical text, and `literals.json` is every case. .NET 10.0.14 wrote both result files, with the culture at `en-US` and `Regex.IsMatch` on a `Regex` constructed with a 250 ms timeout. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. `osRegexIsMatch` and `iwMatchString` use `IsMatch`, so only the first match runs. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A canonical record is the pattern, the subject and the start, then `OK` and `1` or `0`, or `ERR` and `RegexMatchTimeoutException.Message`. `x|(a+)+b` on `x` followed by 30 `a` characters returns 1. The same subject under `Match` and `NextMatch` times out on the second search, in [fixtures/regex-timeout](../regex-timeout/README.md). `(a+)+b` on 24 `a` characters still raises the timeout on the first search.

Regenerate from this repository:

```
dotnet run --project tools/regex-oracle -- --is-match fixtures/regex-is-match/cases.json fixtures/regex-is-match/digest.json fixtures/regex-is-match/literals.json
```

[tools/regex-oracle](../../tools/regex-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-regex` checks the committed digest and the literal records against [ferroan-regex](../../crates/ferroan-regex/README.md).
