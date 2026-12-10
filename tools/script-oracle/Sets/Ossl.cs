// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// ossl.txt: Q418's OSSL and `iw` routing recording (P4.16a), three sections.
// "disabled": with [OSSL] AllowOSFunctions = false, a script says "before",
// calls osGetSimulatorVersion and would say "after"; the pin's gate throws
// and TerminateWithError stops it. "unimplemented": a script calls iwRezPrim,
// the one declared function the pin does not implement, and says what it
// answered; the pin shouts "Command not implemented" and goes on. "compile":
// whether the pin's compiler accepts each small source in ossl-cases.txt
// (declared names, overload forms, undeclared names), run inside default's
// state_entry. ossl-disabled.lsl and ossl-unimplemented.lsl are the two
// scripts and ossl-cases.txt the case name and body of every compile line,
// from the same list. ossl.sha256 is the SHA-256 of ossl.txt alone, which the
// tool writes for every set (Q432). The Rust compare in
// crates/ferroan-scripting/tests/ossl_routing.rs replays the three sections
// on the patched engine: the says, the stop and every compile verdict.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class OsslSet : RecordingSet
    {
        public override string Name => "ossl";

        public override string Record(string revision, bool yengine) => RunOssl(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("ossl-disabled.lsl", OsslDisabledScript),
                ("ossl-unimplemented.lsl", OsslUnimplementedScript),
                ("ossl-cases.txt", OsslCompileText()),
            };
    }

    // The asset the OSSL disabled run rez's with (Q418), for the same reason
    // as KillAsset: the stop's shout carries it.
    private static readonly UUID OsslAsset = new("00000000-0000-0000-0000-000000006666");

    // ── OSSL routing (Q418) ───────────────────────────────────────────────────

    // A gated OSSL call with the gate's master switch off. osGetSimulatorVersion
    // is High (LSLSystemAPI.cs 11806-11810); with AllowOSFunctions = false the
    // pin's OsslGate.Check throws before the level is read (OsslGate.cs
    // 121-128), so the stop's text is the master switch's.
    private const string OsslDisabledScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        string v = osGetSimulatorVersion();\n"
        + "        llSay(0, \"after \" + v);\n"
        + "    }\n}\n";

    // The one declared function the pin does not implement: iwRezPrim answers
    // NotImplemented (LSLSystemAPI.cs 6551-6555) and returns NULL_KEY.
    private const string OsslUnimplementedScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"before\");\n"
        + "        key k = iwRezPrim([], [], [], ZERO_VECTOR, ZERO_VECTOR, ZERO_ROTATION, 0);\n"
        + "        llSay(0, \"after \" + (string)k);\n"
        + "    }\n}\n";

    // Sources the pin's compiler accepts or refuses. Each body runs inside
    // default's state_entry. The overload cases follow Defaults.SelectOverload
    // (Defaults.cs 7065-7126); the undeclared ones are a made-up name and a
    // YEngine-only function the Phlox table does not have.
    private static readonly (string Name, string Body)[] OsslCompileCases =
    {
        ("ll_say", "llSay(0, \"x\");"),
        ("slerp_rotation", "rotation r = osSlerp(ZERO_ROTATION, ZERO_ROTATION, 0.5);"),
        ("slerp_vector", "vector v = osSlerp(ZERO_VECTOR, <1.0, 0.0, 0.0>, 0.5);"),
        ("slerp_vector_integer_amount", "vector v = osSlerp(ZERO_VECTOR, ZERO_VECTOR, 1);"),
        ("slerp_vector_as_rotation", "rotation r = osSlerp(ZERO_VECTOR, <1.0, 0.0, 0.0>, 0.5);"),
        ("slerp_rotation_as_vector", "vector v = osSlerp(ZERO_ROTATION, ZERO_ROTATION, 0.5);"),
        ("slerp_mixed", "osSlerp(ZERO_VECTOR, ZERO_ROTATION, 0.5);"),
        ("slerp_two_arguments", "osSlerp(ZERO_VECTOR, ZERO_VECTOR);"),
        ("approx_floats", "integer i = osApproxEquals(1.0, 2.0);"),
        ("approx_integers", "integer i = osApproxEquals(1, 2);"),
        ("approx_vectors_margin", "integer i = osApproxEquals(ZERO_VECTOR, ZERO_VECTOR, 0.1);"),
        ("approx_rotations", "integer i = osApproxEquals(ZERO_ROTATION, ZERO_ROTATION);"),
        ("pen_color_string", "string s = osSetPenColor(\"\", \"red\");"),
        ("pen_color_vector", "string s = osSetPenColor(\"\", <1.0, 1.0, 1.0>);"),
        ("pen_color_vector_alpha", "string s = osSetPenColor(\"\", <1.0, 1.0, 1.0>, 0.5);"),
        ("npc_say_channel", "osNpcSay(NULL_KEY, 5, \"x\");"),
        ("prim_count_none", "integer i = osGetPrimCount();"),
        ("prim_count_key", "integer i = osGetPrimCount(NULL_KEY);"),
        ("match_string_pair", "list l = osMatchString(\"a\", \"a\", 0); integer i = iwMatchString(\"a\", \"a\", 0);"),
        ("match_string_os_as_integer", "integer i = osMatchString(\"a\", \"a\", 0);"),
        ("match_string_iw_as_list", "list l = iwMatchString(\"a\", \"a\", 0);"),
        ("iw_rez_prim", "key k = iwRezPrim([], [], [], ZERO_VECTOR, ZERO_VECTOR, ZERO_ROTATION, 0);"),
        ("iw_name2key_deferred", "key k = iwAvatarName2Key(\"a\", \"b\");"),
        ("sha256", "string s = osSHA256(\"x\");"),
        ("undeclared_made_up", "osNotAFunction();"),
        ("undeclared_yengine_only", "list l = osWindVolumes();"),
        ("undeclared_without_prefix", "string s = SHA256(\"x\");"),
    };

    private static string OsslCompileSource(string body)
        => "default\n{\n    state_entry()\n    {\n        " + body + "\n    }\n}\n";

    /// <summary>ossl-cases.txt: the case name and body of every compile line, tab separated.</summary>
    private static string OsslCompileText()
    {
        var sb = new StringBuilder();
        foreach (var (name, body) in OsslCompileCases)
            sb.Append(name).Append('\t').Append(body).Append('\n');
        return sb.ToString();
    }

    private static string RunOssl(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);

        // ── disabled: the gate's master switch off ──
        using (var h = new SchedulerHarness(cfg => cfg.AddConfig("OSSL").Set("AllowOSFunctions", "false"),
                   withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            Line(sb, "engine " + h.Engine.Name);
            UUID item = h.RezScript(OsslDisabledScript, OsslAsset);
            var tap = new EventTap(h, item);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
                throw new InvalidOperationException("the OSSL disabled script was not killed: " + h.Diagnose(item));
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            string status = h.StatusOf(item);
            if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False"))
                throw new InvalidOperationException("the OSSL disabled script's status is " + status);
            bool onRunQueue = h.IsOnRunQueue(item);
            if (onRunQueue)
                throw new InvalidOperationException("the OSSL disabled script is still on the run queue");
            if (h.SaidOn.Count != 2)
                throw new InvalidOperationException($"the OSSL disabled run said {h.SaidOn.Count} lines, not two");
            if (h.SaidOn[0].Channel != 0 || h.SaidOn[0].Message != "before")
                throw new InvalidOperationException("the first say is " + h.SaidOn[0].Message);
            if (h.SaidOn[1].Channel != global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL)
                throw new InvalidOperationException("the OSSL stop shout is on channel " + h.SaidOn[1].Channel);
            Line(sb, "section disabled");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(OsslDisabledScript))));
            Line(sb, "asset " + OsslAsset);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "status " + status);
            Line(sb, "on-run-queue " + (onRunQueue ? "true" : "false"));
        }

        // ── unimplemented: iwRezPrim ──
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(OsslUnimplementedScript);
            var tap = new EventTap(h, item);
            if (!tap.PumpUntil(() => h.SaidOn.Count >= 3 && h.RunStateOf(item) == "Waiting", Cap))
                throw new InvalidOperationException("the iwRezPrim script did not finish: " + h.Diagnose(item));
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            if (h.SaidOn.Count != 3)
                throw new InvalidOperationException($"the iwRezPrim run said {h.SaidOn.Count} lines, not three");
            Line(sb, "section unimplemented");
            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(OsslUnimplementedScript))));
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "run-state " + h.RunStateOf(item));
        }

        // ── compile: what the pin's compiler accepts ──
        Line(sb, "section compile");
        foreach (var (name, body) in OsslCompileCases)
        {
            var result = PhloxCompiler.Compile(OsslCompileSource(body));
            Line(sb, "case " + name + " " + (result.HasErrors() ? "refused" : "compiled"));
        }
        return sb.ToString();
    }
}
