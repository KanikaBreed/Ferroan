// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// hash-lone-surrogate.txt: Q590's lone-surrogate hash cases. The Q343 review
// (docs/found/Q343.md, 10 December) reported that the hash family hashes the
// engine's bytes while the pin UTF-8-encodes its .NET string, so a string
// carrying a lone unpaired UTF-16 unit digests differently on the two sides;
// no Q343 recording could cover it, because an LSL literal is valid UTF-8 by
// the time the pin's compiler sees it. This set feeds the family strings the
// pin itself produces with a lone half: `llGetSubString` of the emoji literal
// slices the pair .NET holds for U+1F600 (LSLSystemAPI.cs 15588-15601 counts
// UTF-16 units, so (0, 0) answers the one char 0xD83D and (1, 1) the one char
// 0xDE00), and every case runs that half through one of the family's entries.
// The pin's bodies encode to UTF-8 before digesting (`Encoding.UTF8.GetBytes`
// at 15927, 15934, 15940, 15946, 15993-15994, 12439, 21562), which leaves a
// lone half as U+FFFD's three bytes EF BF BD; `llHash` walks the one char
// unit (21408-21419); and the unsupported-algorithm shout carries the pin's
// own encoding of the name (ShoutError 658-662 through CapUtf8Bytes
// 1573-1582). The two shout cases put a lone half in the algorithm name, so
// the recorded DEBUG_CHANNEL line pins the shout text's encoding too. The
// pair controls (`compute_pair_ctrl`, `hash_pair_ctrl`) slice both halves and
// must answer the whole emoji's value on both sides: they agree before and
// after any fix, which is what separates the lone-half divergence from a
// recording-pipeline error. One llSay line per case, the case name and the
// value the pin writes for (string)(expr); a shouting case carries the pin's
// ShoutError line on DEBUG_CHANNEL immediately before its say, as in the hash
// set. hash-lone-surrogate.lsl is the script and hash-lone-surrogate-cases.txt
// the name, expression and shout flag of every case, from the same list. The
// Rust replay in crates/ferroan-scripting/tests/hash_lone_surrogate.rs runs
// every case on the Ferroan engine and compares the bytes.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class HashLoneSurrogateSet : RecordingSet
    {
        public override string Name => "hash-lone-surrogate";

        public override string Record(string revision, bool yengine) =>
            RunHashLoneSurrogateValues(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("hash-lone-surrogate.lsl", HashLoneSurrogateScript()),
                ("hash-lone-surrogate-cases.txt", HashLoneSurrogateCasesText()),
            };
    }

    // ── The Q590 lone-surrogate hash cases ────────────────────────────────────

    // The emoji literal every producer slices: U+1F600, the surrogate pair a
    // .NET string holds (and the four UTF-8 bytes the engine holds). Written
    // as \u escapes like the hash set's literals, so the generated script text
    // cannot depend on the source file's code page. The three producers are
    // the pin's own `llGetSubString` range rule (15588-15601) over UTF-16
    // units: (0, 0) the lone high half 0xD83D, (1, 1) the lone low half
    // 0xDE00, (0, 1) both halves — the control that keeps the pair intact.
    private const string High = "llGetSubString(\"\uD83D\uDE00\", 0, 0)";
    private const string Low = "llGetSubString(\"\uD83D\uDE00\", 1, 1)";
    private const string Pair = "llGetSubString(\"\uD83D\uDE00\", 0, 1)";

    // The flag marks the cases whose expression makes the pin shout: a lone
    // half cannot be one of the six algorithm names, so the name falls to the
    // default arm and ShoutError carries it as written (the pin's
    // concatenation, then its chat encoding). The mixed cases put the lone
    // half beside ASCII on both sides of it, so the conversion is pinned
    // mid-string and not only at the ends. The two `llMD5String` cases take
    // the `src + ":" + nonce` assembly (15925) over a lone half; the
    // two-argument `llSHA256String` nonce form is the hash set's, which only
    // the pin's compiler declares, and is not repeated here.
    private static readonly (string Name, string Expr, bool Shouts)[] HashLoneSurrogateCases =
    {
        ("compute_pair_ctrl", "llComputeHash(" + Pair + ", \"md5\")", false),
        ("hash_pair_ctrl", "llHash(" + Pair + ")", false),
        ("md5_lone_high", "llMD5String(" + High + ", 7)", false),
        ("sha1_lone_high", "llSHA1String(" + High + ")", false),
        ("sha256_lone_high", "llSHA256String(" + High + ")", false),
        ("iw_sha256_lone_high", "iwSHA256String(" + High + ")", false),
        ("compute_md5_lone_high", "llComputeHash(" + High + ", \"md5\")", false),
        ("compute_md5_sha1_lone_high", "llComputeHash(" + High + ", \"md5_sha1\")", false),
        ("hmac_lone_msg", "llHMAC(" + High + ", \"key\", \"sha256\")", false),
        ("hmac_lone_key", "llHMAC(\"abc\", " + High + ", \"sha256\")", false),
        ("hash_lone_high", "llHash(" + High + ")", false),
        ("compute_md5_lone_low", "llComputeHash(" + Low + ", \"md5\")", false),
        ("hash_lone_low", "llHash(" + Low + ")", false),
        ("md5_lone_mixed", "llMD5String(\"a\" + " + High + " + \"b\", 0)", false),
        ("sha256_lone_mixed", "llSHA256String(" + High + " + \"z\")", false),
        ("compute_lone_algo", "llComputeHash(\"abc\", " + High + ")", true),
        ("hmac_lone_algo", "llHMAC(\"abc\", \"key\", " + High + ")", true),
    };

    /// <summary>The Q590 script: one llSay line per case, in list order.</summary>
    private static string HashLoneSurrogateScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr, _) in HashLoneSurrogateCases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + (string)(").Append(expr).Append("));\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>hash-lone-surrogate-cases.txt: the case name, expression and
    /// shout flag of every case, tab separated, from the one case list.</summary>
    private static string HashLoneSurrogateCasesText()
    {
        var sb = new StringBuilder();
        foreach (var (name, expr, shouts) in HashLoneSurrogateCases)
        {
            sb.Append(name).Append('\t').Append(expr).Append('\t').Append(shouts ? "1" : "0").Append('\n');
        }
        return sb.ToString();
    }

    // The run is the hash set's shape: rez the script in a prim with the
    // pin's ChatModule, pump until every case said and the script waits, then
    // a fixed window so a late line is recorded too. The chat comes in case
    // order: a shouted case carries its DEBUG_CHANNEL line immediately before
    // its channel-0 say, and the say of a shouted case is the empty value the
    // pin returned after the shout. Walk the two lists together, so a shout
    // out of place or a stray line anywhere fails here rather than in the
    // replay.
    private static string RunHashLoneSurrogateValues(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        string source = HashLoneSurrogateScript();
        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        int expected = HashLoneSurrogateCases.Length;
        foreach (var (_, _, shouts) in HashLoneSurrogateCases)
        {
            if (shouts)
            {
                expected++;
            }
        }
        if (!tap.PumpUntil(() => h.SaidOn.Count >= expected && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the lone-surrogate hash script did not say every case: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the lone-surrogate hash script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != expected)
            throw new InvalidOperationException($"the lone-surrogate hash script said {h.SaidOn.Count} lines, not {expected}");

        int at = 0;
        foreach (var (name, _, shouts) in HashLoneSurrogateCases)
        {
            if (shouts)
            {
                if (at >= h.SaidOn.Count)
                    throw new InvalidOperationException($"the {name} shout is missing");
                var (shoutChannel, shoutMessage) = h.SaidOn[at];
                if (shoutChannel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL)
                    throw new InvalidOperationException($"the {name} shout is on channel {shoutChannel}");
                if (!shoutMessage.StartsWith("Script error: "))
                    throw new InvalidOperationException($"the {name} shout is {shoutMessage}");
                at++;
            }
            if (at >= h.SaidOn.Count)
                throw new InvalidOperationException($"the {name} say is missing");
            var (sayChannel, sayMessage) = h.SaidOn[at];
            if (sayChannel != 0 || !sayMessage.StartsWith(name + " "))
                throw new InvalidOperationException($"the {name} say is {sayChannel} {sayMessage}");
            at++;
        }
        if (at != h.SaidOn.Count)
            throw new InvalidOperationException($"{h.SaidOn.Count - at} chat lines came outside the case order");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        foreach (var (channel, message) in h.SaidOn)
        {
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }
}
