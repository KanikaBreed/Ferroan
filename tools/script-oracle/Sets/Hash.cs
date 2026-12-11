// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// hash.txt: P4.F1.9's hash cases (Q343): one llSay line per case, the case
// name and the value the pin writes for (string)(expr) — the lowercase hex of
// the digest, the base64 of llHMAC and the integer of llHash. A case whose
// algorithm the pin's switch does not know carries the pin's ShoutError line
// on DEBUG_CHANNEL immediately before its say, and its say is then the empty
// value the pin returned after the shout. hash.lsl is the script and
// hash-cases.txt the name, expression and shout flag of every case, from the
// same list. The Rust compare in crates/ferroan-scripting/tests/hashes.rs
// replays every installed case on the Ferroan engine, takes the two nonce
// cases through the SLua path the engine can run, and holds the one pending
// osSHA256 case until the ossl routing lands (D10).

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class HashSet : RecordingSet
    {
        public override string Name => "hash";

        public override string Record(string revision, bool yengine) =>
            RunHashValues(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("hash.lsl", HashScript()), ("hash-cases.txt", HashCasesText()) };
    }

    // ── The P4.F1.9 hash cases ────────────────────────────────────────────────

    // The F1.9 hash cases (Q343). Phlox at Pin10 implements the eight at
    // LSLSystemAPI.cs 12436-12439 (osSHA256), 15923-15928 (llMD5String),
    // 15931-15935 (llSHA1String), 15937-15941 (iwSHA256String), 15943-15984
    // (llComputeHash), 15985-15988 (llSHA256String with a nonce), 15990-16022
    // (llHMAC, the Phlox order msg, privateKey, algorithm) and 21408-21419
    // (llHash), with the one-argument llSHA256String at 21560-21564. The
    // non-ASCII literals are written as \u escapes, so the generated script
    // text cannot depend on the source file's code page; the emoji is the
    // surrogate pair .NET holds for U+1F600. The two long literal algorithms
    // and the 200-character key pin the caps and the RFC 2104 long-key path:
    // the 1024-byte chat cut lands on a character boundary for the
    // llComputeHash shout (its prefix is an even 52 bytes), and on a
    // continuation byte for the llHMAC one (an odd 45), where the pin drops
    // the split character whole. The struck-D case is the first-pass
    // review's example: U+2145 (DOUBLE-STRUCK ITALIC CAPITAL D) is a fixed
    // point of the pin's ToLowerInvariant — an exhaustive sweep of every
    // code point on .NET 10, the pin's runtime, found only U+212A mapping
    // to pure ASCII — so "M\u21455" cannot become "md5" there and the pin
    // shouts the unsupported-algorithm line; the case records that, and a
    // shim that mapped U+2145 to `d` would answer the digest instead. The
    // flag marks the cases whose expression makes the pin shout: an
    // algorithm the switch does not know.
    // The boundary-length cases pin the digest shell's padding edges, which
    // the short recorded inputs never reach: every other message here is far
    // below one block, so a wrong multi-block feed or a wrong padding
    // arithmetic would have matched the recording. 55 and 111 bytes are the
    // exact-fit lengths (pad0 and the length field fill the block with no
    // zeros between), 56 and 112 the spill lengths (the zeros run wraps into
    // a further block), 64 and 128 the full-block message (the message itself
    // transforms before the padding starts), md5_sha1_55 the two-step over an
    // exact-fit first step, hmac_msg64 the block-aligned message inside the
    // HMAC construction and md5_nonce_55 the same edge through the nonce
    // entry's src + ":" + nonce assembly. The set stays under the
    // region-start replay's one-drive say cap: the recording's 56 cases with
    // 8 shouts put 62 says in one drive, and script.start-says bounds the
    // drive at 64.
    private static readonly (string Name, string Expr, bool Shouts)[] HashCases =
    {
        ("md5_empty_zero", "llMD5String(\"\", 0)", false),
        ("md5_abc_zero", "llMD5String(\"abc\", 0)", false),
        ("md5_abc_negative", "llMD5String(\"abc\", -5)", false),
        ("md5_abc_large", "llMD5String(\"abc\", 1234567)", false),
        ("md5_nonascii", "llMD5String(\"h\u00e9llo w\u00e9rld\", 3)", false),
        ("md5_nonce_55", "llMD5String(\"" + Lit(53) + "\", 7)", false),
        ("sha256_empty", "llSHA256String(\"\")", false),
        ("sha256_abc", "llSHA256String(\"abc\")", false),
        ("sha256_nonce_empty", "llSHA256String(\"\", 0)", false),
        ("sha256_nonce_abc", "llSHA256String(\"abc\", 7)", false),
        ("sha1_empty", "llSHA1String(\"\")", false),
        ("sha1_abc", "llSHA1String(\"abc\")", false),
        ("os_sha256_abc", "osSHA256(\"abc\")", false),
        ("iw_sha256_abc", "iwSHA256String(\"abc\")", false),
        ("compute_md5", "llComputeHash(\"abc\", \"md5\")", false),
        ("compute_sha1", "llComputeHash(\"abc\", \"sha1\")", false),
        ("compute_sha256", "llComputeHash(\"abc\", \"sha256\")", false),
        ("compute_sha384", "llComputeHash(\"abc\", \"sha384\")", false),
        ("compute_sha512", "llComputeHash(\"abc\", \"sha512\")", false),
        ("compute_md5_sha1", "llComputeHash(\"abc\", \"md5_sha1\")", false),
        ("compute_upper_sha256", "llComputeHash(\"abc\", \"SHA256\")", false),
        ("compute_md5_55", "llComputeHash(\"" + Lit(55) + "\", \"md5\")", false),
        ("compute_md5_56", "llComputeHash(\"" + Lit(56) + "\", \"md5\")", false),
        ("compute_sha1_55", "llComputeHash(\"" + Lit(55) + "\", \"sha1\")", false),
        ("compute_sha1_56", "llComputeHash(\"" + Lit(56) + "\", \"sha1\")", false),
        ("compute_sha256_55", "llComputeHash(\"" + Lit(55) + "\", \"sha256\")", false),
        ("compute_sha256_56", "llComputeHash(\"" + Lit(56) + "\", \"sha256\")", false),
        ("compute_sha256_64", "llComputeHash(\"" + Lit(64) + "\", \"sha256\")", false),
        ("compute_sha384_111", "llComputeHash(\"" + Lit(111) + "\", \"sha384\")", false),
        ("compute_sha384_112", "llComputeHash(\"" + Lit(112) + "\", \"sha384\")", false),
        ("compute_sha512_111", "llComputeHash(\"" + Lit(111) + "\", \"sha512\")", false),
        ("compute_sha512_112", "llComputeHash(\"" + Lit(112) + "\", \"sha512\")", false),
        ("compute_sha512_128", "llComputeHash(\"" + Lit(128) + "\", \"sha512\")", false),
        ("compute_md5_sha1_55", "llComputeHash(\"" + Lit(55) + "\", \"md5_sha1\")", false),
        ("compute_empty_algo", "llComputeHash(\"abc\", \"\")", true),
        ("compute_sha224", "llComputeHash(\"abc\", \"sha224\")", true),
        ("compute_misspelled", "llComputeHash(\"abc\", \"shha1\")", true),
        ("compute_struck_d", "llComputeHash(\"abc\", \"M\u21455\")", true),
        ("hmac_md5", "llHMAC(\"abc\", \"key\", \"md5\")", false),
        ("hmac_sha1", "llHMAC(\"abc\", \"key\", \"sha1\")", false),
        ("hmac_sha256", "llHMAC(\"abc\", \"key\", \"sha256\")", false),
        ("hmac_sha384", "llHMAC(\"abc\", \"key\", \"sha384\")", false),
        ("hmac_sha512", "llHMAC(\"abc\", \"key\", \"sha512\")", false),
        ("hmac_empty_key", "llHMAC(\"abc\", \"\", \"sha256\")", false),
        ("hmac_empty_msg", "llHMAC(\"\", \"key\", \"sha256\")", false),
        ("hmac_long_key", "llHMAC(\"abc\", \"" + new string('k', 200) + "\", \"sha256\")", false),
        ("hmac_msg64_sha256", "llHMAC(\"" + Lit(64) + "\", \"key\", \"sha256\")", false),
        ("hmac_sha224", "llHMAC(\"abc\", \"key\", \"sha224\")", true),
        ("hmac_unknown", "llHMAC(\"abc\", \"key\", \"rot13\")", true),
        ("hmac_long_algo_cut", "llHMAC(\"abc\", \"key\", \"" + new string('\u00e9', 500) + "\")", true),
        ("hash_empty", "llHash(\"\")", false),
        ("hash_one_char", "llHash(\"a\")", false),
        ("hash_abc", "llHash(\"abc\")", false),
        ("hash_nonascii", "llHash(\"h\u00e9llo\")", false),
        ("hash_surrogate", "llHash(\"\uD83D\uDE00\")", false),
        ("compute_long_algo_cut", "llComputeHash(\"abc\", \"" + new string('a', 1200) + "\")", true),
    };

    /// <summary>The block-boundary literals: the repeating digit pattern
    /// truncated to an exact byte length, so a case's input length — and only
    /// its length — is what varies. All ASCII, so the byte length equals the
    /// character length on every side.</summary>
    private static string Lit(int n)
    {
        const string pattern = "0123456789";
        var sb = new StringBuilder(pattern);
        while (sb.Length < n) sb.Append(pattern);
        return sb.ToString(0, n);
    }

    /// <summary>The F1.9 script: one llSay line per case, in list order.</summary>
    private static string HashScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr, _) in HashCases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + (string)(").Append(expr).Append("));\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>hash-cases.txt: the case name, expression and shout flag of every
    /// case, tab separated. The flag is 1 when the case shouts before its say.</summary>
    private static string HashCasesText()
    {
        var sb = new StringBuilder();
        foreach (var (name, expr, shouts) in HashCases)
        {
            sb.Append(name).Append('\t').Append(expr).Append('\t').Append(shouts ? "1" : "0").Append('\n');
        }
        return sb.ToString();
    }

    private static string RunHashValues(string revision, bool yengine)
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

        string source = HashScript();
        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        int expected = HashCases.Length;
        foreach (var (_, _, shouts) in HashCases)
        {
            if (shouts)
            {
                expected++;
            }
        }
        if (!tap.PumpUntil(() => h.SaidOn.Count >= expected && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the hash script did not say every case: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the hash script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != expected)
            throw new InvalidOperationException($"the hash script said {h.SaidOn.Count} lines, not {expected}");

        // The chat comes in case order: a shouted case carries its
        // DEBUG_CHANNEL line immediately before its channel-0 say, and the
        // say of a shouted case is the empty value the pin returned after
        // the shout. Walk the two lists together, so a shout out of place or
        // a stray line anywhere fails here rather than in the compare.
        int at = 0;
        foreach (var (name, _, shouts) in HashCases)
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
