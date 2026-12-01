# .NET standard numeric format outcomes

`cases.json` is the corpus. Each case is a format and arguments of kind `text`, `i32` or `f64`. A float is the IEEE-754 bits in hex, so `-0`, `NaN` and the infinities stay exact. `digest.json` is the SHA-256 of the canonical text for that corpus. `literals.json` keeps each short success and one copy of each distinct error. .NET 10.0.14 wrote both result files under `new CultureInfo("en-US", false)`. The pin in the digest is Tranquillity Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`, whose build targets `net10.0`. The oracle refuses to run unless `FrameworkDescription` contains `10.0.14`.

A success is `OK`, then `R` and the UTF-16 length of `string.Format`'s result, then that result. An error is `ERR`, the exception type name, and the message. This corpus does not record item segments. Those stay in [format-items](../format-items/README.md).

The letters exercised here are the standard numeric specifiers. Bits `42db4a193ef19228` sit halfway between two shortest spellings; the default, `G`/`g` and `R`/`r` rows keep the even digit, and `R`/`r` ignore a precision. Bits `0060000000000000` are 2⁻¹⁰¹⁷. The neighbouring floats are not equally spaced, and the default, `G` and `R` rows are `7.120236347223045E-307`. A custom pattern such as `0.00` on a finite number is a later row and is not in this digest. A non-finite float prints `NaN`, `∞` or `-∞` before the specifier is classified, including for a custom pattern. A precision above 999 digits is the Ferroan limit `format.precision` and is not in this digest. A precision of 999 still formats.

Regenerate from this repository:

```
dotnet run --project tools/format-oracle -- --numbers fixtures/format-numbers/cases.json fixtures/format-numbers/digest.json fixtures/format-numbers/literals.json
```

[tools/format-oracle](../../tools/format-oracle/Program.cs) is new Ferroan code. It does not build Tranquillity. `cargo test -p ferroan-format` checks the committed digest and the literal messages against [ferroan-format](../../crates/ferroan-format/README.md).
