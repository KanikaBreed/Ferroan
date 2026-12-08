// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// ResolveScriptEngine routing and the ScriptEngineChoices flag decode.
//
// The flag decode is the pinned `Source/OpenSim.Framework/ScriptCompileTarget.cs`
// compiled as shipped (see the csproj): `ScriptEngineChoices.FromFlags`,
// `NameFor`, `WithChoice` and `ScriptCompileTargets.FromFlags`, `WithTarget`.
//
// The routing is the pinned resolver itself: `PinnedResolver.cs` carries
// `ResolveScriptEngine`, `AnotherEngineHoldsSavedState` and `HasHeaderAlias`
// verbatim from `Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs`
// (108-202, 243-252 and 254-265) with the original notice, over a stub rig
// that hands them controlled engine lists. `VerifyPinned` checks each
// verbatim block against the pinned file before a single case is generated,
// so the expected routes come from the pinned code at the pinned revision.
// The rig is then checked against the pinned selection-test expectations in
// `Tests/OpenSim.Region.Framework.Tests/Scenes/Tests/ScriptEngineChoiceSelectionTests.cs`;
// a disagreement fails the run before its output becomes a fixture.
//
// It writes `fixtures/script-engine/cases.json` and `digest.json`. Ferroan's
// `ferroan-scripting` routing port is compared against those cases.

