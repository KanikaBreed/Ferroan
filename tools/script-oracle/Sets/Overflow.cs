// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// overflow.txt: the llReplaceSubString count edges (Q341 review fix): the two
// counts beside i32::MIN, and the shout when the pin's checked Math.Abs throws
// OverflowException at it. overflow.lsl is the script.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class OverflowSet : RecordingSet
    {
        public override string Name => "overflow";

        public override string Record(string revision, bool yengine) => RunOverflow(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("overflow.lsl", OverflowScript) };
    }

    // The overflow edges (Q341 review fix): the ids the kill shout names.
    private static readonly UUID OverflowAsset = new("00000000-0000-0000-0000-000000009999");
    private static readonly UUID OverflowItem = new("00000000-0000-0000-0000-00000000aaaa");

    // Q341 (review fix): llReplaceSubString at the count edges. The pin's
    // Math.Abs is checked: a count of i32::MIN throws OverflowException
    // after the empty-input checks and before the search, even when the
    // nonempty pattern has no match (LSLSystemAPI.cs 15689). LSL cannot
    // write the literal -2147483648, so the expression wraps to it. The
    // last statement throws on purpose, and the shout is part of the
    // recording.
    private const string OverflowScript = """
        // Q341 (review fix): llReplaceSubString at the count edges, recorded
        // on the pin. Every result is one say on channel 7 as
        // "label|value". The last statement throws on purpose.

        default {
            state_entry() {
                // Both counts are past the two matches, so each result
                // replaces every match: the negative from the end.
                llSay(7, "repl.min1|" + llReplaceSubString("aba", "a", "x", -2147483647));
                llSay(7, "repl.max|" + llReplaceSubString("aba", "a", "x", 2147483647));

                llSay(7, "done|before-throw");
                // The kill: the count is i32::MIN. The pin's Math.Abs throws
                // before the search, so the pattern missing changes nothing.
                // Phlox kills the script there and shouts the error on
                // DEBUG_CHANNEL. Nothing says after this line.
                llReplaceSubString("abc", "z", "x", -2147483647 - 1);
            }
        }
        """;

    // ── The overflow (Q341 review fix) ────────────────────────────────────────

    private static string RunOverflow(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        string source = OverflowScript;
        UUID item = h.RezScript(source, OverflowAsset, OverflowItem);
        var tap = new EventTap(h, item);
        // The script ends in a throw: PhloxExecutionScheduler.TerminateWithError
        // sets RunState to Killed and shouts the OverflowException on
        // DEBUG_CHANNEL. Either signal ends the pump; the shout is recorded
        // like every other say.
        if (!tap.PumpUntil(
                () => h.SaidOn.Any(s => s.Message.StartsWith("Script error:")) || h.RunStateOf(item) == "Killed",
                Cap))
        {
            throw new InvalidOperationException("the overflow script did not reach its throw: " + h.Diagnose(item));
        }
        // A fixed window after the kill, so a line that comes late is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(200));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "asset " + OverflowAsset + " item " + OverflowItem);
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "state " + h.RunStateOf(item));
        Line(sb, "queue " + (h.InterpreterFor(item) == null
            ? "(no interpreter)"
            : tap.Queue().Count.ToString(CultureInfo.InvariantCulture)));
        return sb.ToString();
    }
}
