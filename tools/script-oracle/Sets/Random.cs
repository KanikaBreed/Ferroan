// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// random.txt: P4.F1.6's (Q340) random numbers and keys. The verdict run rez's
// random.lsl and takes its one llSay; random.slua is the SLua twin the Rust
// consumer (crates/ferroan-scripting/tests/random_oracle.rs) replays. Then
// random-throw.lsl, rezzed with both ids pinned, stops on
// iwIntRandRange(0, 2147483647): the say before it, the shout on
// DEBUG_CHANNEL, the killed state and the say that never comes are recorded.
// The random values behind the verdicts are not recorded; the row compares
// their range, type and equal-bound results, not bits. The key's verdict is
// the one line whose shape is fixed: the pin's key is a version-4 GUID
// (UUID.Random() reinterprets Guid.NewGuid()), so character 15 is `4` and
// character 20 is one of `8`, `9`, `a`, `b`, and a key drawn without those
// two digits fails the verdict. Two of the sixteen are the clamp's boundary:
// iwIntRand(2147483647) and iwIntRand(-2147483648), each checked inside the
// range the pin's own Math.Min leaves, so the endpoint the clamp drops is
// recorded as dropped (docs/found/Q340.md).
//
// The recording's lines: `pin` the revision, `engine` the engine name,
// `script` and `slua` the SHA-256 of the two scripts, one `verdict` line per
// expected verdict (the case name, the type word — llGetListEntryType's
// numbering, 1 int, 2 float, 4 key — and the range or equal-bound verdict),
// then `throw script` the SHA-256 of the throw script, `throw asset`,
// `throw said` (the say before the throw), `throw state` and `throw shout`
// (the full shout on DEBUG_CHANNEL 2147483647), the message bytes in hex.
// The tool checks every say line against ExpectedVerdicts and stops the run
// on any disagreement.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class RandomSet : RecordingSet
    {
        public override string Name => "random";

        public override string Record(string revision, bool yengine) => RunRandom(revision, yengine);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[]
            {
                ("random.lsl", RandomScript),
                ("random.slua", RandomSluaScript),
                ("random-throw.lsl", RandomThrowScript),
            };
    }

    // The random run (P4.F1.6, Q340). The verdict script and its SLua twin say
    // one line per case: the case name, the engine's type word for the result
    // (llGetListEntryType and the SLua engine's own answer share the numbering
    // 1 int, 2 float, 4 key), and the range or equal-bound verdict. Every line
    // is deterministic even though the values behind it are not: llFrand(0) is
    // zero, the equal-bound forms return the bound, iwIntRandRange with
    // int.MinValue below and int.MaxValue above returns int.MinValue (Random.Next
    // takes equal bounds), and every range check is inclusive, so a float that
    // rounds up to its upper bound still says "in". The key line is
    // deterministic in its shape as well: `keyShape` checks the version-4
    // digits the pin's `UUID.Random()` always carries — character 15 is `4`,
    // character 20 is `8`, `9`, `a` or `b` — so a key drawn without those two
    // digits fails the verdict on either engine. The two `iwIntRand`
    // boundary cases pin the clamp the pin's own body carries: `Math.Min` over
    // `max + 1` caps the bound at `int.MaxValue` (LSLSystemAPI.cs 18487-18488),
    // so `iwIntRand(2147483647)` answers inside 0..2147483646 and
    // `iwIntRand(-2147483648)` inside -2147483646..0, each dropping the
    // endpoint its own `max` names. One draw cannot prove the cap: a port that
    // dropped it answers the endpoint about one draw in 2^31, and one that
    // computed the bound in 32 bits lands on the same bound through the cast,
    // so docs/found/Q340.md records the pinned source as the proof of the range
    // and the lines as its shape. The LSL form follows
    // the pin's grammar in two places where it differs from the SL dialect: a
    // user function is a top-level funcDef (a state block takes eventDefs only,
    // and an untyped in-block name compiles to nothing), and a for loop's init is
    // an expression, so the counter is declared before it. Neither grammar has
    // a ternary, so the lines are built with if/else.
    private const string RandomScript =
        """
        string typeName(integer t)
        {
            if (t == 1) return "int";
            if (t == 2) return "float";
            if (t == 4) return "key";
            return "type" + (string)t;
        }

        integer keyShape(string s)
        {
            if (llStringLength(s) != 36) return 0;
            list hex = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f"];
            list variant = ["8", "9", "a", "b"];
            integer i = 0;
            for (; i < 36; i = i + 1)
            {
                string c = llGetSubString(s, i, i);
                if (i == 8 || i == 13 || i == 18 || i == 23)
                {
                    if (c != "-") return 0;
                }
                else if (i == 14)
                {
                    // The pin's key is a version-4 GUID: character 15 is 4.
                    if (c != "4") return 0;
                }
                else if (i == 19)
                {
                    // The variant digit is 8, 9, a or b.
                    if (llListFindList(variant, [c]) < 0) return 0;
                }
                else if (llListFindList(hex, [c]) < 0)
                {
                    return 0;
                }
            }
            return 1;
        }

        default
        {
            state_entry()
            {
                string verdicts = "";
                float f0 = llFrand(0.0);
                string v0 = "nonzero";
                if (f0 == 0.0) v0 = "zero";
                verdicts = verdicts + "frand0 " + typeName(llGetListEntryType([f0], 0)) + " " + v0 + "\n";
                float f1 = llFrand(5.0);
                string v1 = "out";
                if (f1 >= 0.0 && f1 <= 5.0) v1 = "in";
                verdicts = verdicts + "frandpos " + typeName(llGetListEntryType([f1], 0)) + " " + v1 + "\n";
                float f2 = llFrand(-5.0);
                string v2 = "out";
                if (f2 <= 0.0 && f2 >= -5.0) v2 = "in";
                verdicts = verdicts + "frandneg " + typeName(llGetListEntryType([f2], 0)) + " " + v2 + "\n";
                key k = llGenerateKey();
                string v3 = "bad";
                if (keyShape((string)k)) v3 = "ok";
                verdicts = verdicts + "key " + typeName(llGetListEntryType([k], 0)) + " " + v3 + "\n";
                integer i0 = iwIntRand(0);
                string v4 = "nonzero";
                if (i0 == 0) v4 = "zero";
                verdicts = verdicts + "intrand0 " + typeName(llGetListEntryType([i0], 0)) + " " + v4 + "\n";
                integer i1 = iwIntRand(100);
                string v5 = "out";
                if (i1 >= 0 && i1 <= 100) v5 = "in";
                verdicts = verdicts + "intrandpos " + typeName(llGetListEntryType([i1], 0)) + " " + v5 + "\n";
                integer i2 = iwIntRand(-100);
                string v6 = "out";
                if (i2 <= 0 && i2 >= -100) v6 = "in";
                verdicts = verdicts + "intrandneg " + typeName(llGetListEntryType([i2], 0)) + " " + v6 + "\n";
                integer iMax = iwIntRand(2147483647);
                string vMax = "out";
                if (iMax >= 0 && iMax <= 2147483646) vMax = "in";
                verdicts = verdicts + "intrandmax " + typeName(llGetListEntryType([iMax], 0)) + " " + vMax + "\n";
                integer iMin = iwIntRand(-2147483648);
                string vMin = "out";
                if (iMin <= 0 && iMin >= -2147483646) vMin = "in";
                verdicts = verdicts + "intrandmin " + typeName(llGetListEntryType([iMin], 0)) + " " + vMin + "\n";
                integer e1 = iwIntRandRange(7, 7);
                string v7 = "ne";
                if (e1 == 7) v7 = "eq";
                verdicts = verdicts + "intrandequal " + typeName(llGetListEntryType([e1], 0)) + " " + v7 + "\n";
                integer r1 = iwIntRandRange(9, 3);
                string v8 = "out";
                if (r1 >= 3 && r1 <= 9) v8 = "in";
                verdicts = verdicts + "intrandrev " + typeName(llGetListEntryType([r1], 0)) + " " + v8 + "\n";
                integer n1 = iwIntRandRange(-5, 5);
                string v9 = "out";
                if (n1 >= -5 && n1 <= 5) v9 = "in";
                verdicts = verdicts + "intrandnorm " + typeName(llGetListEntryType([n1], 0)) + " " + v9 + "\n";
                integer w = iwIntRandRange(-2147483648, 2147483647);
                string v10 = "ne";
                if (w == -2147483648) v10 = "eq";
                verdicts = verdicts + "intrandwrap " + typeName(llGetListEntryType([w], 0)) + " " + v10 + "\n";
                float e2 = iwFrandRange(2.5, 2.5);
                string v11 = "ne";
                if (e2 == 2.5) v11 = "eq";
                verdicts = verdicts + "frangequal " + typeName(llGetListEntryType([e2], 0)) + " " + v11 + "\n";
                float r2 = iwFrandRange(4.5, 1.5);
                string v12 = "out";
                if (r2 >= 1.5 && r2 <= 4.5) v12 = "in";
                verdicts = verdicts + "frangerev " + typeName(llGetListEntryType([r2], 0)) + " " + v12 + "\n";
                float n2 = iwFrandRange(-1.5, 2.5);
                string v13 = "out";
                if (n2 >= -1.5 && n2 <= 2.5) v13 = "in";
                // The last line carries no "\n", so the message is the sixteen
                // lines joined exactly as the SLua twin's table.concat makes it.
                verdicts = verdicts + "franorm " + typeName(llGetListEntryType([n2], 0)) + " " + v13;
                llSay(0, verdicts);
            }
        }
        """;

    // The SLua twin of the verdict script, which the Rust consumer runs on the
    // Ferroan engine. The LSL form cannot run there: its `keyShape` calls
    // `llListFindList`, which no binding in the crate installs. The three `iw*`
    // calls are not the reason — the patched compiler imports an `iw*` name from
    // the `iw` table under its full name (D167, the declarations at
    // slua-patch/ossl-builtins.txt 73-75), and `register_random_iw` binds each
    // under both keys, so an LSL script may call `iwIntRand` and an SLua script
    // `iw.IntRand` alike. The engine's VM keeps integer and double values apart
    // and refuses to compare or mix them, so each integer result is read through
    // tonumber() before its range check; the type word comes from the raw value.
    // The key is checked as the lowercase 8-4-4-4-12 hex the recording's UUID
    // form is, and as the version-4 digits the pin's key carries: character 15
    // is `4` and character 20 is one of `8`, `9`, `a`, `b`.
    private const string RandomSluaScript =
        """
        local function typeName(t)
            if t == 1 then return "int" end
            if t == 2 then return "float" end
            if t == 4 then return "key" end
            return "type" .. tostring(t)
        end

        local function entryType(v)
            return llcompat.GetListEntryType({ v }, 0)
        end

        local lines = {}

        local f0 = ll.Frand(0)
        lines[#lines + 1] = "frand0 " .. typeName(entryType(f0)) .. " " .. (f0 == 0 and "zero" or "nonzero")

        local f1 = ll.Frand(5)
        lines[#lines + 1] = "frandpos " .. typeName(entryType(f1)) .. " " .. (f1 >= 0 and f1 <= 5 and "in" or "out")

        local f2 = ll.Frand(-5)
        lines[#lines + 1] = "frandneg " .. typeName(entryType(f2)) .. " " .. (f2 <= 0 and f2 >= -5 and "in" or "out")

        local k = ll.GenerateKey()
        local s = tostring(k)
        local hex = "0123456789abcdef-"
        local variant = "89ab"
        local shape = #s == 36
        for i = 1, 36 do
            local c = string.sub(s, i, i)
            if i == 9 or i == 14 or i == 19 or i == 24 then
                if c ~= "-" then shape = false end
            elseif i == 15 then
                -- The pin's key is a version-4 GUID: character 15 is 4.
                if c ~= "4" then shape = false end
            elseif i == 20 then
                -- The variant digit is 8, 9, a or b.
                if string.find(variant, c, 1, true) == nil then shape = false end
            elseif string.find(hex, c, 1, true) == nil then
                shape = false
            end
        end
        lines[#lines + 1] = "key " .. typeName(entryType(k)) .. " " .. (shape and "ok" or "bad")

        local i0 = iw.IntRand(0)
        local t0 = tonumber(i0)
        lines[#lines + 1] = "intrand0 " .. typeName(entryType(i0)) .. " " .. (t0 == 0 and "zero" or "nonzero")

        local i1 = iw.IntRand(100)
        local t1 = tonumber(i1)
        lines[#lines + 1] = "intrandpos " .. typeName(entryType(i1)) .. " " .. (t1 >= 0 and t1 <= 100 and "in" or "out")

        local i2 = iw.IntRand(-100)
        local t2 = tonumber(i2)
        lines[#lines + 1] = "intrandneg " .. typeName(entryType(i2)) .. " " .. (t2 <= 0 and t2 >= -100 and "in" or "out")

        local iMax = iw.IntRand(2147483647)
        local tMax = tonumber(iMax)
        lines[#lines + 1] = "intrandmax " .. typeName(entryType(iMax)) .. " " .. (tMax >= 0 and tMax <= 2147483646 and "in" or "out")

        local iMin = iw.IntRand(-2147483648)
        local tMin = tonumber(iMin)
        lines[#lines + 1] = "intrandmin " .. typeName(entryType(iMin)) .. " " .. (tMin <= 0 and tMin >= -2147483646 and "in" or "out")

        local e1 = iw.IntRandRange(7, 7)
        local te1 = tonumber(e1)
        lines[#lines + 1] = "intrandequal " .. typeName(entryType(e1)) .. " " .. (te1 == 7 and "eq" or "ne")

        local r1 = iw.IntRandRange(9, 3)
        local tr1 = tonumber(r1)
        lines[#lines + 1] = "intrandrev " .. typeName(entryType(r1)) .. " " .. (tr1 >= 3 and tr1 <= 9 and "in" or "out")

        local n1 = iw.IntRandRange(-5, 5)
        local tn1 = tonumber(n1)
        lines[#lines + 1] = "intrandnorm " .. typeName(entryType(n1)) .. " " .. (tn1 >= -5 and tn1 <= 5 and "in" or "out")

        local w = iw.IntRandRange(-2147483648, 2147483647)
        local tw = tonumber(w)
        lines[#lines + 1] = "intrandwrap " .. typeName(entryType(w)) .. " " .. (tw == -2147483648 and "eq" or "ne")

        local e2 = iw.FrandRange(2.5, 2.5)
        lines[#lines + 1] = "frangequal " .. typeName(entryType(e2)) .. " " .. (e2 == 2.5 and "eq" or "ne")

        local r2 = iw.FrandRange(4.5, 1.5)
        lines[#lines + 1] = "frangerev " .. typeName(entryType(r2)) .. " " .. (r2 >= 1.5 and r2 <= 4.5 and "in" or "out")

        local n2 = iw.FrandRange(-1.5, 2.5)
        lines[#lines + 1] = "franorm " .. typeName(entryType(n2)) .. " " .. (n2 >= -1.5 and n2 <= 2.5 and "in" or "out")

        ll.Say(0, table.concat(lines, "\n"))
        """;

    // The throw script: iwIntRandRange(0, 2147483647) reaches Random.Next with
    // max + 1 wrapped to int.MinValue, which throws ArgumentOutOfRangeException
    // and stops the script. Both ids are pinned, so the shout's asset id and
    // the whole text are fixed.
    private const string RandomThrowScript =
        """
        default
        {
            state_entry()
            {
                llSay(0, "before");
                integer w = iwIntRandRange(0, 2147483647);
                llSay(0, "after");
            }
        }
        """;

    // Both ids are this set's own: the harness's asset service is shared by
    // every run of one process, and no other set pins …5558 or …6668 (the
    // modulus-zero kill's …5555 and the strings and OSSL runs' …5557/…6666
    // are taken), so the shout's asset id and the whole text stay fixed.
    private static readonly UUID ThrowAsset = new("00000000-0000-0000-0000-000000005558");
    private static readonly UUID ThrowItem = new("00000000-0000-0000-0000-000000006668");

    // The sixteen deterministic verdict lines the verdict script must say, in
    // order. A run that disagrees is a finding, not a recording.
    private static readonly string[] ExpectedVerdicts =
    {
        "frand0 float zero",
        "frandpos float in",
        "frandneg float in",
        "key key ok",
        "intrand0 int zero",
        "intrandpos int in",
        "intrandneg int in",
        "intrandmax int in",
        "intrandmin int in",
        "intrandequal int eq",
        "intrandrev int in",
        "intrandnorm int in",
        "intrandwrap int eq",
        "frangequal float eq",
        "frangerev float in",
        "franorm float in",
    };

    // ── Random numbers and keys (P4.F1.6) ────────────────────────────────────

    /// <summary>
    /// The two random runs. The verdict run says the sixteen deterministic
    /// lines, each checked against <see cref="ExpectedVerdicts"/>; the throw run
    /// stops on iwIntRandRange(0, 2147483647) and is recorded as its say, shout,
    /// channel and killed state. The harness captures every chat a script says
    /// through Scene.EventManager.OnChatFromWorld, so the shout on DEBUG_CHANNEL
    /// and the say before it are both observed on the real path.
    /// </summary>
    private static string RunRandom(string revision, bool yengine)
    {
        // A source that does not compile is a finding about this row's scripts
        // themselves, and the probe answers it in a second instead of a harness
        // run: the loader's bookkeeping shows a failed compile only as "nothing
        // loaded" until its own log is read.
        string verdictCompile = CompileProbe(RandomScript);
        if (verdictCompile != "compiled")
            throw new InvalidOperationException("the random verdict script does not compile: " + verdictCompile);
        string throwCompile = CompileProbe(RandomThrowScript);
        if (throwCompile != "compiled")
            throw new InvalidOperationException("the throw script does not compile: " + throwCompile);

        string verdictMessage;
        string engine;
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            engine = h.Engine.Name;
            UUID item = h.RezScript(RandomScript);
            var tap = new EventTap(h, item);
            // A compile that fails answers here at once, in the editor's form,
            // instead of a pump that never sees the script start.
            tap.PumpFor(TimeSpan.FromMilliseconds(300));
            string compileErrors = CompileErrors(h, item);
            if (compileErrors.Length > 0)
                throw new InvalidOperationException("the random verdict script did not compile: " + compileErrors);
            if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.Said.Count > 0, Cap))
                throw new InvalidOperationException(
                    "the random verdict script did not finish state_entry: " + h.Diagnose(item)
                    + ", compile: " + CompileErrors(h, item));
            // A fixed window after it, so a line that comes later is seen too.
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            if (h.RunStateOf(item) != "Waiting")
                throw new InvalidOperationException("the random verdict script is " + h.RunStateOf(item) + ": " + h.Diagnose(item));
            var said = h.SaidOn;
            if (said.Count != 1 || said[0].Channel != 0)
                throw new InvalidOperationException(
                    "the random verdict script said " + said.Count + " chat(s), first on channel "
                    + (said.Count > 0 ? said[0].Channel.ToString() : "none"));
            verdictMessage = said[0].Message;
        }

        string[] lines = verdictMessage.Split('\n');
        if (lines.Length != ExpectedVerdicts.Length)
            throw new InvalidOperationException(
                "the verdict script said " + lines.Length + " lines, expected " + ExpectedVerdicts.Length);
        for (int i = 0; i < lines.Length; i++)
        {
            if (lines[i] != ExpectedVerdicts[i])
                throw new InvalidOperationException(
                    "verdict line " + (i + 1) + " is \"" + lines[i] + "\", expected \"" + ExpectedVerdicts[i] + "\"");
        }

        string shout;
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(RandomThrowScript, ThrowAsset, ThrowItem);
            var tap = new EventTap(h, item);
            tap.PumpFor(TimeSpan.FromMilliseconds(300));
            string compileErrors = CompileErrors(h, item);
            if (compileErrors.Length > 0)
                throw new InvalidOperationException("the throw script did not compile: " + compileErrors);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
                throw new InvalidOperationException(
                    "the throw script was not killed: " + h.RunStateOf(item) + ": " + h.Diagnose(item)
                    + ", compile: " + CompileErrors(h, item));
            tap.PumpFor(TimeSpan.FromMilliseconds(200));
            var said = h.SaidOn;
            if (said.Count != 2)
                throw new InvalidOperationException(
                    "the throw script scene said " + said.Count + " chats, expected the say before the throw and the shout");
            if (said[0].Channel != 0 || said[0].Message != "before")
                throw new InvalidOperationException(
                    "the throw script's first chat is channel " + said[0].Channel + " \"" + said[0].Message
                    + "\", expected channel 0 \"before\"");
            if (said[1].Channel != 2147483647)
                throw new InvalidOperationException(
                    "the throw shout is on channel " + said[1].Channel + ", not DEBUG_CHANNEL 2147483647");
            string head = "Script error: Script " + ThrowAsset + " encountered a problem and was stopped: ";
            if (!said[1].Message.StartsWith(head, StringComparison.Ordinal))
                throw new InvalidOperationException(
                    "the throw shout is \"" + said[1].Message + "\", expected it to start \"" + head + "\"");
            if (!said[1].Message.Contains("cannot be greater than maxValue", StringComparison.Ordinal))
                throw new InvalidOperationException(
                    "the throw shout does not carry Random.Next's message: \"" + said[1].Message + "\"");
            shout = said[1].Message;
        }

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + engine);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(RandomScript))));
        Line(sb, "slua " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(RandomSluaScript))));
        foreach (string line in ExpectedVerdicts) Line(sb, "verdict " + line);
        Line(sb, "throw script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(RandomThrowScript))));
        Line(sb, "throw asset " + ThrowAsset);
        Line(sb, "throw said 0 " + Hex(Encoding.UTF8.GetBytes("before")));
        Line(sb, "throw state Killed");
        Line(sb, "throw shout 2147483647 " + Hex(Encoding.UTF8.GetBytes(shout)));
        return sb.ToString();
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// <summary>
    /// The compile errors of one rezzed item, in the engine's "(line,col) Error:"
    /// form, joined. Empty when the compile succeeded. The query blocks until the
    /// item's compile has posted its errors, bounded by the region's own wait.
    /// </summary>
    private static string CompileErrors(SchedulerHarness h, UUID item)
    {
        var texts = new List<string>();
        foreach (var e in h.Engine.GetScriptErrors(item)) texts.Add((string)e);
        return string.Join(" | ", texts);
    }

    /// <summary>
    /// Compiles one LSL source through the same ANTLR front end the loader's
    /// compile thread uses — no Phlox header, and the source is not an `--`
    /// script, so the loader takes its LSL branch. "compiled" when the front end
    /// returned a script and the listener heard no error; otherwise the
    /// compiler's own lines, or what it threw.
    /// </summary>
    private static string CompileProbe(string source)
    {
        var listener = new ErrorCollector();
        try
        {
            var frontend = new InWorldz.Phlox.Glue.CompilerFrontend(listener, ".");
            InWorldz.Phlox.VM.CompiledScript compiled = frontend.Compile(source);
            if (compiled != null && !listener.HasErrors()) return "compiled";
        }
        catch (Exception e)
        {
            return "the compiler threw: " + e;
        }
        return listener.Errors.Count > 0
            ? string.Join(" | ", listener.Errors)
            : "the compiler returned no script and reported no error";
    }

    /// <summary>The compiler listener of <see cref="CompileProbe"/>: keeps the errors, drops the info.</summary>
    private sealed class ErrorCollector : InWorldz.Phlox.Types.ILSLListener
    {
        private readonly List<string> m_errors = new();

        public IReadOnlyList<string> Errors => m_errors;

        public void Info(string message) { }

        public void Error(string message) => m_errors.Add(message);

        public bool HasErrors() => m_errors.Count > 0;

        public void CompilationFinished() { }
    }
}
