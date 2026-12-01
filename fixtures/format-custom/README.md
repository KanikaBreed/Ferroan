# .NET custom numeric format outcomes

`cases.json` is the corpus. Each case is a format and arguments of kind `text`, `i32`, `f64` or `f32`. A float is the IEEE-754 bits in hex, so `-0`, `NaN` and the infinities stay exact. An `f32` value is `System.Single`. A custom pattern for that width uses 7 significant digits, so `{0:0.000000000}` of bits `3DCCCCCD` is `0.100000000`. A character outside the BMP, bare, quoted or escaped, is copied as UTF-16 units: `{0:0😀}` of 1 is `1😀`. `digest.json` is the SHA-256 of the canonical text for that corpus. `literals.json` keeps each short success and one copy of each distinct error. .NET 10.0.14 wrote both result files under `new CultureInfo("en-US", false)`. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`, whose build targets `net10.0`. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A success is `OK`, then `R` and the UTF-16 length of `string.Format`'s result, then that result. An error is `ERR`, the exception type name, and the message. Standard numeric specifiers stay in [format-numbers](../format-numbers/README.md). This corpus is the custom patterns `osFormatString` can pass: digit placeholders, grouping, sections, percent, permille, an exponent marker, quoted and escaped literals, and alignment around a custom pattern. `E0` is included because a letter plus digits is still a standard specifier. A non-finite float prints `NaN`, `∞` or `-∞` before the pattern is read. Dates are not in this digest. A custom pattern that would pass 65,536 UTF-16 code units is the Ferroan limit `format.output-chars` and is not in this digest.

Regenerate from this repository:

```
dotnet run --project tools/format-oracle -- --numbers fixtures/format-custom/cases.json fixtures/format-custom/digest.json fixtures/format-custom/literals.json
```

[tools/format-oracle](../../tools/format-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-format` checks the committed digest and the literal messages against [ferroan-format](../../crates/ferroan-format/README.md).
