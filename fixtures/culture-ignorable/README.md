# The completely ignorable code points

`ignorable.txt` is the set of code points the pin's culture-sensitive
`EndsWith("=")` skips in the `llXorBase64Strings` repair strip
(`LSLSystemAPI.cs:15873` at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`
in [REFERENCES.md](../../docs/REFERENCES.md); the port is the
`CULTURE_IGNORABLE` table and `strip_culture_padding` in
[crates/ferroan-scripting/src/functions/strings.rs](../../crates/ferroan-scripting/src/functions/strings.rs)).
A soft hyphen in a second key uncovers the padding below it, and the pin
strips past both, so the strip needs to know which code points the pin's
runtime compares equal to the empty string.

[tools/culture-oracle](../../tools/culture-oracle/Program.cs) is new Ferroan
code. It does not build Tranquillity: it scans every code point
`0000..10FFFF` of the installed .NET runtime under the harness's server
culture `en-US` (`Culture.cs` 84, which `tools/script-oracle` sets the same
way) with
`CompareInfo.Compare(x, "", CompareOptions.None)`, cross-checks each code
point against the pin's own call shape `("=" + x).EndsWith("=")` — `=`
U+003D the padding character and the one literal match — refuses a lone
surrogate that compares equal to the empty string, and writes the recording.
The oracle refuses to run unless `FrameworkDescription` contains `10.0.15`,
the runtime the pin's harness ran the recording on
([docs/found/Q342.md](../../docs/found/Q342.md)); every other line of the
recording is a comment, and each non-comment line is one inclusive range of
hex code points.

Regenerate from this repository:

```
dotnet run --project tools/culture-oracle -- fixtures/culture-ignorable/ignorable.txt
```

`cargo test -p ferroan-scripting` checks the committed recording against the
port, in both directions: `the_culture_ignorable_table_matches_the_pin_recording`
compares the `CULTURE_IGNORABLE` table with the recording's ranges exactly —
a wrong, missing or extra bound in any of the 88 fails it — and
`strip_culture_padding_walks_the_recorded_boundaries` walks every range's
first, last and both outer neighbours through the real strip and compares
each result with the recording's verdict. Editing the recording or the table
without the other fails both tests; regenerating the recording at the pin is
how a runtime or pin move rebinds them.