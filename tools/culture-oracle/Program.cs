// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The completely ignorable code points of the server culture en-US, recorded
// for the pin's culture-sensitive base64 repair strip (Q342). The pin's
// llXorBase64Strings repair loop (Source/Phlox.ScriptEngine/LSLSystemAPI.cs
// at Pin10 7dbaf74dd6d4c520d31875b7e37a31fade29323a, line 15873) strips
// while str2.EndsWith("=") — the culture-sensitive string overload — and
// that overload skips the completely ignorable code points, so a soft
// hyphen in a key uncovers the padding below it. The port is the
// CULTURE_IGNORABLE table and strip_culture_padding in
// crates/ferroan-scripting/src/functions/strings.rs; this probe records the set
// that table must equal: every code point of the installed .NET runtime,
// compared with the empty string under the harness's server culture en-US
// (Culture.cs 84, which tools/script-oracle sets the same way through its
// ServerCulture), and each comparison cross-checked against the pin's own
// call shape. New Ferroan
// code; it does not build Tranquillity.
//
// usage: dotnet run --project tools/culture-oracle -- fixtures/culture-ignorable/ignorable.txt

using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;

if (args.Length != 1)
{
    Console.Error.WriteLine("usage: CultureOracle <output.txt>");
    return 2;
}

// The recording is tied to the runtime the pin's harness ran on
// (docs/found/Q342.md); any other refuses to overwrite it, the way
// tools/regex-oracle pins its runtime.
string description = RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.15", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}

// The harness's culture setup: the server culture en-US, which
// tools/script-oracle's Program.cs sets on both properties the same way
// (ServerCulture, mirroring Culture.cs 84 and 99-107).
CultureInfo server = new("en-US", false);
CultureInfo.DefaultThreadCurrentCulture = server;
CultureInfo.CurrentCulture = server;
CompareInfo compare = CultureInfo.CurrentCulture.CompareInfo;

// D800..DFFF are not code points, but a .NET string can hold a lone
// surrogate and the engine's bytes can reach the strip as one; the port's
// pairing walk steps over pairs and stays total for a lone unit. Every
// lone surrogate character must have weight: none may enter the set.
for (int cp = 0xD800; cp <= 0xDFFF; cp++)
{
    string lone = new string((char)cp, 1);
    if (compare.Compare(lone, "", CompareOptions.None) == 0)
    {
        Console.Error.WriteLine($"U+{cp:X4}: a lone surrogate compares equal to the empty string");
        return 1;
    }
}

// The scan: every code point, compared with the empty string, and the
// discriminative cross-check of the pin's call shape behind each one.
var ranges = new List<(int Start, int End)>();
int ignorableCount = 0;
for (int cp = 0; cp <= 0x10FFFF; cp++)
{
    if (cp >= 0xD800 && cp <= 0xDFFF)
    {
        // Not a code point; the lone surrogate characters carry weight.
        continue;
    }
    string s = cp < 0x10000 ? new string((char)cp, 1) : char.ConvertFromUtf32(cp);
    bool ignorable = compare.Compare(s, "", CompareOptions.None) == 0;

    // The pin's call shape: the strip skips x exactly when the
    // EndsWith("=") suffix comparison reaches the pad past x. '=' (U+003D)
    // is the padding character and matches literally; it is the one
    // exception, and it has weight, so it is not in the set.
    bool endsAfter = ("=" + s).EndsWith("=");
    bool expected = ignorable || cp == 0x003D;
    if (endsAfter != expected)
    {
        Console.Error.WriteLine($"U+{cp:X4}: EndsWith says {endsAfter}, compare says {ignorable}");
        return 1;
    }

    if (ignorable)
    {
        ignorableCount++;
        if (ranges.Count > 0 && ranges[^1].End == cp - 1)
        {
            ranges[^1] = (ranges[^1].Start, cp);
        }
        else
        {
            ranges.Add((cp, cp));
        }
    }
}

var text = new StringBuilder();
text.Append(
    "# The completely ignorable code points of the server culture en-US, as\n" +
    "# the pin's runtime compares them. Written by tools/culture-oracle (Q342);\n" +
    "# regenerate with the command in README.md beside this file. The pin's\n" +
    "# repair loop (LSLSystemAPI.cs:15873) strips while str2.EndsWith(\"=\"),\n" +
    "# the culture-sensitive string overload, and that overload skips these\n" +
    "# code points (docs/found/Q342.md). Every line that is not a comment is\n" +
    "# one inclusive range of hex code points, ascending.\n" +
    "#\n");
text.Append("# runtime: ").Append(description).Append('\n');
text.Append("# pin: 7dbaf74dd6d4c520d31875b7e37a31fade29323a\n");
text.Append("# culture: ").Append(CultureInfo.CurrentCulture.DisplayName).Append('\n');
text.Append(
    "# method: CompareInfo.Compare(new string(code point), \"\", CompareOptions.None) == 0, scanned over every code point 0000..10FFFF\n");
text.Append(
    "# cross-check: (\"=\" + code point).EndsWith(\"=\") — the pin's call shape — agrees for every code point; U+003D is the padding character and matches literally, the one exception\n");
text.Append(
    "# surrogates: D800..DFFF are not code points; the lone surrogate characters have weight and are in no range\n");
text.Append("# count: ").Append(ignorableCount).Append('\n');
text.Append("# ranges (inclusive, ascending, hex):\n");
foreach ((int Start, int End) in ranges)
{
    text.Append(Start.ToString("X4")).Append('-').Append(End.ToString("X4")).Append('\n');
}

string directory = Path.GetDirectoryName(Path.GetFullPath(args[0]));
if (!string.IsNullOrEmpty(directory))
{
    Directory.CreateDirectory(directory);
}
File.WriteAllText(args[0], text.ToString(), new UTF8Encoding(false));
Console.WriteLine(
    $"wrote {args[0]}: {ranges.Count} ranges, {ignorableCount} code points, {description}");
return 0;