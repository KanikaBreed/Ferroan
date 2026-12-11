// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The script oracle (P4.19). A real Phlox engine on a Tranquillity test scene,
// through the pin's Tests/InWorldz.Phlox.Tests/SchedulerHarness.cs, with
// DoWork pumped by hand.
//
// Every recording is one recording set: a RecordingSet subclass in its own
// file under Sets/, found by reflection (RecordingSet.Discover) and run in
// ordinal order of its name. No list here names them. A set called <name>
// writes <name>.txt (the recording), the input files it lists (its script, a
// case list), and <name>.sha256, the SHA-256 of <name>.txt alone, so two sets
// never share a digest line. Each set's file says what its run records.
//
// The runs execute under the server's culture, en-US (Culture.cs 84), which
// llToUpper and llToLower read. --yengine stands YEngine up first, as a region
// running both engines does; the files must not change. verify also fails on a
// file in the directory that no set writes, other than README.md.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    // The fields the Rust compare places its prim and viewers with.
    private static readonly UUID Source = new("00000000-0000-0000-0000-000000001111");
    private static readonly UUID Owner = new("00000000-0000-0000-0000-000000002222");
    private static readonly UUID NearId = new("00000000-0000-0000-0000-000000003333");
    private static readonly UUID FarId = new("00000000-0000-0000-0000-000000004444");
    private const string PrimName = "Prim";
    private static readonly Vector3 PrimAt = new(12.5f, 40f, 23f);
    private static readonly Vector3 NearAt = new(12.5f, 50f, 23f);
    private static readonly Vector3 FarAt = new(100f, 200f, 23f);

    // The culture the server runs under, the one Culture.cs sets.
    private static readonly CultureInfo ServerCulture = new("en-US", false);

    private static readonly TimeSpan Cap = TimeSpan.FromSeconds(120);

    private static int Main(string[] args)
    {
        // The zone the local-time recording (Q567) pins: TimeZoneInfo.Local
        // is cached per process, so the zone is set before any set can read
        // it, and generate and verify run under it whatever the caller's
        // environment holds. The other sets record no wall-clock text, so
        // their files do not move with it (regenerating every set and
        // diffing proves that).
        Environment.SetEnvironmentVariable("TZ", "Europe/Berlin");
        bool yengine = args.Contains("--yengine");
        string[] rest = args.Where(a => a != "--yengine").ToArray();
        if (rest.Length != 4 || (rest[0] != "generate" && rest[0] != "verify") || rest[2] != "--revision")
        {
            Console.Error.WriteLine("usage: ScriptOracle generate|verify <directory> --revision <sha> [--yengine]");
            return 2;
        }
        string action = rest[0];
        string directory = Path.GetFullPath(rest[1]);
        string revision = rest[3];
        // The server's culture: Culture.cs 84 and 99-107 set
        // CultureInfo("en-US", false) on the thread and as
        // DefaultThreadCurrentCulture, and llToUpper and llToLower read it
        // (LSLSystemAPI.cs 15569-15570, no Invariant). The plan's row says
        // the harness culture is en-US (PHASE4-FUNCTIONS-PURE.md, question 5).
        CultureInfo.DefaultThreadCurrentCulture = ServerCulture;
        CultureInfo.CurrentCulture = ServerCulture;
        // SceneHelpers loads the simulator service assemblies relative to the working directory.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);

        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        List<RecordingSet> sets;
        var files = new List<(string Name, byte[] Bytes)>();
        try
        {
            sets = RecordingSet.Discover();
            foreach (RecordingSet set in sets)
            {
                byte[] recording = utf8.GetBytes(set.Record(revision, yengine));
                files.Add((set.Name + ".txt", recording));
                foreach (var (name, text) in set.Inputs) files.Add((name, utf8.GetBytes(text)));
                files.Add((set.Name + ".sha256", utf8.GetBytes(Hex(SHA256.HashData(recording)) + "\n")));
            }
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("script oracle: " + e);
            return 1;
        }
        var written = new HashSet<string>(StringComparer.Ordinal) { "README.md" };
        foreach (var (name, _) in files)
        {
            if (!RecordingSet.IsFileName(name) || !written.Add(name))
            {
                Console.Error.WriteLine($"script oracle: {name} is not a usable file name or two sets write it");
                return 1;
            }
        }
        string[] strays = Directory.Exists(directory)
            ? Directory.GetFiles(directory).Select(Path.GetFileName).Where(n => !written.Contains(n))
                .OrderBy(n => n, StringComparer.Ordinal).ToArray()
            : Array.Empty<string>();

        if (action == "generate")
        {
            Directory.CreateDirectory(directory);
            foreach (var (name, bytes) in files) File.WriteAllBytes(Path.Combine(directory, name), bytes);
            foreach (string stray in strays)
                Console.Error.WriteLine($"script oracle: {stray} is not written by any recording set; remove it");
            Console.WriteLine($"script oracle: wrote {directory} ({sets.Count} recording sets)");
            return 0;
        }
        int failures = 0;
        foreach (var (name, bytes) in files)
        {
            string path = Path.Combine(directory, name);
            if (!SameBytes(path, bytes))
            {
                Console.Error.WriteLine($"script oracle: {name} differs from this run");
                failures++;
            }
        }
        foreach (string stray in strays)
        {
            Console.Error.WriteLine($"script oracle: {stray} is not written by any recording set");
            failures++;
        }
        if (failures != 0) return 1;
        Console.WriteLine($"script oracle: {directory} matches ({sets.Count} recording sets)");
        return 0;
    }

    /// <summary>
    /// Whether the file at <paramref name="path"/> holds exactly <paramref name="want"/>. It reads at most one byte
    /// more than <paramref name="want"/>, so an oversized file is a mismatch and is never read whole.
    /// </summary>
    private static bool SameBytes(string path, byte[] want)
    {
        try
        {
            using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            byte[] got = new byte[want.Length + 1];
            int filled = 0;
            while (filled < got.Length)
            {
                int n = file.Read(got, filled, got.Length - filled);
                if (n == 0) break;
                filled += n;
            }
            return filled == want.Length && got.AsSpan(0, filled).SequenceEqual(want);
        }
        catch (IOException)
        {
            return false;
        }
        catch (UnauthorizedAccessException)
        {
            return false;
        }
    }

    private static TestClient Viewer(SchedulerHarness h, UUID id, Vector3 at)
    {
        var sp = SceneHelpers.AddScenePresence(h.Scene, id);
        sp.AbsolutePosition = at;
        if (Vector3.Distance(sp.AbsolutePosition, at) > 0.01f)
            throw new InvalidOperationException("viewer " + id + " is at " + sp.AbsolutePosition + ", not " + at);
        return (TestClient)sp.ControllingClient;
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// <summary>
    /// A harness for the runs driven by lines of chat (P4.19g's reset and P4.19d's sensors): the chat
    /// throttle off, so that only the run's own throttle can put a script to sleep, and no per-script
    /// listen-event cap, so the driving lines are never refused whatever the clock or a rate window
    /// does.
    /// </summary>
    private static SchedulerHarness ResetHarness(bool yengine)
    {
        var h = new SchedulerHarness(
            cfg => cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false"), withYEngine: yengine);
        RequireEngines(h, yengine);
        h.Engine.ListenManager.MaxListenEventsPerSecond = 0;
        return h;
    }

    /// <summary>One line of chat on the driving channel, as a resident would say it.</summary>
    private static void Drive(SchedulerHarness h, string message)
        => h.Scene.SimChat(message, ChatTypeEnum.Region, 7, h.Prim.AbsolutePosition, "tester", UUID.Random(), false);

    /// <summary>The lines the script said on channel 0, in order. The driving lines are on channel 7.</summary>
    private static string[] ScriptLines(SchedulerHarness h)
        => h.SaidOn.Where(s => s.Channel == 0).Select(s => s.Message).ToArray();

    private static int CountSaid(SchedulerHarness h, string line)
        => h.SaidOn.Count(s => s.Channel == 0 && s.Message == line);

    private static PhloxExecutionScheduler ExeScheduler(SchedulerHarness h)
        => (PhloxExecutionScheduler)h.Engine.GetType()
            .GetField("m_ExeScheduler", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(h.Engine)!;

    private static int TimerHandles(PhloxExecutionScheduler exe)
    {
        var handles = exe.GetType().GetField("m_TimerHandles", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(exe);
        return ((ICollection)handles).Count;
    }

    /// <summary>The min-delay wakes the scheduler has armed, one per script at most (TrackMinDelayWake).</summary>
    private static int MinDelayWakes(PhloxExecutionScheduler exe)
    {
        var handles = exe.GetType().GetField("m_MinDelayHandles", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(exe);
        return ((ICollection)handles).Count;
    }

    /// <summary>
    /// Waits for the engine's per-prim delivery lanes to empty. The object events
    /// the scene raises (a grab, a changed event) reach the scheduler through a
    /// thread pool work item per prim (PhloxEngine.PostObjectEvent), counted in
    /// ObjectPostsInFlight - the seam the engine exposes so a test does not read
    /// a queue while a post is still on its way. A pump that ran a handler before
    /// the lane had posted it would run it before the tap wrapped its Completed,
    /// so every stimulus is followed by this wait.
    /// </summary>
    private static void LanesDrained(PhloxEngine engine)
    {
        var until = DateTime.UtcNow + Cap;
        while (engine.ObjectPostsInFlight > 0)
        {
            if (DateTime.UtcNow >= until)
                throw new InvalidOperationException("script oracle min-delay run: an object event is still in flight after the wait");
            Thread.Sleep(1);
        }
    }

    private static int ResetSleeps(SchedulerHarness h, UUID item) => h.ApiFor(item).ResetSleepCount;

    private static void Require(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle run: " + problem);
    }

    private static void RequireEngines(SchedulerHarness h, bool yengine)
    {
        if (yengine != (h.YEngine != null))
            throw new InvalidOperationException("YEngine is " + (h.YEngine != null ? "up" : "not up") + " on the scene");
        if (yengine) Console.WriteLine("script oracle: YEngine is on the scene, registered before Phlox");
    }

    private static void Line(StringBuilder sb, string line) => sb.Append(line).Append('\n');

    private static string V(Vector3 v) => F(v.X) + " " + F(v.Y) + " " + F(v.Z);

    private static string F(float f) => f.ToString("R", CultureInfo.InvariantCulture);

    private static string Hex(byte[] bytes) => Convert.ToHexString(bytes).ToLowerInvariant();

    // ── Exact float text (P4.F1.3 onward) ─────────────────────────────────────

    // (string)(float) says six decimals, so an answer one ulp off the pin's
    // reads the same. The float rows' scripts say their answers through these
    // two functions instead: F writes a float as its sign, its 24-bit
    // significand and its power of two ("+10485760p-21" is 5.0), as +0 or -0,
    // as +inf or -inf, or as nan; V writes a vector as three of those. Every
    // step is exact on both engines: halving a value at or above 2 and
    // doubling one below 1 lose no bit, and the significand is an integer
    // below 2^24. The sign of a zero is read with llAtan2(0.0, f), which is pi
    // for -0 and 0 for +0, because a negative zero compares equal to zero.
    private const string ExactText =
        "string F(float f)\n{\n"
        + "    if (f != f) return \"nan\";\n"
        + "    string s = \"+\";\n"
        + "    if (f < 0.0)\n    {\n        s = \"-\";\n        f = -f;\n    }\n"
        + "    else if (f == 0.0)\n    {\n"
        + "        if (llAtan2(0.0, f) > 1.0) s = \"-\";\n"
        + "        return s + \"0\";\n    }\n"
        + "    if (f - f != 0.0) return s + \"inf\";\n"
        + "    integer e = 0;\n"
        + "    while (f >= 2.0)\n    {\n        f = f / 2.0;\n        e = e + 1;\n    }\n"
        + "    while (f < 1.0)\n    {\n        f = f * 2.0;\n        e = e - 1;\n    }\n"
        + "    return s + (string)((integer)(f * 8388608.0)) + \"p\" + (string)(e - 23);\n}\n\n"
        + "string V(vector v)\n{\n"
        + "    return \"<\" + F(v.x) + \",\" + F(v.y) + \",\" + F(v.z) + \">\";\n}\n\n";

    /// <summary>A said-case script: <see cref="ExactText"/>, then one llSay line per case, in list order.</summary>
    private static string ExactScript((string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder(ExactText);
        sb.Append("default\n{\n    state_entry()\n    {\n");
        foreach (var (name, expr) in cases)
        {
            sb.Append("        llSay(0, \"").Append(name).Append(" \" + ").Append(expr).Append(");\n");
        }
        sb.Append("    }\n}\n");
        return sb.ToString();
    }

    /// <summary>The case name and expression of every said line, tab separated.</summary>
    private static string CasesText((string Name, string Expr)[] cases)
    {
        var sb = new StringBuilder();
        foreach (var (name, expr) in cases)
        {
            sb.Append(name).Append('\t').Append(expr).Append('\n');
        }
        return sb.ToString();
    }

    // ── The said-case run (P4.F1.2, P4.F1.3 onward) ───────────────────────────

    /// <summary>
    /// One run of a said-case script: rez <paramref name="source"/> in a prim with the pin's ChatModule, pump until
    /// it said <paramref name="count"/> lines and waits, and record every line. <paramref name="what"/> names the
    /// script in the errors.
    /// </summary>
    private static string RunSaidCases(string revision, bool yengine, string what, string source, int count)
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

        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.SaidOn.Count >= count && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the " + what + " script did not say every case: " + h.Diagnose(item));
        // A fixed window after it, so a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the " + what + " script is " + h.RunStateOf(item));
        if (h.SaidOn.Count != count)
            throw new InvalidOperationException($"the {what} script said {h.SaidOn.Count} lines, not {count}");

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        foreach (var (channel, message) in h.SaidOn)
        {
            if (channel != 0)
                throw new InvalidOperationException("the " + what + " script said on channel " + channel);
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        }
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    // ── The lone-surrogate death run and the loader's own view (P4.F2.6) ───────

    // SlConst.cs 77: the error channel ShoutError speaks on.
    private const int DebugChannel = 2147483647;

    /// <summary>
    /// One lone-surrogate script (P4.F2.6). It dies in the JSON call; the
    /// recording holds the marker say, the stopped state, the terminated reason
    /// and the shout TerminateWithError makes
    /// (PhloxExecutionScheduler.cs 3452-3476, LSLSystemAPI.cs 658-662).
    /// </summary>
    private static string RunJsonDies(string revision, bool yengine, string script, UUID asset, UUID rezzedItem)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID itemId = h.RezScript(script, asset, rezzedItem);
        if (!h.PumpUntil(() => h.RunStateOf(itemId) == "Killed", Cap))
            throw new InvalidOperationException(
                "the lone-surrogate script did not die: " + h.Diagnose(itemId) + DiagnoseLoader(h.Loader, itemId));
        h.PumpFor(TimeSpan.FromMilliseconds(200));
        if (h.RunStateOf(itemId) != "Killed")
            throw new InvalidOperationException("the lone-surrogate script woke: " + h.RunStateOf(itemId));
        string status = h.StatusOf(itemId);
        int at = status.IndexOf("terminated=", StringComparison.Ordinal);
        if (at < 0) throw new InvalidOperationException("the status has no terminated reason: " + status);
        string reason = status.Substring(at + "terminated=".Length);
        if (reason == "-") throw new InvalidOperationException("the script died without a reason");
        var markers = h.SaidOn.Where(s => s.Channel != DebugChannel).ToArray();
        var errors = h.SaidOn.Where(s => s.Channel == DebugChannel).ToArray();
        if (errors.Length != 1)
            throw new InvalidOperationException("expected one error shout, found " + errors.Length);
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(script))));
        Line(sb, "asset " + asset);
        Line(sb, "item " + itemId);
        foreach (var (_, message) in markers) Line(sb, "say " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "state Killed");
        Line(sb, "terminated " + reason);
        Line(sb, "error " + Hex(Encoding.UTF8.GetBytes(errors[0].Message)));
        return sb.ToString();
    }

    /// <summary>Whether the script left its first event: waiting, or stopped for good.</summary>
    private static bool Settled(SchedulerHarness h, UUID item)
    {
        string state = h.RunStateOf(item);
        return state == "Waiting" || state == "Killed";
    }

    /// <summary>
    /// The loader's own view of one item, past what the harness's Diagnose shows: whether a load
    /// was posted for it, where its compile job sits, and the compile outcome the editor would get
    /// (WaitForCompileErrors answers null when Phlox has no load of the item). Read-only reflection
    /// over the pin's internals.
    /// </summary>
    private static string DiagnoseLoader(object loader, UUID item)
    {
        var type = loader.GetType();
        const BindingFlags flags = BindingFlags.NonPublic | BindingFlags.Instance;
        var sb = new StringBuilder(" loader:");
        var latest = type.GetField("m_LatestSerial", flags)?.GetValue(loader) as System.Collections.IDictionary;
        sb.Append($" posted={(latest is not null && latest.Contains(item))}");
        sb.Append($" compilesOutstanding={type.GetField("m_CompilesOutstanding", flags)?.GetValue(loader)}");
        sb.Append($" inFlight={(type.GetField("m_InFlight", flags)?.GetValue(loader) as ICollection)?.Count ?? -1}");
        sb.Append($" deferredByPrim={(type.GetField("m_DeferredByPrim", flags)?.GetValue(loader) as ICollection)?.Count ?? -1}");
        var wfce = type.GetMethod("WaitForCompileErrors", flags);
        object? outcome = wfce?.Invoke(loader, new object[] { item, TimeSpan.FromSeconds(3) });
        sb.Append(outcome is null
            ? " outcome=null"
            : outcome is System.Collections.Generic.List<string> errors
                ? $" outcome=[{string.Join("; ", errors)}]"
                : $" outcome={outcome}");
        return sb.ToString();
    }

    private sealed class Ref<T> { public T Value; }
}
