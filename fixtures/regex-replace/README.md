# What `Regex.Replace` writes

`cases.json` is the corpus: a pattern, a subject, a replacement, a count and a UTF-16 start. `digest.json` is the SHA-256 of the canonical text, and `literals.json` is every case. .NET 10.0.14 wrote both result files, with the culture at `en-US`. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`, whose build targets `net10.0`. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A canonical record is the pattern, the subject, the replacement, the count and the start, then `OK` and the UTF-16 units of the result, or `ERR` and the exception message. The pattern is parsed before the replacement, and both run before the count and the start. A count of 0 leaves the subject unchanged after those checks. A count of -1 replaces every match. A count below -1 is the count error, and that check runs before the start check. `$` substitutions follow `Regex.Replace`. Newlines in a header field are written as the two characters `\` and `n`.

Regenerate from this repository:

```
dotnet run --project tools/regex-oracle -- --replace fixtures/regex-replace/cases.json fixtures/regex-replace/digest.json fixtures/regex-replace/literals.json
```

[tools/regex-oracle](../../tools/regex-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-regex` checks the committed digest and the literal records against [ferroan-regex](../../crates/ferroan-regex/README.md).
