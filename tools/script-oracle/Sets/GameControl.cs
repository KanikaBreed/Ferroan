// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// gamecontrol.txt: Q481's game-control, floater and point-at recording
// (P4.G9.7), one run on the pin's Phlox engine. The script calls each of the
// row's seven functions once and says what it observed, so every line is a
// `said <channel> <hex>` of the chat the engine produced, in order:
//
//   mode/axes/buttons  the three game-control getters, each called with a
//     string ("not a key", the pin's MissingLlFunctionTests input) and with a
//     key cast, because the engine declares the parameter `key`
//     (builtins.txt 124-126) where Phlox declares it `string`
//     (ISystemAPI.cs 811-813) and the answer must not depend on the kind;
//     the lines carry the integer and the list's length, the two things a
//     script can read of the three answers (-1, an empty list and 0).
//   after pointat / after stoppointat  the script reached the say after each
//     call, so neither stopped it; each `Command not implemented` shout
//     (LSLSystemAPI.cs 11328-11329, through NotImplemented 278 and
//     ShoutError 658-662) is the DEBUG_CHANNEL line immediately before the
//     say that follows its own call.
//   after openfloater / after closefloater  the script reached the say after
//     each, and no line arrived for either call: llOpenFloater sends the
//     granter's viewer a LoadURL only when the granter is a present, non-child
//     agent (21169-21188), and this harness holds no presence, so the recorded
//     behaviour is the silent case; llCloseFloater is the pin's stub
//     (21190-21194).
//
// The file's lines, in order: `pin`, `engine`, `script` (the SHA-256 of
// gamecontrol.lsl), `asset` (the fixed asset the script is rezzed with), one
// `said` line per chat line, then `run-state`, then `section compile` with one
// `case <name> compiled|refused` line per source in gamecontrol-cases.txt —
// what the pin's compiler says of each, from the same PhloxCompiler the ossl
// set records its 27 verdicts with. gamecontrol.sha256 is the SHA-256 of
// gamecontrol.txt alone (Q432). gamecontrol.lsl is the script and
// gamecontrol-cases.txt the case name and body of every compile line. The Rust
// compare in crates/ferroan-scripting/tests/game_control.rs replays the run on
// the Ferroan engine through the region start and compares every line, and runs
// every compile case on the patched engine and compares its verdict with the
// recorded one.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class GameControlSet : RecordingSet
    {
        public override string Name => "gamecontrol";

        public override string Record(string revision, bool yengine) => RunGameControl(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("gamecontrol.lsl", GameControlScript),
                ("gamecontrol-cases.txt", GameControlCompileText()),
            };
    }

    // The asset this set rez's with (Q481), pinned to a value no other set
    // uses: the harness's asset service is shared by every run of one process.
    private static readonly UUID GameControlAsset = new("00000000-0000-0000-0000-000000009481");

    // The one script. Each getter is called with a string and with a key cast;
    // the two not-implemented calls shout on DEBUG_CHANNEL and the script goes
    // on; the two floater calls are silent. The key cast is the form the
    // engine's `key id` declaration takes (builtins.txt 124-126); Phlox
    // widens it to its `string id` (ISystemAPI.cs 811-813) as it widens
    // llGetOwner()'s key there (MissingLlFunctionTests.cs 56-58).
    private const string GameControlScript =
        "default\n{\n    state_entry()\n    {\n"
        + "        llSay(0, \"mode str \" + (string)llGetGameControlMode(\"not a key\"));\n"
        + "        llSay(0, \"mode key \" + (string)llGetGameControlMode((key)\"00000000-0000-0000-0000-000000000000\"));\n"
        + "        llSay(0, \"axes str \" + (string)llGetListLength(llGetGameControlModeAxes(\"not a key\")));\n"
        + "        llSay(0, \"axes key \" + (string)llGetListLength(llGetGameControlModeAxes((key)\"00000000-0000-0000-0000-000000000000\")));\n"
        + "        llSay(0, \"buttons str \" + (string)llGetGameControlModeButtons(\"not a key\"));\n"
        + "        llSay(0, \"buttons key \" + (string)llGetGameControlModeButtons((key)\"00000000-0000-0000-0000-000000000000\"));\n"
        + "        llPointAt(<1.0, 2.0, 3.0>);\n"
        + "        llSay(0, \"after pointat\");\n"
        + "        llStopPointAt();\n"
        + "        llSay(0, \"after stoppointat\");\n"
        + "        llOpenFloater(\"floater\", \"http://example.invalid/\", []);\n"
        + "        llSay(0, \"after openfloater\");\n"
        + "        llCloseFloater(\"floater\");\n"
        + "        llSay(0, \"after closefloater\");\n"
        + "    }\n}\n";

    // The chat lines the run produces: ten on channel 0 — the six getter
    // answers and the four "after" says — and the two not-implemented shouts
    // on DEBUG_CHANNEL (SlConst.cs 77).
    private const int GameControlSayCount = 12;
    private const int GameControlShoutCount = 2;

    // The compile cases: whether the pin's compiler accepts each small source,
    // run inside default's state_entry, the way Q418's ossl set records its 27.
    // The pin declares llOpenFloater void (ISystemAPI.cs 1066, its compiler
    // table Defaults.cs 4510-4516), so the two forms that use the call's value
    // are refused here; the pinned engine's own table shipped it integer
    // (builtins.txt 324), which slua-patch/ll-declarations.patch corrects in the
    // copy the build makes, so Ferroan refuses them too. The four controls say
    // the rule is the pin's type and not the name: two further void calls are
    // refused the same cast, an integer call's value compiles, and the
    // recording's own statement form compiles.
    private static readonly (string Name, string Body)[] GameControlCompileCases =
    {
        ("floater_cast", "llSay(0, \"v \" + (string)llOpenFloater(\"f\", \"\", []));"),
        ("floater_declaration", "integer i = llOpenFloater(\"f\", \"\", []);"),
        ("floater_statement",
            "llOpenFloater(\"f\", \"http://example.invalid/\", []); llSay(0, \"after openfloater\");"),
        ("closefloater_cast", "llSay(0, \"v \" + (string)llCloseFloater(\"f\"));"),
        ("pointat_cast", "llSay(0, \"v \" + (string)llPointAt(<1.0, 2.0, 3.0>));"),
        ("getmode_cast", "llSay(0, \"v \" + (string)llGetGameControlMode(\"not a key\"));"),
    };

    private static string GameControlCompileSource(string body)
        => "default\n{\n    state_entry()\n    {\n        " + body + "\n    }\n}\n";

    /// <summary>gamecontrol-cases.txt: the case name and body of every compile line, tab separated.</summary>
    private static string GameControlCompileText()
    {
        var sb = new StringBuilder();
        foreach (var (name, body) in GameControlCompileCases)
            sb.Append(name).Append('\t').Append(body).Append('\n');
        return sb.ToString();
    }

    private static string RunGameControl(string revision, bool yengine)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);

        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            Line(sb, "engine " + h.Engine.Name);
            UUID item = h.RezScript(GameControlScript, GameControlAsset);
            var tap = new EventTap(h, item);
            if (!tap.PumpUntil(
                    () => h.SaidOn.Count >= GameControlSayCount && h.RunStateOf(item) == "Waiting",
                    Cap))
            {
                throw new InvalidOperationException("the game-control script did not finish: " + h.Diagnose(item));
            }
            // A fixed window after it, so a line that comes later is recorded too.
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            string status = h.RunStateOf(item);
            if (status != "Waiting")
                throw new InvalidOperationException("the game-control script is " + status);
            if (h.SaidOn.Count != GameControlSayCount)
                throw new InvalidOperationException(
                    $"the game-control run said {h.SaidOn.Count} lines, not {GameControlSayCount}");
            int shouts = h.SaidOn.Count(s => s.Channel == global::Phlox.ScriptEngine.SlConst.DEBUG_CHANNEL);
            if (shouts != GameControlShoutCount)
                throw new InvalidOperationException(
                    $"the game-control run said {shouts} DEBUG_CHANNEL lines, not {GameControlShoutCount}");

            Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(GameControlScript))));
            Line(sb, "asset " + GameControlAsset);
            foreach (var (channel, message) in h.SaidOn)
                Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
            Line(sb, "run-state " + status);
        }

        // ── compile: what the pin's compiler accepts ──
        Line(sb, "section compile");
        foreach (var (name, body) in GameControlCompileCases)
        {
            var result = PhloxCompiler.Compile(GameControlCompileSource(body));
            Line(sb, "case " + name + " " + (result.HasErrors() ? "refused" : "compiled"));
        }
        return sb.ToString();
    }
}
