# Nini oracle

Runs the pinned library stack — Nini `0.9.2.16`'s `XmlConfigSource`, OpenMetaverse `1.2.9`'s `Utils`, on .NET `10.0.14` — over the constructed Nini library documents and the .NET name and encoding tables, and records every verdict. It writes `fixtures/nini/round.txt`. It does not run Ferroan. Ordinary `cargo xtask check` does not run it.

```sh
dotnet run --project tools/nini-oracle -c Release -- fixtures/nini
```

The runtime check refuses any runtime other than .NET 10.0.14, and the package versions in `NiniOracle.csproj` pin the stack: the name table (`XmlCharType.IsStartNCNameCharXml4e` / `IsNameCharXml4e`) and the encoding registry (`EncodingTable.s_nameToCodePage`) are the runtime's and the package's, and a later build could move either. The fixture's first line records the stack it was written on.

What consumes the fixture:

- `crates/ferroan-services/src/library.rs` — the name-table unit test compares `NAME_START_RANGES` and `NAME_CHAR_RANGES` against the round's `nametable start:` / `nametable char:` lines and requires `verify mismatches: 0`, so the two tables are the reader's table, not a transcription. The `candiff` lines record the two look-alike functions the tables are not: `XmlConvert.IsNCNameChar` is the NCName production and refuses the colon the reader's continuation table carries inside `0030-003A`.
- `crates/ferroan-region/tests/library_review.rs` — the alias-table test walks the round's `alias|<name>|<layout>|<verdict>` lines and requires Ferroan's reader to give the pin's verdict for every name, over both an eight-bit and a wide document; the registry-key section of the round must be covered by the alias lines.

The rounds the second-pass review added:

- Round 19 sweeps `XmlCharType.IsStartNCNameCharXml4e` / `IsNameCharXml4e` over all 65536 code units, prints the two tables, compares the look-alike functions to them, and re-runs every round-8 boundary point through the reader itself so the fixture carries the reader/function agreement in one run.
- Round 20 prints the alias table in one machine-readable line per name and layout.
- Round 21 records that the pin loads a tag with 300 distinct attributes: Ferroan's `library.element-attrs` bound is a Ferroan divergence, documented in `docs/LIMITS.md`.
- Round 22 (`numref-codes`) records the code points the reader contributes for numeric references, after the round-1 rounds printed them lossily: the console and every byte encoding replaced a lone surrogate with U+FFFD, and the round-1 transcription read that as the reader's own value. The reader contributes the surrogate itself (`\uD800`, `\uDC00\uDC00`); the Rust side cannot carry a lone surrogate in a `String` and substitutes U+FFFD, which `docs/found/Q400.md` records as the divergence. The value lines of every round escape a surrogate — and the NUL the pin contributes for `&#0;` and the F002 bytes — as `\uXXXX` text, so the fixture stays plain text to git and grep and records what the reader returned.

Every other expectation the tests carry cites its probe id (`fix1-*`, `dtd-*`, `enc8-*`, `encw-*`, `odd-*`, `wide-*`, `decode*`, `colon-*`, `attrs-*`, …), and the fixture records that probe's verdict under the same id, so a reviewer can re-run the oracle and check any of them without trusting the Rust side.

## Regenerating the fixture

1. Move nothing: the packages and the runtime are pinned above and in `NiniOracle.csproj`.
2. Run the command above; it overwrites `fixtures/nini/round.txt`.
3. Run `cargo xtask check` (or the two test targets). A changed verdict fails a test where Ferroan and the pin now disagree; investigate before touching any expectation.

The output is deterministic on Linux: no timestamps, no paths, no random ids. Regenerating on another operating system can differ in line endings only.