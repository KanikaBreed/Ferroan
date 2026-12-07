# ferroan-llsd

LLSD in XML, binary and notation, matching OpenMetaverse's encoder.

The crate was rewritten for the MIT relicense (Q405) from the BSD-3-Clause C# sources and the C# oracle fixtures. It contains no Aurora Viewer code. The decoders follow OpenMetaverse's parsers step by step, including how they fail, because that is what Tranquillity reads. The XML tree reader in `xml.rs` and the value accessors in `lib.rs` keep the earlier crate's behaviour, which was taken from its public API and from black-box runs, not from its source.

The C# behaviour comes from libopenmetaverse `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`:

- `OpenMetaverse.StructuredData/LLSD/XmlLLSD.cs`
- `OpenMetaverse.StructuredData/LLSD/BinaryLLSD.cs`
- `OpenMetaverse.StructuredData/LLSD/NotationLLSD.cs`
- `OSDReal.AsString` and `OSDDate.AsString` in `StructuredData.cs`
- `osUTF8.AppendASCII` and the XML constants in `OSUTF8Constants.cs`
- `UUID.TryParse` in `OpenMetaverse.Types/UUID.cs`

The .NET calls those files make (`XmlTextReader`, `Double.TryParse`, `Convert.FromBase64String`, `DateTime.TryParse`, `StreamReader`) are reproduced from their documented behaviour and from runs of the pinned C# code; no .NET source is copied. `dotnet.rs` holds the number, base64 and UUID rules.

`tests/oracle_fixtures.rs` decodes every `family = llsd` fixture under `fixtures/oracle` and, where the fixture says the value round-trips, encodes it back to those bytes. Non-finite reals and a string that contains NUL are compared from the known source value even when OpenMetaverse does not round-trip them. Ordinary CI runs those Rust tests. The [Linux live workflow](../../.github/workflows/live.yml) supplies the pinned references and .NET SDK and runs `cargo xtask oracle verify` to compare the fixtures with fresh C# output.

## Overview

LLSD in XML, binary and notation, matching OpenMetaverse. Maps keep insertion order. Dates are tick counts, because one `f64` cannot hold both the XML text and the binary `AddSeconds` result.

## Encodings

| Call | OpenMetaverse |
| --- | --- |
| `to_xml` / `to_xml_string` | `SerializeLLSDXmlToBytes(value, false)`: `<llsd>` and the value, no XML declaration |
| `to_xml_formal` | `SerializeLLSDXmlToBytes(value, true)`: `<?xml version="1.0" encoding="utf-8"?><llsd>` and `encoding="base64"` on binary |
| `to_serialized_xml` | Viewer envelope `<? LLSD/XML ?>\n<llsd>…</llsd>\n`. Inventory buckets use this. HTTP uses `to_xml` |
| `to_pretty_xml_string` | Indented viewer form, one element per line |
| `to_binary` | `SerializeLLSDBinary(value, false)`: the value only |
| `to_binary_framed` | `SerializeLLSDBinary(value, true)`: `<?llsd/binary?>\n` then the value |
| `to_notation` | Notation of the value, no header. A notation-header fixture prepends the 19 bytes `<? llsd/notation ?>` |

Binary tags are `!`, `1`/`0`, `i` plus a big-endian i32, `r` plus a big-endian f64, `d` plus a little-endian f64 of seconds, `u` plus 16 bytes, `s`/`l`/`b` plus a big-endian length, `[` count items `]`, and `{` count then `k` plus a length and the key bytes. Map order is insertion order.

## How the decoders follow OpenMetaverse

