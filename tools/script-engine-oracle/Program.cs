// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// ResolveScriptEngine routing and the ScriptEngineChoices flag decode.
//
// The flag decode is the pinned `Source/OpenSim.Framework/ScriptCompileTarget.cs`
// compiled as shipped (see the csproj): `ScriptEngineChoices.FromFlags`,
// `NameFor`, `WithChoice` and `ScriptCompileTargets.FromFlags`, `WithTarget`.
// The routing steps mirror `Scene.ResolveScriptEngine`
// (`Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs` 108-202) over the
// two engines Ferroan's routing considers, YEngine and Phlox, and are checked
// against the pinned expectations in
// `Tests/OpenSim.Region.Framework.Tests/Scenes/Tests/ScriptEngineChoiceSelectionTests.cs`.
//
// It writes `fixtures/script-engine/cases.json` and `digest.json`. Ferroan's
// `ferroan-scripting` routing port is compared against those cases.

using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using OpenSim.Framework;

static class Program
{
    const string YEngine = "YEngine";
    const string Phlox = "InWorldz.Phlox";

    static int Main(string[] args)
    {
        var writing = false;
        var revision = "";
        var fixtures = "";
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] == "generate")
                writing = true;
            else if (args[i] == "verify")
                writing = false;
            else if (args[i] == "--revision" && i + 1 < args.Length)
                revision = args[++i];
            else if (!args[i].StartsWith("--"))
                fixtures = args[i];
        }
        if (fixtures.Length == 0 || revision.Length == 0)
        {
            Console.Error.WriteLine("usage: ScriptEngineOracle generate|verify <dir> --revision <sha>");
            return 2;
        }

        // The harness must reproduce the pinned selection tests before its
        // output is a fixture.
        Validate();

        var casesBytes = Encoding.UTF8.GetBytes(Serialize(BuildCases()));
        var sha = Convert.ToHexString(SHA256.HashData(casesBytes)).ToLowerInvariant();
        var digestBytes = Encoding.UTF8.GetBytes(
            JsonSerializer.Serialize(new Digest { revision = revision, sha256 = sha }, Options()) + "\n");

        var casesPath = Path.Combine(fixtures, "cases.json");
        var digestPath = Path.Combine(fixtures, "digest.json");
        if (writing)
        {
            Directory.CreateDirectory(fixtures);
            File.WriteAllBytes(casesPath, casesBytes);
            File.WriteAllBytes(digestPath, digestBytes);
            Console.WriteLine($"script-engine: wrote {casesPath}");
            Console.WriteLine($"script-engine: wrote {digestPath}");
            return 0;
        }
        if (!File.Exists(casesPath) || !File.Exists(digestPath))
        {
            Console.Error.WriteLine("script-engine: missing cases.json or digest.json");
            return 1;
        }
        if (!File.ReadAllBytes(casesPath).AsSpan().SequenceEqual(casesBytes))
        {
            Console.Error.WriteLine("script-engine: cases.json does not match the pin");
            return 1;
        }
        if (!File.ReadAllBytes(digestPath).AsSpan().SequenceEqual(digestBytes))
        {
            Console.Error.WriteLine("script-engine: digest.json does not match the pin");
            return 1;
        }
        Console.WriteLine("script-engine: fixture matches");
        return 0;
    }

    static JsonSerializerOptions Options() => new() { WriteIndented = true };

    // ---- the routing harness: Scene.ResolveScriptEngine, 108-202 ----

    /// <summary>
    /// A loaded script engine as <c>ResolveScriptEngine</c> sees it: its
    /// <c>ScriptEngineName</c>, its <c>HeaderAliases</c> (only an engine that
    /// implements <c>IScriptEngineSelection</c> has any), and whether it holds
    /// saved state for the item and asset. YEngine does not implement
    /// <c>IScriptEngineSelection</c>, so it has no aliases and does not accept a
    /// compile target; Phlox implements it, with the alias "Phlox"
    /// (<c>PhloxEngineHeader.PhloxAlias</c>) and <c>AcceptsCompileTarget</c>
    /// left at the interface's false default.
    /// </summary>
    sealed class MockEngine
    {
        public string Name { get; }
        public string[] Aliases { get; }
        public bool HoldsState { get; }

        public MockEngine(string name, string[] aliases, bool holdsState)
        {
            Name = name;
            Aliases = aliases;
            HoldsState = holdsState;
        }

        public bool AcceptsCompileTarget(ScriptCompileTarget target) => false;

        public bool HasHeaderAlias(string named)
        {
            foreach (var alias in Aliases)
                if (alias == named)
                    return true;
            return false;
        }
    }

    /// <summary>
    /// The engine <c>ResolveScriptEngine</c> gives a script, or null when no
    /// loaded engine takes it. <paramref name="engines"/> are the loaded ones in
    /// load order, YEngine stacked before Phlox as the selection tests stack
    /// them. Steps 1 and 5 select nothing here, as the comments note.
    /// </summary>
    static string Resolve(
        string defaultEngine,
        string source,
        uint flags,
        List<MockEngine> engines)
    {
        // Step 1 (115-128): a viewer compile target. No loaded engine accepts a
        // target -- YEngine does not implement IScriptEngineSelection and Phlox
        // leaves AcceptsCompileTarget false -- so the step selects nothing and
        // never reaches YEngine.
        var target = ScriptCompileTargets.FromFlags(flags);
        if (target != ScriptCompileTarget.Unspecified)
        {
            foreach (var engine in engines)
            {
                if (engine.AcceptsCompileTarget(target)
                    && !AnotherEngineHoldsSavedState(engines, engine))
                    return engine.Name;
            }
        }

        // Step 2 (135-142): the engine saved with the item, when loaded. The
        // real flag decode. A choice for an engine that is not loaded falls
        // through to the steps below.
        string chosen = ScriptEngineChoices.NameFor(ScriptEngineChoices.FromFlags(flags));
        if (chosen is not null)
        {
            foreach (var engine in engines)
                if (engine.Name == chosen)
                    return engine.Name;
        }

        // Step 3 (146-164): the first line "//Name:", when it names a loaded
        // engine by name or header alias.
        string named = HeaderEngine(source);
        if (named is not null)
        {
            foreach (var engine in engines)
                if (engine.Name == named || engine.HasHeaderAlias(named))
                    return engine.Name;
        }

        // The default module (167-175): the loaded engine whose
        // ScriptEngineName is the configured default.
        MockEngine defaultModule = null;
        foreach (var engine in engines)
            if (engine.Name == defaultEngine)
            {
                defaultModule = engine;
                break;
            }

        // Step 4 (177-188): saved state, the default engine first, then the
        // other loaded engines in order.
        if (defaultModule is not null && defaultModule.HoldsState)
            return defaultModule.Name;
        foreach (var engine in engines)
            if (engine != defaultModule && engine.HoldsState)
                return engine.Name;

        // Step 5 (193-200): ClaimsScript. Phlox returns false and YEngine does
        // not implement IScriptEngineSelection, so no engine claims the script.

        // Step 6 (201): the default engine, which may be null.
        return defaultModule?.Name;
    }

    static bool AnotherEngineHoldsSavedState(List<MockEngine> engines, MockEngine except)
    {
        foreach (var engine in engines)
            if (engine != except && engine.HoldsState)
                return true;
        return false;
    }

    /// <summary>
    /// The first-line parse <c>ResolveScriptEngine</c> shares with YEngine
    /// (146-165): a source starting "//" with a newline past index 5, the
    /// trimmed slice up to the newline, a colon at index 3 or later, and the
    /// text before the colon trimmed at the end.
    /// </summary>
    static string HeaderEngine(string source)
    {
        if (source is null || !source.StartsWith("//"))
            return null;
        int lineEnd = source.IndexOf('\n');
        if (lineEnd <= 5)
            return null;
        string firstline = source.Substring(2, lineEnd - 2).Trim();
        int colon = firstline.IndexOf(':');
        if (colon < 3)
            return null;
        return firstline.Substring(0, colon).TrimEnd();
    }

    // ---- the harness is checked against the pinned selection tests ----

    /// <summary>
    /// The expectations in
    /// <c>ScriptEngineChoiceSelectionTests.cs</c>:
    /// <c>ASavedEnginePicksTheEngineAheadOfTheFirstLine</c> (109-126) and
    /// <c>ASavedEngineThatIsNotLoadedFallsThroughToTheFirstLineAndTheDefault</c>
    /// (128-139). Both engines are loaded except in the fall-through cases,
    /// where only YEngine is, as the test rig loads Phlox false.
    /// </summary>
    static void Validate()
    {
        (int Choice, string Source, string Default, string Expected)[] cases =
        {
            (ScriptEngineChoices.YEngine, "x", Phlox, YEngine),
            (ScriptEngineChoices.YEngine, "//InWorldz.Phlox:\nx", Phlox, YEngine),
            (ScriptEngineChoices.YEngine, "//Phlox:\nx", Phlox, YEngine),
            (ScriptEngineChoices.Phlox, "x", YEngine, Phlox),
            (ScriptEngineChoices.Phlox, "//YEngine:\nx", YEngine, Phlox),
            (ScriptEngineChoices.None, "x", YEngine, YEngine),
            (ScriptEngineChoices.None, "//Phlox:\nx", YEngine, Phlox),
            (ScriptEngineChoices.None, "//YEngine:\nx", Phlox, YEngine),
        };
        foreach (var (choice, source, def, expected) in cases)
        {
            uint flags = ScriptEngineChoices.WithChoice(0u, choice);
            string got = Resolve(def, source, flags, Loaded(true, true, false, false));
            if (got != expected)
                throw new InvalidOperationException(
                    $"harness disagrees with the pin: choice={choice} source={source} default={def}: got {got ?? "null"}, pinned {expected}");
        }

        // A saved choice for an engine that is not loaded falls through to the
        // first line and the default; only YEngine is loaded here.
        uint phloxChoice = ScriptEngineChoices.WithChoice(0u, ScriptEngineChoices.Phlox);
        string fallThrough = Resolve(YEngine, "x", phloxChoice, Loaded(true, false, false, false));
        if (fallThrough != YEngine)
            throw new InvalidOperationException($"fall-through: got {fallThrough ?? "null"}, pinned {YEngine}");
        string fallThroughHeader = Resolve(YEngine, "//YEngine:\nx", phloxChoice, Loaded(true, false, false, false));
        if (fallThroughHeader != YEngine)
            throw new InvalidOperationException($"fall-through header: got {fallThroughHeader ?? "null"}, pinned {YEngine}");
    }

    static List<MockEngine> Loaded(bool yengine, bool phlox, bool yState, bool pState)
    {
        var engines = new List<MockEngine>();
        if (yengine)
            engines.Add(new MockEngine(YEngine, Array.Empty<string>(), yState));
        if (phlox)
            engines.Add(new MockEngine(Phlox, new[] { "Phlox" }, pState));
        return engines;
    }

    // ---- the fixture corpus ----

    static string Serialize(Corpus corpus) =>
        JsonSerializer.Serialize(corpus, Options()) + "\n";

    static Corpus BuildCases()
    {
        var cases = new List<Case>();

        // A saved engine choice (step 2), the first YEngine route.
        Add(cases, "saved_choice_yengine_over_phlox_default", "x", Choice(ScriptEngineChoices.YEngine), Phlox, true, true, false, false);
        Add(cases, "saved_choice_yengine_over_phlox_header", "//InWorldz.Phlox:\nx", Choice(ScriptEngineChoices.YEngine), Phlox, true, true, false, false);
        Add(cases, "saved_choice_yengine_over_phlox_alias_header", "//Phlox:\nx", Choice(ScriptEngineChoices.YEngine), Phlox, true, true, false, false);
        Add(cases, "saved_choice_phlox", "x", Choice(ScriptEngineChoices.Phlox), YEngine, true, true, false, false);
        Add(cases, "saved_choice_phlox_over_yengine_header", "//YEngine:\nx", Choice(ScriptEngineChoices.Phlox), YEngine, true, true, false, false);
        // A saved choice beats saved state another engine holds (step 2 before
        // step 4), as AnEngineChoicePlacesTheScriptEvenWhenAnotherEngineHoldsSavedState has it.
        Add(cases, "choice_beats_another_engine_state", "x", Choice(ScriptEngineChoices.Phlox), YEngine, true, true, true, false);
        // A Luau target with a saved YEngine choice: step 1 selects nothing (no
        // engine accepts a target), so the saved choice decides.
        Add(cases, "luau_target_with_yengine_choice", "x",
            ScriptCompileTargets.WithTarget(Choice(ScriptEngineChoices.YEngine), ScriptCompileTarget.Luau),
            Phlox, true, true, false, false);

        // No saved choice: the first line and the default decide.
        Add(cases, "no_choice_yengine_default", "x", Choice(ScriptEngineChoices.None), YEngine, true, true, false, false);
        Add(cases, "no_choice_phlox_header_yengine_default", "//Phlox:\nx", Choice(ScriptEngineChoices.None), YEngine, true, true, false, false);
        Add(cases, "no_choice_yengine_header_phlox_default", "//YEngine:\nx", Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);
        Add(cases, "phlox_alias_header", "//Phlox:\nx", Choice(ScriptEngineChoices.None), YEngine, true, true, false, false);

        // A header naming an engine that is not loaded falls through.
        Add(cases, "yengine_header_not_loaded_falls_to_phlox_default", "//YEngine:\nx", Choice(ScriptEngineChoices.None), Phlox, false, true, false, false);
        // A saved choice for an engine that is not loaded falls through.
        Add(cases, "choice_phlox_not_loaded_falls_through", "x", Choice(ScriptEngineChoices.Phlox), YEngine, true, false, false, false);
        Add(cases, "choice_phlox_not_loaded_header_yengine", "//YEngine:\nx", Choice(ScriptEngineChoices.Phlox), YEngine, true, false, false, false);

        // Saved state (step 4), the third YEngine route.
        Add(cases, "saved_yengine_state_phlox_default", "x", Choice(ScriptEngineChoices.None), Phlox, true, true, true, false);
        Add(cases, "saved_yengine_state_yengine_default", "x", Choice(ScriptEngineChoices.None), YEngine, true, true, true, false);
        Add(cases, "saved_phlox_state_yengine_default", "x", Choice(ScriptEngineChoices.None), YEngine, true, true, false, true);

        // A YEngine default engine (step 6), the fourth YEngine route.
        Add(cases, "yengine_default_engine", "x", Choice(ScriptEngineChoices.None), YEngine, true, false, false, false);

        // A yoption body is not a routing signal: on a Phlox-default region it
        // reaches Phlox at step 6.
        Add(cases, "yoption_body_phlox_default_is_phlox", "yoption arrays\ninteger x;\n", Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);

        // The default names an engine that is not loaded and no other engine
        // takes the script: ResolveScriptEngine returns null.
        Add(cases, "default_names_unloaded_engine", "x", Choice(ScriptEngineChoices.None), YEngine, false, true, false, false);

        return new Corpus { cases = cases };
    }

    static uint Choice(int code) => ScriptEngineChoices.WithChoice(0u, code);

    static void Add(
        List<Case> cases,
        string name,
        string source,
        uint flags,
        string defaultEngine,
        bool yLoaded,
        bool pLoaded,
        bool yState,
        bool pState)
    {
        string engine = Resolve(defaultEngine, source, flags, Loaded(yLoaded, pLoaded, yState, pState));
        cases.Add(new Case
        {
            name = name,
            source = source,
            flags = flags,
            default_engine = defaultEngine,
            yengine_loaded = yLoaded,
            phlox_loaded = pLoaded,
            yengine_state = yState,
            phlox_state = pState,
            engine = engine,
        });
    }

    sealed class Corpus
    {
        public List<Case> cases { get; set; }
    }

    sealed class Case
    {
        public string name { get; set; }
        public string source { get; set; }
        public uint flags { get; set; }
        public string default_engine { get; set; }
        public bool yengine_loaded { get; set; }
        public bool phlox_loaded { get; set; }
        public bool yengine_state { get; set; }
        public bool phlox_state { get; set; }
        public string engine { get; set; }
    }

    sealed class Digest
    {
        public string revision { get; set; }
        public string sha256 { get; set; }
    }
}