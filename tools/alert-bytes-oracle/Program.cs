// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The byte rule behind SendAgentAlertMessage's text field, recorded from the
// assembly it actually comes from. The pin's LLClientView.cs 3232-3243 hands
// the decided text to Util.StringToBytes256, whose active overload is one
// line — Utils.StringToBytes(str, 255) (Util.cs 2865-2868 at Pin9, 2880-2882
// at Pin10) — into OpenMetaverse.Utils, in the UtopiaSkye.OpenMetaverse 1.2.9
// package (assembly version 1.2.0.0) the pin's Directory.Build.props 34-35
// references. The wrapper's doc comments say "truncated to 256 bytes" (Pin9
// 2857, Pin10 2872), "If null or empty, then an bytes[0] is returned" (Pin9
// 2860, Pin10 2875) and that a lone "\0" returns "a conversion of the null
// character to a byte" (Pin9 2861, Pin10 2876); the assembly does none of
// those three, which is why the recording exists. This oracle runs the
// assembly over the boundary inputs and writes each case's exact bytes to the
// fixture the ferroan-client tests read. It does not run Ferroan and builds
// no Tranquillity source; the package version below is the whole stack.
using System.Text;
using OpenMetaverse;

string version = typeof(Utils).Assembly.GetName().Version?.ToString() ?? "?";
if (version != "1.2.0.0")
{
    Console.Error.WriteLine(
        $"openmetaverse {version}; the recording pins 1.2.0.0 (UtopiaSkye.OpenMetaverse 1.2.9)");
    return 1;
}

if (args.Length < 1)
{
    Console.Error.WriteLine("usage: AlertBytesOracle <output-directory>");
    return 1;
}

// Every input is exactly what reaches Utils.StringToBytes: the boundary
// sweep the probe ran, the slash-prepended forms the non-modal alerts send,
// and the row's own alert text. The names are the ones the fixture README
// and the ferroan-client tests cite.
(string Name, string Input)[] cases =
{
    ("empty", ""),
    ("nul-only", "\0"),
    ("a", "a"),
    ("a254", new string('a', 254)),
    ("a255", new string('a', 255)),
    ("a256", new string('a', 256)),
    ("a300", new string('a', 300)),
    ("mb-exact-255", new string('a', 127) + new string('é', 64)),
    ("mb-straddle", new string('a', 127) + new string('é', 65)),
    ("emoji-straddle", new string('a', 253) + "\U0001F600"),
    ("e-plus-254a", "é" + new string('a', 254)),
    ("embedded-nul-short", "a\0b"),
    ("embedded-nul-long", "a\0b" + new string('x', 300)),
    ("slash-nul", "/\0"),
    ("slash", "/"),
    ("slash-embedded-nul-short", "/a\0b"),
    ("slash-mb-long", "/" + new string('é', 300)),
    ("slash-a-long", "/" + new string('a', 300)),
    ("row-alert", "/Object was too complex to be made physical: (4 of 3 convex hulls)"),
};

Directory.CreateDirectory(args[0]);
string path = Path.Combine(args[0], "str2bytes.txt");
using (var writer = new StreamWriter(
           File.Open(path, FileMode.Create, FileAccess.Write, FileShare.Read),
           new UTF8Encoding(encoderShouldEmitUTF8Identifier: false)))
{
    // Explicit LF rather than WriteLine: Environment.NewLine is CRLF on Windows,
    // which a fixture regenerated there would carry into every line the client's
    // helper compares against the Unix-only env-line prefix. The jolt recorders
    // normalize their output the same way.
    writer.Write($"env openmetaverse={version}\n");
    foreach ((string name, string input) in cases)
    {
        byte[] bytes = Utils.StringToBytes(input, 255);
        string outHex = bytes.Length == 0 ? "-" : Convert.ToHexString(bytes);
        writer.Write($"case {name} in={Convert.ToHexString(Encoding.UTF8.GetBytes(input))} out={outHex}\n");
    }
}
Console.WriteLine($"wrote {path}: {cases.Length} cases, openmetaverse {version}");

return 0;