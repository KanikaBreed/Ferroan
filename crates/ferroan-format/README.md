# ferroan-format

`parse` splits a composite format into literal text and holes the way `StringBuilder.AppendFormat` does on the .NET 10.0.14 runtime ([D131](../../docs/DECISIONS.md)). `accept` applies that walk's argument-count check in the same order. A format the runtime rejects produces the same `FormatException` text, including the UTF-16 offset. A null format is `None`, and the message is the `ArgumentNullException` text for parameter `format`.

`{{` is a literal `{` and `}}` is a literal `}`. A hole stores its index, its signed alignment and its format specifier as text. Positive alignment pads on the left and negative alignment pads on the right. The pad length is a count of UTF-16 code units. `{0:}` keeps an empty specifier, which is distinct from a hole with no colon.

`render` applies a standard numeric specifier to a 32-bit integer or a 64-bit float under en-US on .NET 10.0.14. The letters are `C`, `D`, `E`, `F`, `G`, `N`, `P`, `R`, `X` and `B`, in either case. An empty specifier is general format. A float's default text is the shortest round-trip, and non-finite values are `NaN`, `∞` and `-∞`. A string ignores its specifier, because `String` is not `IFormattable`. A custom pattern such as `0.00` is a later row: a finite number falls back to that default text, and a non-finite value still prints its symbol. Dates are a later row. The script call `osFormatString` is a later row.

Two Ferroan bounds are not .NET messages. `format.chars` refuses a format longer than 65,536 UTF-16 code units before the walk starts. `format.precision` refuses a standard numeric precision above 999 digits before a finite number is formatted. Both report through [docs/LIMITS.md](../../docs/LIMITS.md). A precision of 999 still formats. A run of digits that overflows the nine-digit counter is still `Format specifier was invalid.`

The files `src/lib.rs` and `src/parse.rs` are ported from `StringBuilder.AppendFormat` and `CompositeFormat.TryParseLiterals` at dotnet/runtime tag `v10.0.14`. `src/number.rs` is ported from `Number.Formatting.cs` and `Number.Formatting.Common.cs` at that tag. They keep the MIT notice. The C# source is not copied. [NOTICE.md](../../NOTICE.md) records the origin.

[fixtures/format-items](../../fixtures/format-items/README.md) holds the item corpus. [fixtures/format-numbers](../../fixtures/format-numbers/README.md) holds the numeric corpus. `tools/format-oracle` runs `string.Format` on .NET 10.0.14 and writes both. `cargo test -p ferroan-format` rebuilds the canonical text and checks each digest and its literal messages.
