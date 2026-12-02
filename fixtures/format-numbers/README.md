# .NET standard numeric format outcomes

`cases.json` is the corpus. Each case is a format and arguments of kind `text`, `i32`, `f64` or `f32`. A float is the IEEE-754 bits in hex, so `-0`, `NaN` and the infinities stay exact. An `f32` value is `System.Single`, the width of an LSL float. `digest.json` is the SHA-256 of the canonical text for that corpus. `powers-digest.json` is the SHA-256 of `{0:R}` for the 2,046 positive normal powers of two. `literals.json` keeps each short success and one copy of each distinct error. .NET 10.0.14 wrote the result files under `new CultureInfo("en-US", false)`. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`, whose build targets `net10.0`. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A success is `OK`, then `R` and the UTF-16 length of `string.Format`'s result, then that result. An error is `ERR`, the exception type name, and the message. This corpus does not record item segments. Those stay in [format-items](../format-items/README.md).

The letters exercised here are the standard numeric specifiers. Bits `42db4a193ef19228` sit halfway between two shortest spellings; the default, `G`/`g` and `R`/`r` rows keep the even digit, and `R`/`r` ignore a precision. Bits `0060000000000000` are 2⁻¹⁰¹⁷. The neighbouring floats are not equally spaced, and the default, `G` and `R` rows are `7.120236347223045E-307`. Bits `0410000000000000` and `3E60000000000000` are the two binary64 magnitudes whose default, `G`, `G0` and `R` spellings are Dragon4's equal-margin text, one digit shorter than the binary64 round trip. A specifier such as `F` followed by NUL has precision 0. A 32-bit float's default text uses at most nine digits: bits `3DCCCCCD` are `0.1`, and bits `449A522B` are `1234.5677`. A custom pattern such as `0.00` is recorded in [format-custom](../format-custom/README.md) and is not in this digest. A non-finite float prints `NaN`, `∞` or `-∞` before the specifier is classified, including for a custom pattern. A precision above 999 digits is the Ferroan limit `format.precision` and is not in this digest. A precision of 999 still formats.

Regenerate from this repository:

```
dotnet run --project tools/format-oracle -- --numbers fixtures/format-numbers/cases.json fixtures/format-numbers/digest.json fixtures/format-numbers/literals.json
dotnet run --project tools/format-oracle -- --powers fixtures/format-numbers/powers-digest.json
```

[tools/format-oracle](../../tools/format-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-format` checks the committed digest and the literal messages against [ferroan-format](../../crates/ferroan-format/README.md).