using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Ferroan.ScriptEngineOracle;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;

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

        // The verbatim resolver must be the pinned code, and the rig must
        // reproduce the pinned selection tests, before its output is a
        // fixture.
        VerifyPinned();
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

    // ---- the verbatim resolver must be the pinned code ----

    /// <summary>
    /// Checks each verbatim block in <c>PinnedResolver.cs</c> against the
    /// pinned <c>Scene.Inventory.cs</c>, ordinal. A block the pinned file does
    /// not carry fails the run before a case is generated, so the expected
    /// routes can only come from the pinned resolver.
    /// </summary>
    static void VerifyPinned()
    {
        string pinned = File.ReadAllText(PinnedPaths.SceneInventory);
        string source = File.ReadAllText(PinnedPaths.ResolverSource);
        const string begin = "// ==== PINNED VERBATIM BEGIN: ";
        const string end = "// ==== PINNED VERBATIM END ====";
        var blocks = 0;
        string name = null;
        var block = new StringBuilder();
        foreach (string raw in source.Split('\n'))
        {
            string line = raw.TrimEnd('\r');
            if (name is null)
            {
                if (line.StartsWith(begin))
                {
                    name = line[begin.Length..];
                    int close = name.LastIndexOf(" ====");
                    if (close >= 0)
                        name = name[..close];
                    block.Clear();
                }
                continue;
            }
            if (line == end)
            {
                if (!pinned.Contains(block.ToString(), StringComparison.Ordinal))
                    throw new InvalidOperationException(
                        $"PinnedResolver.cs carries {name}, which the pinned Scene.Inventory.cs does not");
                blocks += 1;
                name = null;
                continue;
            }
            block.Append(line).Append('\n');
        }
        if (name is not null || blocks != 3)
            throw new InvalidOperationException(
                $"PinnedResolver.cs carries {blocks} complete verbatim blocks, expected 3");
        Console.WriteLine($"script-engine: {blocks} verbatim blocks match the pinned Scene.Inventory.cs");
    }

    // ---- the rig: controlled engine lists for the pinned resolver ----

    /// <summary>
    /// A loaded YEngine as the pinned resolver sees it: its
    /// <c>ScriptEngineName</c> and whether it holds saved state for the item
    /// and asset. It implements no <c>IScriptEngineSelection</c>, as
    /// <c>Yengine</c> (XMREngine.cs 61) does.
    /// </summary>
    sealed class YEngineStub : IScriptModule, IScriptStateProvider
    {
        public string ScriptEngineName => YEngine;
        public bool HoldsState { get; }

        public YEngineStub(bool holdsState)
        {
            HoldsState = holdsState;
        }

        public bool HasSavedScriptState(UUID itemID, UUID assetID) => HoldsState;
    }

    /// <summary>
    /// A loaded Phlox as the pinned resolver sees it: its name, the "Phlox"
    /// header alias (PhloxEngineHeader.cs 72) and whether it holds saved
    /// state. It implements both optional interfaces, as PhloxEngine
    /// (PhloxEngine.cs 65) does, with <c>ClaimsScript</c> false
    /// (PhloxEngine.cs 139) and <c>AcceptsCompileTarget</c> at the interface's
    /// false default.
    /// </summary>
    sealed class PhloxStub : IScriptModule, IScriptStateProvider, IScriptEngineSelection
    {
        public string ScriptEngineName => Phlox;
        public IReadOnlyList<string> HeaderAliases { get; } = new[] { "Phlox" };
        public bool HoldsState { get; }

        public PhloxStub(bool holdsState)
        {
            HoldsState = holdsState;
        }

        public bool ClaimsScript(string scriptSource) => false;
        public bool HasSavedScriptState(UUID itemID, UUID assetID) => HoldsState;
    }

    /// <summary>
    /// The engine the pinned <c>ResolveScriptEngine</c> gives, or null when no
    /// loaded engine takes the script. The rig hands it the loaded engines in
    /// registration order (<paramref name="phloxFirst"/> stacks Phlox before
    /// YEngine, as the tie cases do), the saved state each holds, and an item
    /// carrying <paramref name="flags"/>.
    /// </summary>
    static string Resolve(
        string defaultEngine,
        string source,
        uint flags,
        bool yLoaded,
        bool pLoaded,
        bool yState,
        bool pState,
        bool phloxFirst)
    {
        var y = new YEngineStub(yState);
        var p = new PhloxStub(pState);
        var order = new List<IScriptModule>();
        if (phloxFirst)
        {
            if (pLoaded)
                order.Add(p);
            if (yLoaded)
                order.Add(y);
        }
        else
        {
            if (yLoaded)
                order.Add(y);
            if (pLoaded)
                order.Add(p);
        }
        var scene = new Scene(order);
        var item = new TaskInventoryItem { Flags = flags, ItemID = new UUID(), AssetID = new UUID() };
        IScriptModule chosen = scene.ResolveScriptEngine(defaultEngine, source, item);
        return chosen?.ScriptEngineName;
    }

    // ---- the rig is checked against the pinned selection tests ----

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
            string got = Resolve(def, source, flags, true, true, false, false, false);
            if (got != expected)
                throw new InvalidOperationException(
                    $"rig disagrees with the pin: choice={choice} source={source} default={def}: got {got ?? "null"}, pinned {expected}");
        }

        // A saved choice for an engine that is not loaded falls through to the
        // first line and the default; only YEngine is loaded here.
        uint phloxChoice = ScriptEngineChoices.WithChoice(0u, ScriptEngineChoices.Phlox);
        string fallThrough = Resolve(YEngine, "x", phloxChoice, true, false, false, false, false);
        if (fallThrough != YEngine)
            throw new InvalidOperationException($"fall-through: got {fallThrough ?? "null"}, pinned {YEngine}");
        string fallThroughHeader = Resolve(YEngine, "//YEngine:\nx", phloxChoice, true, false, false, false, false);
        if (fallThroughHeader != YEngine)
            throw new InvalidOperationException($"fall-through header: got {fallThroughHeader ?? "null"}, pinned {YEngine}");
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

        // A header the pin parses after `Utils.BytesToString`
        // (SceneObjectPartInventory.cs 553) replaced an invalid byte: the
        // replacement character follows the engine name and the header still
        // names it.
        Add(cases, "header_with_replacement_char", "//YEngine:\uFFFD\nx", Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);

        // The replacement decoding, captured from the pinned runtime: the raw
        // asset bytes go through the pinned dependency's `Utils.BytesToString`
        // \u2014 the decoder the rez path runs (SceneObjectPartInventory.cs 553) \u2014
        // before the pinned resolver parses them, and the fixture records the
        // bytes, the decoded string and the engine the pin gives. A
        // `//YEngine:` header followed by one invalid byte still names
        // YEngine.
        AddRaw(cases, "raw_bytes_replacement_after_colon",
            new byte[] { (byte)'/', (byte)'/', (byte)'Y', (byte)'E', (byte)'n', (byte)'g', (byte)'i', (byte)'n', (byte)'e', (byte)':', 0xFF, (byte)'\n', (byte)'x' },
            Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);
        // The replacement character is part of the name when it precedes the
        // engine name: no loaded engine answers to it, so on a Phlox-default
        // region the script reaches the default.
        AddRaw(cases, "raw_bytes_replacement_before_name",
            new byte[] { (byte)'/', (byte)'/', 0xFF, (byte)'Y', (byte)'E', (byte)'n', (byte)'g', (byte)'i', (byte)'n', (byte)'e', (byte)':', (byte)'\n', (byte)'x' },
            Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);
        // And on a region whose default names no loaded engine the script
        // reaches no engine at all \u2014 which it would not do had the byte
        // decoded to nothing and left the name "YEngine".
        AddRaw(cases, "raw_bytes_replacement_default_names_no_engine",
            new byte[] { (byte)'/', (byte)'/', 0xFF, (byte)'Y', (byte)'E', (byte)'n', (byte)'g', (byte)'i', (byte)'n', (byte)'e', (byte)':', (byte)'\n', (byte)'x' },
            Choice(ScriptEngineChoices.None), "NoEngine", true, true, false, false);
        // Valid UTF-8 passes through the pinned decode unchanged, and the
        // header check counts characters: two two-byte characters before the
        // colon put it at index 2, before the index a header must reach, so
        // the script reaches the Phlox default.
        AddRaw(cases, "raw_bytes_valid_multibyte_keeps_character_count",
            new byte[] { (byte)'/', (byte)'/', 0xC3, 0xA9, 0xC3, 0xA9, (byte)':', (byte)'x', (byte)'\n' },
            Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);
        // The pinned decode strips one trailing NUL before decoding
        // (UtilsConversions.cs 1894-1902), so the string the resolver parses
        // ends at the NUL. The engine is the same either way — a trailing NUL
        // sits past the first line's newline or there is no newline — and the
        // fixture records the decoded string without it.
        AddRaw(cases, "raw_bytes_trailing_nul_is_stripped",
            new byte[] { (byte)'/', (byte)'/', (byte)'Y', (byte)'E', (byte)'n', (byte)'g', (byte)'i', (byte)'n', (byte)'e', (byte)':', (byte)'\n', (byte)'x', 0x00 },
            Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);
        // NEL (U+0085, UTF-8 C2 85) between the engine name and the colon.
        // The pinned `String.TrimEnd` trims it — the runtime's whitespace set
        // is the Unicode White_Space property, which includes NEL — so the
        // header still names YEngine on a Phlox-default region. The fixture
        // records the engine the pin gives; a port whose trim disagrees fails
        // this case.
        AddRaw(cases, "raw_bytes_nel_after_engine_name",
            new byte[] { (byte)'/', (byte)'/', (byte)'Y', (byte)'E', (byte)'n', (byte)'g', (byte)'i', (byte)'n', (byte)'e', 0xC2, 0x85, (byte)':', (byte)'\n', (byte)'x' },
            Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);
        // The same on the leading side, which the first line's `String.Trim`
        // answers the same way: the script reaches YEngine.
        AddRaw(cases, "raw_bytes_nel_before_engine_name",
            new byte[] { (byte)'/', (byte)'/', 0xC2, 0x85, (byte)'Y', (byte)'E', (byte)'n', (byte)'g', (byte)'i', (byte)'n', (byte)'e', (byte)':', (byte)'\n', (byte)'x' },
            Choice(ScriptEngineChoices.None), Phlox, true, true, false, false);

        // A header naming an engine that is not loaded falls through.
        Add(cases, "yengine_header_not_loaded_falls_to_phlox_default", "//YEngine:\nx", Choice(ScriptEngineChoices.None), Phlox, false, true, false, false);
        // A saved choice for an engine that is not loaded falls through.
        Add(cases, "choice_phlox_not_loaded_falls_through", "x", Choice(ScriptEngineChoices.Phlox), YEngine, true, false, false, false);
        Add(cases, "choice_phlox_not_loaded_header_yengine", "//YEngine:\nx", Choice(ScriptEngineChoices.Phlox), YEngine, true, false, false, false);

        // Saved state (step 4), the third YEngine route.
        Add(cases, "saved_yengine_state_phlox_default", "x", Choice(ScriptEngineChoices.None), Phlox, true, true, true, false);
        Add(cases, "saved_yengine_state_yengine_default", "x", Choice(ScriptEngineChoices.None), YEngine, true, true, true, false);
        Add(cases, "saved_phlox_state_yengine_default", "x", Choice(ScriptEngineChoices.None), YEngine, true, true, false, true);
        // A saved-state tie with an unavailable default goes to the engine
        // registered first: the pinned method iterates
        // `RequestModuleInterfaces` (Scene.Inventory.cs 176-188), not a fixed
        // engine order. "NoEngine" names no loaded engine.
        Add(cases, "saved_state_tie_phlox_registered_first", "x", Choice(ScriptEngineChoices.None), "NoEngine", true, true, true, true, true);
        Add(cases, "saved_state_tie_yengine_registered_first", "x", Choice(ScriptEngineChoices.None), "NoEngine", true, true, true, true, false);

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

    /// <summary>
    /// The registration order the rig stacks the loaded engines in, as the
    /// fixture records it.
    /// </summary>
    static List<string> Order(bool phloxFirst, bool yLoaded, bool pLoaded)
    {
        var order = new List<string>();
        if (phloxFirst)
        {
            if (pLoaded)
                order.Add(Phlox);
            if (yLoaded)
                order.Add(YEngine);
        }
        else
        {
            if (yLoaded)
                order.Add(YEngine);
            if (pLoaded)
                order.Add(Phlox);
        }
        return order;
    }

    static void Add(
        List<Case> cases,
        string name,
        string source,
        uint flags,
        string defaultEngine,
        bool yLoaded,
        bool pLoaded,
        bool yState,
        bool pState,
        bool phloxFirst = false)
    {
        string engine = Resolve(defaultEngine, source, flags, yLoaded, pLoaded, yState, pState, phloxFirst);
        cases.Add(new Case
        {
            name = name,
            source = source,
            flags = flags,
            default_engine = defaultEngine,
            yengine_loaded = yLoaded,
            phlox_loaded = pLoaded,
            module_order = Order(phloxFirst, yLoaded, pLoaded),
            yengine_state = yState,
            phlox_state = pState,
            engine = engine,
        });
    }

    /// <summary>
    /// A raw-byte case: the asset bytes the rez path fetches, decoded by the
    /// pinned dependency's <c>Utils.BytesToString</c> — the decoder
    /// SceneObjectPartInventory.cs 553 runs; libopenmetaverse
    /// UtilsConversions.cs 1894-1902 strips one trailing NUL, then
    /// <c>Encoding.UTF8.GetString</c> replaces ill-formed bytes — and routed
    /// by the pinned resolver. The case records the raw bytes as hex, the
    /// decoded string and the engine the pin gives, so the Rust port is
    /// compared on the bytes the pin routes and on the decode the pinned
    /// runtime runs.
    /// </summary>
    static void AddRaw(
        List<Case> cases,
        string name,
        byte[] raw,
        uint flags,
        string defaultEngine,
        bool yLoaded,
        bool pLoaded,
        bool yState,
        bool pState,
        bool phloxFirst = false)
    {
        string source = Utils.BytesToString(raw);
        string engine = Resolve(defaultEngine, source, flags, yLoaded, pLoaded, yState, pState, phloxFirst);
        cases.Add(new Case
        {
            name = name,
            source = source,
            source_hex = Convert.ToHexString(raw).ToLowerInvariant(),
            flags = flags,
            default_engine = defaultEngine,
            yengine_loaded = yLoaded,
            phlox_loaded = pLoaded,
            module_order = Order(phloxFirst, yLoaded, pLoaded),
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

        /// <summary>
        /// The raw asset bytes, lowercase hex, for a case captured through
        /// the pinned <c>Utils.BytesToString</c>; null for a case whose
        /// source is already the decoded text.
        /// </summary>
        public string source_hex { get; set; }
        public uint flags { get; set; }
        public string default_engine { get; set; }
        public bool yengine_loaded { get; set; }
        public bool phlox_loaded { get; set; }
        public List<string> module_order { get; set; }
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