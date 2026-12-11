// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// local-time.txt: Q567's local-time recording (P4.G27.11). One script reads
// the host clock in a live section, formats seventy-eight fixed instants under
// the pinned zone, and dies on an unterminated format quote; two more scripts
// each die on one of the review round's throw formats — a percent at the end
// of the format and an unterminated double-quote literal — and their shouts
// are recorded under the pct- and dq- line prefixes. The live values are the
// clock's, so the recording holds the three verdicts the pin's own test
// asserts (AgentDataRowsTests.cs TheLocalTimeFunctionsAgree: the offset is
// the zone's, the local reading minus its offset is now, and the local and
// shifted-UTC renderings of one instant agree), not the values; the
// seventy-eight case lines are deterministic and recorded whole, hex like
// every other set's says. The zone is Europe/Berlin, set in Main before
// anything can cache TimeZoneInfo.Local: the twelve instants straddle both
// 2026 daylight changes, the two fall-back 02:30 hours carry different
// offsets, and the int32 span's ends are in the table; the review round's
// seven cases add a summer 2026 instant (the percent and quote rules and the
// empty F run) and a 2005 instant (the bare single `y`). local-time.lsl,
// local-time-pct.lsl and local-time-dq.lsl are the three scripts and
// local-time-cases.txt the case name, second, isUTC and format of every
// said line, from the same list. local-time.sha256 is the SHA-256 of
// local-time.txt alone, which the tool writes for every set (Q432). The Rust
// compare in crates/ferroan-scripting/tests/local_time.rs replays the scripts
// on the Ferroan engine under the same zone: the case lines say for say, the
// three death shouts for the faults, and the live relations again for the
// engine's own clock.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class LocalTimeSet : RecordingSet
    {
        public override string Name => "local-time";

        public override string Record(string revision, bool yengine) => RunLocalTime(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("local-time.lsl", LocalTimeSource),
                ("local-time-cases.txt", LocalTimeCasesText()),
                ("local-time-pct.lsl", LocalTimePctSource),
                ("local-time-dq.lsl", LocalTimeDqSource),
            };
    }

    // The asset and the item the script rez's with (Q567), fixed so the
    // death shout carries known text, for the same reason as OsslAsset.
    private static readonly UUID LocalTimeAsset = new("00000000-0000-0000-0000-000005670001");
    private static readonly UUID LocalTimeItem = new("00000000-0000-0000-0000-000005670002");

    // The review round's two death runs (FIX 2 and FIX 3): a percent at the
    // end of the format and an unterminated double-quote literal each throw
    // their own FormatException and Phlox stops the script on it, like the
    // main run's quote death. One death per script, so each is its own run on
    // its own harness, with asset and item ids of its own.
    private static readonly UUID LocalTimePctAsset = new("00000000-0000-0000-0000-000005670003");
    private static readonly UUID LocalTimePctItem = new("00000000-0000-0000-0000-000005670004");
    private static readonly UUID LocalTimeDqAsset = new("00000000-0000-0000-0000-000005670005");
    private static readonly UUID LocalTimeDqItem = new("00000000-0000-0000-0000-000005670006");

    // The instant the two death scripts format, the summer one the review
    // round's percent and quote cases render at; the format is the one that
    // throws, and the script says nothing else.
    private const long LocalTimeDeathT = 1784120709;

    // The seventy-eight deterministic cases, in the order the script says
    // them: the default format at the twelve instants — the int32 span's
    // ends, the epoch and its neighbours, a winter noon, and the four pairs
    // around both 2026 daylight changes — in both branches; the zone offset
    // at every instant, local, and once in UTC; the named formats; the
    // isUTC=2 case; the standard characters at the spring switch; and the
    // review round's seven: the percent specifier and the double-quote
    // literal at the summer instant 2026-07-15T13:05:09Z, the empty F run in
    // the format's own, the literal's and the full-clock spellings, and the
    // bare single y at 2005-05-07. Every line rendered under Europe/Berlin on
    // .NET 10 at the probe of 10 December 2026 (docs/found/Q567.md), and
    // none threw.
    private static readonly (string Name, long T, int IsUtc, string Fmt)[] LocalTimeCases =
    {
        ("default-min-utc", -2147483648, 1, ""),
        ("default-min-local", -2147483648, 0, ""),
        ("default-epoch-utc", 0, 1, ""),
        ("default-epoch-local", 0, 0, ""),
        ("default-minus1-utc", -1, 1, ""),
        ("default-minus1-local", -1, 0, ""),
        ("default-winter-utc", 1768478400, 1, ""),
        ("default-winter-local", 1768478400, 0, ""),
        ("default-swbefore-utc", 1774745999, 1, ""),
        ("default-swbefore-local", 1774745999, 0, ""),
        ("default-swat-utc", 1774746000, 1, ""),
        ("default-swat-local", 1774746000, 0, ""),
        ("default-swafter-utc", 1774746001, 1, ""),
        ("default-swafter-local", 1774746001, 0, ""),
        ("default-fallovl1-utc", 1792888200, 1, ""),
        ("default-fallovl1-local", 1792888200, 0, ""),
        ("default-falleve-utc", 1792889999, 1, ""),
        ("default-falleve-local", 1792889999, 0, ""),
        ("default-fallat-utc", 1792890000, 1, ""),
        ("default-fallat-local", 1792890000, 0, ""),
        ("default-fallovl2-utc", 1792891800, 1, ""),
        ("default-fallovl2-local", 1792891800, 0, ""),
        ("default-max-utc", 2147483647, 1, ""),
        ("default-max-local", 2147483647, 0, ""),
        ("zzz-min-local", -2147483648, 0, "zzz"),
        ("zzz-epoch-local", 0, 0, "zzz"),
        ("zzz-minus1-local", -1, 0, "zzz"),
        ("zzz-winter-local", 1768478400, 0, "zzz"),
        ("zzz-swbefore-local", 1774745999, 0, "zzz"),
        ("zzz-swat-local", 1774746000, 0, "zzz"),
        ("zzz-swafter-local", 1774746001, 0, "zzz"),
        ("zzz-fallovl1-local", 1792888200, 0, "zzz"),
        ("zzz-falleve-local", 1792889999, 0, "zzz"),
        ("zzz-fallat-local", 1792890000, 0, "zzz"),
        ("zzz-fallovl2-local", 1792891800, 0, "zzz"),
        ("zzz-max-local", 2147483647, 0, "zzz"),
        ("zzz-epoch-utc", 0, 1, "zzz"),
        ("iso-swat-utc", 1774746000, 1, "yyyy-MM-dd HH:mm:ss"),
        ("iso-swat-local", 1774746000, 0, "yyyy-MM-dd HH:mm:ss"),
        ("ampm-winter-utc", 1768478400, 1, "h:mm:ss tt"),
        ("ampm-winter-local", 1768478400, 0, "h:mm:ss tt"),
        ("longdate-swat-utc", 1774746000, 1, "dddd, dd MMMM yyyy"),
        ("longdate-swat-local", 1774746000, 0, "dddd, dd MMMM yyyy"),
        ("round-max-utc", 2147483647, 1, "yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'fffffffK"),
        ("round-max-local", 2147483647, 0, "yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'fffffffK"),
        ("literal-epoch-utc", 0, 1, "at yyyyQQdd"),
        ("literal-epoch-local", 0, 0, "at yyyyQQdd"),
        ("zwidth-swat-local", 1774746000, 0, "HH:z"),
        ("zwidth2-swat-local", 1774746000, 0, "HH:zz"),
        ("zwidth3-swat-local", 1774746000, 0, "HH:zzzz"),
        ("frac-winter-local", 1768478400, 0, "fff"),
        ("fracF-winter-local", 1768478400, 0, "FF"),
        ("era-swat-local", 1774746000, 0, "gg"),
        ("isutc2-epoch", 0, 2, "yyyy-MM-dd HH:mm:ss"),
        ("std-d-swat-local", 1774746000, 0, "d"),
        ("std-D-swat-local", 1774746000, 0, "D"),
        ("std-t-swat-local", 1774746000, 0, "t"),
        ("std-T-swat-local", 1774746000, 0, "T"),
        ("std-g-swat-local", 1774746000, 0, "g"),
        ("std-G-swat-local", 1774746000, 0, "G"),
        ("std-m-swat-local", 1774746000, 0, "m"),
        ("std-o-swat-local", 1774746000, 0, "o"),
        ("std-r-swat-local", 1774746000, 0, "r"),
        ("std-s-swat-local", 1774746000, 0, "s"),
        ("std-u-swat-local", 1774746000, 0, "u"),
        ("std-U-swat-local", 1774746000, 0, "U"),
        ("std-y-swat-local", 1774746000, 0, "y"),
        ("std-o-swat-utc", 1774746000, 1, "o"),
        ("std-u-swat-utc", 1774746000, 1, "u"),
        ("std-U-swat-utc", 1774746000, 1, "U"),
        ("std-r-swat-utc", 1774746000, 1, "r"),
        // The review round's cases (FIX 2 to 5), at the summer instant
        // 2026-07-15T13:05:09Z and the 2005 instant 2005-05-07T00:00:00Z:
        // the percent specifier over two specifiers, the double-quote
        // literal, the empty F run in the format's own dot, the literal's
        // dot and the full-clock spelling, and the bare single y. Rendered
        // under Europe/Berlin on .NET 10 at the probe of 10 December 2026
        // (docs/found/Q567.md), and none threw.
        ("pct-H-summer", 1784120709, 1, "%H"),
        ("pct-d-summer", 1784120709, 1, "%d"),
        ("dq-lit-summer", 1784120709, 1, "HH\"h\"mm"),
        ("dotF-summer", 1784120709, 1, "ss.FFF"),
        ("hhmmss-dotF-summer", 1784120709, 1, "HH:mm:ss.FFF"),
        ("litdotF-summer", 1784120709, 1, "ss'.'FFF"),
        ("y2005-dMy", 1115424000, 1, "d/M/y"),
    };

    // The script, built from the table above: the live section first, then
    // one llSay per case in table order, then the death statement. Built
    // once, so the recording, the Inputs file and the script hash agree.
    private static readonly string LocalTimeSource = BuildLocalTimeScript();

    // The two death scripts of the review round, built from the same shape:
    // the format that throws, and nothing else said.
    private static readonly string LocalTimePctSource = BuildLocalTimeDeathScript("x%");
    private static readonly string LocalTimeDqSource = BuildLocalTimeDeathScript("\"x");

    private static string BuildLocalTimeScript()
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        sb.Append("        integer off = iwGetLocalTimeOffset();\n");
        sb.Append("        integer now = iwGetLocalTime();\n");
        sb.Append("        integer utcNow = now - off;\n");
        sb.Append("        llSay(0, \"live-offset \" + (string)off);\n");
        sb.Append("        llSay(0, \"live-local \" + (string)now);\n");
        sb.Append("        llSay(0, \"live-wallA \" + iwFormatTime(utcNow, 0, \"yyyy-MM-dd HH:mm:ss\"));\n");
        sb.Append("        llSay(0, \"live-wallB \" + iwFormatTime(now, 1, \"yyyy-MM-dd HH:mm:ss\"));\n");
        foreach (var (name, t, isUtc, fmt) in LocalTimeCases)
        {
            // LSL has no literal for the int32 minimum; the expression is
            // the same value.
            string unix = t == -2147483648
                ? "-2147483647 - 1"
                : t.ToString(CultureInfo.InvariantCulture);
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + iwFormatTime(")
                .Append(unix)
                .Append(", ")
                .Append(isUtc.ToString(CultureInfo.InvariantCulture))
                .Append(", \"")
                .Append(fmt.Replace("\"", "\\\""))
                .Append("\"));\n");
        }
        // The death statement: the unterminated literal throws the quote
        // FormatException and the scheduler stops the script on it. It is
        // the last statement, so every line above is said first.
        sb.Append("        iwFormatTime(0, 0, \"yyyy'unclosed\");\n");
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>One death script: the format that throws, and nothing else.</summary>
    private static string BuildLocalTimeDeathScript(string format)
    {
        var sb = new StringBuilder();
        sb.Append("default\n{\n    state_entry()\n    {\n");
        sb.Append("        iwFormatTime(")
            .Append(LocalTimeDeathT.ToString(CultureInfo.InvariantCulture))
            .Append(", 1, \"")
            .Append(format.Replace("\"", "\\\""))
            .Append("\");\n");
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>local-time-cases.txt: the case name, second, isUTC and format of every said line, tab separated.</summary>
    private static string LocalTimeCasesText()
    {
        var sb = new StringBuilder();
        foreach (var (name, t, isUtc, fmt) in LocalTimeCases)
        {
            sb.Append(name)
                .Append('\t')
                .Append(t.ToString(CultureInfo.InvariantCulture))
                .Append('\t')
                .Append(isUtc.ToString(CultureInfo.InvariantCulture))
                .Append('\t')
                .Append(fmt)
                .Append('\n');
        }
        return sb.ToString();
    }

    private static string RunLocalTime(string revision, bool yengine)
    {
        // Main pins the zone before any set runs; say so if that ever stops
        // holding, because every recorded wall time below reads from it.
        Require(
            TimeZoneInfo.Local.Id == "Europe/Berlin",
            "the harness zone is " + TimeZoneInfo.Local.Id + ", not Europe/Berlin");

        // The standard time patterns carry U+202F only from ICU 72 (CLDR 42)
        // on; an older libicu or the invariant globalization mode writes 0x20
        // or the invariant patterns instead, and the recorded lines would
        // differ from the committed file. Fail loudly here rather than write
        // different bytes (the review's DISCUSS 1). The culture checked is
        // the one Main installs before any set runs — ServerCulture, en-US
        // without user overrides, the culture the run's renderings read —
        // not the ambient CurrentCulture: at this gate the two are the same
        // instance, but the check names what it checks and cannot drift from
        // it if the install ever moves (the first-pass review's check 4).
        Require(
            ServerCulture.DateTimeFormat.ShortTimePattern.Contains('\u202F'),
            "the host's en-US ShortTimePattern carries no U+202F; the local-time recording needs ICU 72+ (CLDR 42+)");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);

        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "tz " + TimeZoneInfo.Local.Id);

        UUID item = h.RezScript(LocalTimeSource, LocalTimeAsset, LocalTimeItem);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
            throw new InvalidOperationException("the local-time script was not killed: " + h.Diagnose(item));
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        string status = h.StatusOf(item);
        if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False"))
            throw new InvalidOperationException("the local-time script's status is " + status);
        bool onRunQueue = h.IsOnRunQueue(item);
        if (onRunQueue)
            throw new InvalidOperationException("the local-time script is still on the run queue");

        var live = h.SaidOn
            .Where(s => s.Channel == 0 && s.Message.StartsWith("live-", StringComparison.Ordinal))
            .Select(s => s.Message)
            .ToArray();
        var cases = h.SaidOn
            .Where(s => s.Channel == 0 && !s.Message.StartsWith("live-", StringComparison.Ordinal))
            .Select(s => s.Message)
            .ToArray();
        var shouts = h.SaidOn.Where(s => s.Channel == DebugChannel).ToArray();
        if (live.Length != 4)
            throw new InvalidOperationException($"the live run said {live.Length} lines, not four");
        if (cases.Length != LocalTimeCases.Length)
            throw new InvalidOperationException(
                $"the case run said {cases.Length} lines, not {LocalTimeCases.Length}");
        if (shouts.Length != 1)
            throw new InvalidOperationException($"expected one error shout, found {shouts.Length}");
        Require(live[0].StartsWith("live-offset ", StringComparison.Ordinal), "the live lines are out of order");
        Require(live[1].StartsWith("live-local ", StringComparison.Ordinal), "the live lines are out of order");
        Require(live[2].StartsWith("live-wallA ", StringComparison.Ordinal), "the live lines are out of order");
        Require(live[3].StartsWith("live-wallB ", StringComparison.Ordinal), "the live lines are out of order");

        // The three relations the pin's own test asserts, read off the live
        // lines. The values are the clock's; the recording holds the
        // verdicts. All three have the same window of risk the pin's test
        // has: a daylight change landing between two of the reads breaks
        // them, and the twelve instants below are what makes the recording
        // see the change itself.
        long off = long.Parse(live[0]["live-offset ".Length..], CultureInfo.InvariantCulture);
        long local = long.Parse(live[1]["live-local ".Length..], CultureInfo.InvariantCulture);
        string wallA = live[2]["live-wallA ".Length..];
        string wallB = live[3]["live-wallB ".Length..];
        long now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        Require(
            Math.Abs(local - off - now) <= 2,
            $"the live local reading {local} minus its offset {off} is not now ({now})");
        Require(wallA == wallB, $"the live wall readings disagree: [{wallA}] and [{wallB}]");
        long zoneNow = (int)TimeZoneInfo.Local.GetUtcOffset(DateTime.UtcNow).TotalSeconds;
        Require(
            Math.Abs(off - zoneNow) <= 2,
            $"the live offset {off} is not the zone's {zoneNow}");

        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(LocalTimeSource))));
        Line(sb, "asset " + LocalTimeAsset);
        Line(sb, "item " + item);
        foreach (string message in cases)
            Line(sb, "said 0 " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "live-offset-agrees true");
        Line(sb, "live-local-agrees true");
        Line(sb, "live-wall-agrees true");
        Line(sb, "said " + DebugChannel + " " + Hex(Encoding.UTF8.GetBytes(shouts[0].Message)));
        Line(sb, "state Killed");
        Line(sb, "status " + status);
        Line(sb, "on-run-queue false");
        Line(sb, "queue " + tap.Queue().Count);
        // The review round's two death runs, each on its own harness.
        RunLocalTimeDeath(sb, "pct", yengine, LocalTimePctSource, LocalTimePctAsset, LocalTimePctItem,
            "percent-at-end");
        RunLocalTimeDeath(sb, "dq", yengine, LocalTimeDqSource, LocalTimeDqAsset, LocalTimeDqItem,
            "unterminated-double-quote");
        return sb.ToString();
    }

    /// <summary>
    /// One death run: rez the script, pump until Phlox stops it on the throw,
    /// and write the shout, the state and the queue under
    /// <paramref name="prefix"/>. The script says nothing but dies, so the
    /// single debug-channel shout and the stopped state are the whole
    /// recording of the run.
    /// </summary>
    private static void RunLocalTimeDeath(
        StringBuilder sb,
        string prefix,
        bool yengine,
        string script,
        UUID asset,
        UUID item,
        string what)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());
        UUID rezzy = h.RezScript(script, asset, item);
        var tap = new EventTap(h, rezzy);
        if (!tap.PumpUntil(() => h.RunStateOf(rezzy) == "Killed", Cap))
            throw new InvalidOperationException(
                $"the {what} death script was not killed: " + h.Diagnose(rezzy));
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        string status = h.StatusOf(rezzy);
        if (!status.Contains("RunState=Killed") || !status.Contains("GeneralEnable=False"))
            throw new InvalidOperationException($"the {what} death script's status is " + status);
        if (h.IsOnRunQueue(rezzy))
            throw new InvalidOperationException($"the {what} death script is still on the run queue");
        var shouts = h.SaidOn.Where(s => s.Channel == DebugChannel).ToArray();
        int others = h.SaidOn.Count(s => s.Channel != DebugChannel);
        if (others != 0)
            throw new InvalidOperationException($"the {what} death script said {others} lines beside the shout");
        if (shouts.Length != 1)
            throw new InvalidOperationException($"the {what} death run found {shouts.Length} error shouts, not one");
        Line(sb, prefix + "-script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        Line(sb, prefix + "-asset " + asset);
        Line(sb, prefix + "-item " + rezzy);
        Line(sb, prefix + "-shout " + Hex(Encoding.UTF8.GetBytes(shouts[0].Message)));
        Line(sb, prefix + "-state Killed");
        Line(sb, prefix + "-status " + status);
        Line(sb, prefix + "-on-run-queue false");
        Line(sb, prefix + "-queue " + tap.Queue().Count);
    }
}