- Maps are an `IndexMap`, so a map re-encodes in the order it was read. A repeated key keeps its first position and takes the later value. `IndexMap` equality cares about order.
- Empty maps and arrays are written `<map></map>` and `<array></array>`. Undef is `<undef/>`. Informal binary is `<binary>` with no encoding attribute. XML map keys are written as raw text, not escaped.
- `from_xml` reads the way `DeserializeLLSDXml` drives `XmlTextReader`: one node at a time, so only what C# reads is checked. The root's name is not checked, and the value is the first element inside it. A document whose first element is empty (`<llsd/>`, `<llsd></llsd>`) is undef; C# throws `Expected an element` there. That one difference is kept from the earlier crate, whose callers read an empty body as undef. A DOCTYPE is skipped. Namespace prefixes must be declared and element names are matched without them.
- A character XML does not allow, or bytes that are not UTF-8, make `from_xml` return undef where C# reaches them, as `DeserializeLLSDXml` catches that exception. Other XML errors are `LlsdError::Xml`; a value C# refuses (`Expected </integer>`, an unknown element) is `LlsdError::Invalid`. One NUL as the last byte, and a UTF-8 sequence cut short by the end, read as the end of the data.
- XML values: a boolean is true only for `true` or `1`. An integer or real that does not parse is 0. `NaN` is the .NET quiet NaN, bits `fff8000000000000`. Reals follow `Double.TryParse` under en-US ICU: `∞` and `-∞` are infinities and the word `Infinity` is not a number. A UUID that `UUID.TryParse` refuses (braces, surrounding text) is the nil UUID. A date `DateTime.TryParse` refuses is 0.
- XML binary follows the C# oracle's malformed-input cases: unsupported encodings, invalid base64 and missing padding make the document undef. A self-closing `<binary/>` becomes empty binary before C# checks the encoding attribute.
- `from_xml_element` applies the same value and structure rules to a tree from `xml::parse`.
- Booleans on the notation wire are written `t` and `f`. The parser takes `1`, `0`, `t`, `true`, `T`, `TRUE`, `f`, `false`, `F` and `FALSE`; a word cut short is an error.
- Notation strings and keys escape only the quote and the backslash. A URI is `l"..."` with the text unescaped. Reading, a string stops at a NUL and returns the text so far: `'a\0b'` is the string `a`. A string without its closing quote is an error (C# loops forever there). `s(n)` counts UTF-16 units, as C# does. Binary is `b64"..."` only.
- A notation real takes the characters `Double.TryParse` would see: `rNaN` and `r∞` are errors, `r1e999` is infinity. An integer wraps like C#'s digit loop.
- Notation with a leading `<` skips 19 UTF-16 units and does not check that they are `<? llsd/notation ?>`. A byte-order mark picks the text encoding, as `StreamReader` does.
- Real text is `double.ToString("g")` under `new CultureInfo("en-us", false)`. The fixtures were produced on Linux with ICU: infinity is U+221E, not the word `Infinity`, negative zero is `-0`, and the exponent is `e+` or `e-` with at least two digits. XML writes reals and dates through `AppendASCII`, which keeps the low 8 bits of each character, so U+221E becomes the single byte `0x1E`, which C# then refuses as a character, so it reads back as undef. A Windows NLS build of .NET may print `Infinity` instead. `cargo xtask oracle verify` on Windows can therefore disagree on the infinity fixtures. The committed bytes and CI oracle verification use Linux; ordinary Windows and macOS CI tests read those same committed bytes without rerunning C#.
- A binary header may be `<?llsd/binary?>` or `<? llsd/binary ?>`, ASCII case-insensitive, after leading whitespace, or there may be no header. `FindString` reads one byte past a match and steps back. When the buffer ends on the header, the last byte stays unconsumed and the value does not parse. White space before any binary element is skipped, as C# does.
- Dates are stored as `i64` ticks of 100 ns since the Unix epoch. One `f64` cannot hold both the XML text and the binary result. Binary seconds become ticks the way `DateTime.AddSeconds` does: the whole seconds, then the fraction truncated toward zero, not rounded; a value outside the `DateTime` range is an error and NaN is 0. XML and notation keep the fraction written in the text, so `2020-01-02T03:04:05.12Z` stays 120 ms and re-encodes as `.12`. The same instant stored as binary seconds comes back as 119 ms and prints `.11`. `AsString` prints no fraction when the millisecond count is 0, otherwise hundredths cut off rather than rounded. A tick count that does not fit a UTC timestamp is written as `1970-01-01T00:00:00Z`.
- Date text follows the ISO forms `DateTime.TryParse` reads: `yyyy-M-d`, then `T` and two-digit `HH:mm[:ss]`, or a space and one- or two-digit fields, an optional fraction rounded to ticks, then `Z` or `±HH:mm`. Other forms .NET reads (`1/2/2020`, month names) are not taken.
- Binary dates go through `ToLocalTime` and back in OpenMetaverse. On the machine that generated the fixtures that was a tick identity, and the manifest strings are UTC with `Z`. That identity was not checked in another time zone.

Known differences from C#, all on malformed input: .NET's `Uri` constructor rejects some notation URIs (`l"https://:x"`) that this crate keeps as text; `XmlTextReader` decodes ahead of the node it parses, so for some invalid UTF-8 just after a structural error C# reports the encoding (undef) where this crate reports the structure (`LlsdError::Xml`); UTF-16 and UTF-32 XML documents are not decoded.

## Limits

A binary or notation parse may build at most 16 estimated bytes of tree per input byte, plus a 64 KiB floor, and never more than 128 MiB (`MAX_PARSED_BYTES`). `from_binary_local` keeps the per-byte rule and drops the fixed cap, for files the viewer wrote itself. An inventory-shaped document is about 9 estimated bytes of tree per input byte, under the allowance of 16. Depth stops at 128 for binary and notation and at 256 for XML (`from_xml` and `xml::parse` both). Past a limit the parse returns `LlsdError::TooLarge` or `LlsdError::Invalid`. It does not panic.

`format_real` returns before its scientific helper for NaN, infinities and zero. The debug spelling of every other finite value contains a digit, so a real in XML, notation or `to_osd_string` does not index an empty digit string.

`llsd-fuzz` reads stdin and parses it as XML, binary and notation. It is a compile check (`cargo build -p ferroan-llsd --bin llsd-fuzz`), not a coverage-guided fuzzer.

## Not claimed

The fixture comparison is against libopenmetaverse's encoder on the Linux ICU runtime. The live CAPS probes also exercise this crate's LLSD through C# and Rust region HTTP endpoints. Viewer-gate evidence is recorded separately in [TASKS.md](../../TASKS.md).
