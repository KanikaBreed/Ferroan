// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// NPC oracle for Q627 (P5.40): which `[NPC]` section enables the module, the
// four option flags and the creation cap.
//
// Compiles the pinned NPCModule.cs and INPCModule.cs (NpcOracle.csproj) against
// the world doubles in Stubs.cs and runs the real `Initialise` over every
// variant, then reads `Enabled` and `NPCOptionFlags` off the module and the
// private `m_MaxNumberNPCperScene` field by reflection — the field the cap test
// at NPCModule.cs 162-166 reads. It records what the module resolved, or the
// exception `Initialise` threw, for each variant. The cap-gate variants then run
// the pinned `CreateNPC` and record whether the cap test at 162-166 refused it,
// which is what makes the row's "a configured 0 is unlimited, and so is a
// negative value" evidence rather than a reading of five lines.
//
// Q628 (P5.41) adds the second fixture, create.txt: the pinned
// `CreateNPC` (151-244), `SetNPCAppearance` (121-149) and `DeleteNPC`
// (417-449) run whole over the Q628 doubles in Stubs.cs, and each scenario
// records what the module decided and what the doubled world was left with —
// the seat and its identity, owner, group title and appearance, the circuit,
// the arrival's two `CompleteMovement` facts, the attachments and factory calls
// in order, the collision refusal and the delete's cleanup. Every recorded
// value is deterministic or relational: the drawn agent ids, circuit codes and
// born instants are inputs the scenarios do not control, so the fixture
// records that they are nonzero, distinct or matching, never their values.
//
// It writes fixtures/npc/. Ordinary `cargo xtask check` does not run it.
// See README.md.

using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using Nini.Ini;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.OptionalModules.World.NPC;

static class NpcOracle
{
    const string ConfigFile = "config.txt";
    const string DigestFile = "digest.txt";
    const string CreateFile = "create.txt";
    const string CreateDigestFile = "create-digest.txt";

    static int Main(string[] args)
    {
        if (args.Length != 4 || (args[0] != "generate" && args[0] != "verify")
            || args[2] != "--revision")
        {
            Console.Error.WriteLine("usage: NpcOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        string directory = Path.GetFullPath(args[1]);
        string revision = args[3];
        if (revision.Length != 40 || revision.Any(ch => !Uri.IsHexDigit(ch)))
        {
            Console.Error.WriteLine("revision must be 40 hex characters");
            return 1;
        }
        try
        {
            if (args[0] == "generate")
                Generate(directory, revision);
            else
                Verify(directory, revision);
        }
        catch (Exception exception)
        {
            Console.Error.WriteLine(exception.Message);
            return 1;
        }
        return 0;
    }

    static void Generate(string directory, string revision)
    {
        string config = Render(revision);
        string create = RenderCreate(revision);
        string scratch = directory + ".partial";
        if (Directory.Exists(scratch))
            Directory.Delete(scratch, true);
        Directory.CreateDirectory(scratch);
        WriteAll(scratch, config, create);
        Publish(scratch, directory);
        Directory.Delete(scratch, true);
        Console.WriteLine(
            "generate: " + Variants().Count + " NPC configuration variants, "
            + CreateScenarios().Count + " create and delete scenarios");
    }

    static void Verify(string directory, string revision)
    {
        Compare(directory, ConfigFile, DigestFile, ReadAll(directory), Render(revision));
        Compare(directory, CreateFile, CreateDigestFile, ReadCreate(directory), RenderCreate(revision));
        Console.WriteLine(
            "verify: " + Variants().Count + " NPC configuration variants and "
            + CreateScenarios().Count + " create and delete scenarios match the pin");
    }

    /// <summary>
    /// One fixture file against what this run recorded: the committed bytes,
    /// then the digest, naming the first differing line so a drift is findable.
    /// </summary>
    static void Compare(string directory, string file, string digestFile, string expected, string actual)
    {
        if (expected != actual)
        {
            string[] left = expected.Split('\n');
            string[] right = actual.Split('\n');
            for (int index = 0; index < Math.Min(left.Length, right.Length); index++)
            {
                if (left[index] != right[index])
                {
                    throw new InvalidOperationException(
                        $"{file} line {index + 1} differs\ncommitted: {left[index]}\nrecorded:  {right[index]}");
                }
            }
            throw new InvalidOperationException($"{file} length differs");
        }
        string digest = File.ReadAllText(Path.Combine(directory, digestFile));
        if (digest != Sha256Line(actual))
            throw new InvalidOperationException($"{digestFile} does not match {file}");
    }

    static void WriteAll(string directory, string config, string create)
    {
        File.WriteAllText(Path.Combine(directory, ConfigFile), config);
        File.WriteAllText(Path.Combine(directory, DigestFile), Sha256Line(config));
        File.WriteAllText(Path.Combine(directory, CreateFile), create);
        File.WriteAllText(Path.Combine(directory, CreateDigestFile), Sha256Line(create));
    }

    static string Sha256Line(string text)
    {
        byte[] hash = SHA256.HashData(Encoding.UTF8.GetBytes(text));
        return Convert.ToHexString(hash).ToLowerInvariant() + "\n";
    }

    static string ReadAll(string directory)
    {
        return File.ReadAllText(Path.Combine(directory, ConfigFile));
    }

    static string ReadCreate(string directory)
    {
        return File.ReadAllText(Path.Combine(directory, CreateFile));
    }

    static void Publish(string scratch, string directory)
    {
        Directory.CreateDirectory(directory);
        foreach (string name in new[] { ConfigFile, DigestFile, CreateFile, CreateDigestFile })
        {
            string from = Path.Combine(scratch, name);
            string to = Path.Combine(directory, name);
            if (File.Exists(to))
                File.Delete(to);
            File.Copy(from, to);
        }
    }

    /// <summary>
    /// The fixture text: the stack, the sender path, the shipped master run,
    /// and one block per variant.
    /// </summary>
    static string Render(string revision)
    {
        var text = new StringBuilder();
        text.Append("pin ").Append(revision).Append('\n');
        // No runtime line: the verdicts are Nini's and the module's, neither of
        // which reads a runtime table, so the fixture stays byte-identical
        // across .NET 10 patches as the ossl-gate fixture does. The README
        // names the runtime this run recorded.
        text.Append("nini 0.9.2.16\n");
        text.Append("openmetaverse 1.2.9\n");
        text.Append("source Source/OpenSim.Region.OptionalModules/World/NPC/NPCModule.cs\n");
        text.Append("source Source/OpenSim.Region.Framework/Interfaces/INPCModule.cs\n");
        text.Append("sender NPCModule.Initialise NPCModule.NPCOptionFlags NPCModule.Enabled\n");
        text.Append("shipped-section RegionServerDefaults.ini [NPC], every key commented (2829-2850)\n");

        foreach (Variant variant in Variants())
        {
            text.Append("variant ").Append(variant.Id).Append('\n');
            text.Append("section ").Append(Escape(variant.Section)).Append('\n');
            if (variant.CreateCount is int count)
                text.Append("create_count ").Append(count).Append('\n');
            AppendOutcome(text, Run(variant.Section, variant.CreateCount));
        }

        // The stock region: the real shipped master ini, parsed as the region
        // loader merges it, run through the same Initialise; and the `[NPC]`
        // section extracted from that same file, so the Rust resolver runs on
        // the pin's own bytes and not on a transcription.
        string shipped = ShippedMaster();
        if (shipped == null)
            throw new InvalidOperationException("the pin's RegionServerDefaults.ini is not embedded");
        text.Append("variant shipped-section\n");
        text.Append("section ").Append(Escape(ExtractSection(shipped, "NPC"))).Append('\n');
        AppendOutcome(text, Run(ExtractSection(shipped, "NPC"), null));
        text.Append("variant shipped-master\n");
        text.Append("section <the pin's RegionServerDefaults.ini, embedded>\n");
        AppendOutcome(text, Run(shipped, null));
        return text.ToString();
    }

    /// <summary>
    /// The Q628 fixture text: the stack, the doubled world, the sender, and one
    /// block per scenario. Every block records what the pinned module decided
    /// and what the doubled world was left with; the drawn ids, circuit codes
    /// and born instants are recorded as relations (nonzero, distinct,
    /// matching, below the bound), never as values, so the bytes are stable.
    /// </summary>
    static string RenderCreate(string revision)
    {
        var text = new StringBuilder();
        text.Append("pin ").Append(revision).Append('\n');
        // The scenarios initialise the module through Nini like config.txt's,
        // so the stack line names it too.
        text.Append("nini 0.9.2.16\n");
        text.Append("openmetaverse 1.2.9\n");
        text.Append("source Source/OpenSim.Region.OptionalModules/World/NPC/NPCModule.cs\n");
        text.Append("source Source/OpenSim.Region.OptionalModules/World/NPC/INPCModule.cs\n");
        text.Append("doubles Scene ScenePresence NPCAvatar AuthenticateHandler AvatarAppearance IAttachmentsModule IAvatarFactoryModule KillObserver CallLog\n");
        text.Append("sender NPCModule.CreateNPC NPCModule.SetNPCAppearance NPCModule.DeleteNPC\n");
        text.Append("module-section [NPC]\n");
        foreach ((string id, Action<CreateRun> run) in CreateScenarios())
        {
            var verdicts = new CreateRun();
            run(verdicts);
            text.Append("scenario ").Append(id).Append('\n');
            foreach (string line in verdicts.Lines)
                text.Append(line).Append('\n');
        }
        return text.ToString();
    }

    /// <summary>One scenario's recorded verdicts, one `key value` line each.</summary>
    sealed class CreateRun
    {
        public List<string> Lines { get; } = new();

        public void Set(string key, string value) => Lines.Add(key + " " + value);

        public void Flag(string key, bool value) => Lines.Add(key + (value ? " true" : " false"));

        public void Num(string key, int value) => Lines.Add(key + " " + value);
    }

    static readonly Vector3 ScenarioPosition = new(128, 128, 25);

    /// <summary>The module as the shipped region registers it: the bare
    /// `[NPC]` section, enabled at the field-initial cap of 40 (Q627's
    /// `bare` variant).</summary>
    static NPCModule ShippedModule()
    {
        var module = new NPCModule();
        module.Initialise(new IniConfigSource(new StringReader("[NPC]\n")));
        return module;
    }

    /// <summary>A doubled scene with the avatar factory registered — which
    /// `SetNPCAppearance` (145-146) dereferences without a null check — and,
    /// when asked, a recording attachments module (`scene.AttachmentsModule`,
    /// read directly at 132 and 142).</summary>
    static Scene ScenarioScene(CallLog log, bool attachments)
    {
        var scene = new Scene();
        if (attachments)
            scene.AttachmentsModule = new RecordingAttachmentsModule(log);
        scene.RegisterModuleInterface<IAvatarFactoryModule>(new RecordingAvatarFactoryModule(log));
        return scene;
    }

    /// <summary>Runs one probe with the logger capturing, and returns a
    /// snapshot of the module's lines: the next probe clears the shared list,
    /// and a scenario that probes twice reads the first probe's lines after
    /// the second ran.</summary>
    static IReadOnlyList<string> Probe(Action action)
    {
        LoggerProvider.Clear();
        LoggerProvider.Capture = true;
        try
        {
            action();
        }
        finally
        {
            LoggerProvider.Capture = false;
        }
        return LoggerProvider.Messages().ToArray();
    }

    static NPCAvatar StandinViewer(Scene scene, UUID agentId, out AvatarAppearance appearance)
    {
        // A viewer stand-in: the circuit a login registers and the User-type
        // presence `AddNewAgent` (3382-3479) seats from it.
        var client = new NPCAvatar("Viewer", "Standin", agentId, ScenarioPosition, UUID.Random(), false, scene);
        client.CircuitCode = (uint)Random.Shared.Next(0, int.MaxValue);
        appearance = new AvatarAppearance();
        scene.AuthenticateHandler.AddNewCircuit(new AgentCircuitData
        {
            circuitcode = client.CircuitCode,
            AgentID = agentId,
            firstname = "Viewer",
            lastname = "Standin",
            ServiceURLs = new Dictionary<string, object>(),
            Appearance = appearance,
        });
        scene.AddNewAgent(client, PresenceType.User);
        return client;
    }

    /// <summary>
    /// The Q628 scenarios. Each runs the pinned module's real create,
    /// appearance-change and delete over the doubled world and records what it
    /// decided; the ids, circuit codes and born instants are drawn per run, so
    /// every recorded value is deterministic or relational.
    /// </summary>
    static List<(string Id, Action<CreateRun> Run)> CreateScenarios() => new()
    {
        // The chosen-id create (158-244): the id comes back, the seat holds
        // the owner, the sense flag, the born instant and the active group,
        // the group title is stored after the arrival, the appearance is the
        // copy `AddNewAgent`'s circuit data carries (204-212, Scene.cs 3436),
        // and the arrival ran with `ground` false (234).
        ("create-chosen", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var agentId = UUID.Random();
            var owner = UUID.Random();
            var groupId = UUID.Random();
            var input = new AvatarAppearance();
            UUID returned = UUID.Zero;
            Probe(() => returned = module.CreateNPC(
                "Probe", "Npc", ScenarioPosition, agentId, owner, "- NPC -", groupId, true,
                scene, input));
            AppendCreateVerdicts(run, scene, log, agentId, returned, owner, groupId, input, chosen: true);
        }),

        // The zero-id overload (151-156): the module draws the id (NPCAvatar.cs
        // 80) and the delegation's empty title and zero group are what the seat
        // stores.
        ("create-random", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var owner = UUID.Random();
            var input = new AvatarAppearance();
            UUID returned = UUID.Zero;
            Probe(() => returned = module.CreateNPC(
                "Probe", "Npc", ScenarioPosition, owner, true, scene, input));
            AppendCreateVerdicts(run, scene, log, returned, returned, owner, UUID.Zero, input, chosen: false);
        }),

        // Two chosen creates: both ids come back, both seat, two circuits.
        ("create-two-chosen", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: false);
            var module = ShippedModule();
            var first = UUID.Random();
            var second = UUID.Random();
            UUID returnedFirst = UUID.Zero;
            UUID returnedSecond = UUID.Zero;
            Probe(() =>
            {
                returnedFirst = module.CreateNPC(
                    "First", "Npc", ScenarioPosition, first, UUID.Random(), "- NPC -", UUID.Random(),
                    true, scene, new AvatarAppearance());
                returnedSecond = module.CreateNPC(
                    "Second", "Npc", ScenarioPosition, second, UUID.Random(), "- NPC -", UUID.Random(),
                    true, scene, new AvatarAppearance());
            });
            run.Flag("first_returned", returnedFirst == first);
            run.Flag("second_returned", returnedSecond == second);
            run.Num("circuits", scene.AuthenticateHandler.Circuits);
            run.Flag("both_seated",
                scene.GetScenePresence(first) != null && scene.GetScenePresence(second) != null);
            run.Flag("both_npc_roots",
                scene.GetScenePresence(first)?.IsNPC == true
                && !scene.GetScenePresence(first).IsChildAgent
                && scene.GetScenePresence(second)?.IsNPC == true
                && !scene.GetScenePresence(second).IsChildAgent);
        }),

        // Two zero-id creates: the drawn ids differ (the pin's comment at
        // 168-170 says a drawn id never collides).
        ("create-two-random", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: false);
            var module = ShippedModule();
            UUID first = UUID.Zero;
            UUID second = UUID.Zero;
            Probe(() =>
            {
                first = module.CreateNPC(
                    "First", "Npc", ScenarioPosition, UUID.Random(), true, scene, new AvatarAppearance());
                second = module.CreateNPC(
                    "Second", "Npc", ScenarioPosition, UUID.Random(), true, scene, new AvatarAppearance());
            });
            run.Flag("ids_differ", first != second);
            run.Flag("both_nonzero", first != UUID.Zero && second != UUID.Zero);
            run.Num("circuits", scene.AuthenticateHandler.Circuits);
            run.Flag("both_seated",
                scene.GetScenePresence(first) != null && scene.GetScenePresence(second) != null);
        }),

        // The collision refusal (171-176): a presence holds the chosen id, so
        // the second create logs the refusal and returns zero, the first seat
        // is untouched, no second circuit registers, and the first record is
        // still the module's to delete.
        ("create-collision", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var agentId = UUID.Random();
            var firstOwner = UUID.Random();
            UUID returnedFirst = UUID.Zero;
            UUID returnedSecond = UUID.Zero;
            IReadOnlyList<string> messages = Probe(() =>
            {
                returnedFirst = module.CreateNPC(
                    "First", "Npc", ScenarioPosition, agentId, firstOwner, "- NPC -", UUID.Random(),
                    true, scene, new AvatarAppearance());
                returnedSecond = module.CreateNPC(
                    "Second", "Npc", ScenarioPosition, agentId, UUID.Random(), "- OTHER -", UUID.Random(),
                    true, scene, new AvatarAppearance());
            });
            var sp = scene.GetScenePresence(agentId);
            // The circuit count is read before the delete below runs: the
            // delete's cleanup removes the one circuit the first create
            // registered, and the verdict is about what the refusal left.
            int circuitsAfterCreates = scene.AuthenticateHandler.Circuits;
            run.Flag("first_returned", returnedFirst == agentId);
            run.Flag("second_returned_zero", returnedSecond == UUID.Zero);
            run.Flag("refusal_logged", messages.Any(m => m.Contains("refusing to create NPC")));
            run.Flag("refusal_names_first", messages.Any(m => m.Contains("First Npc")));
            run.Num("circuits", circuitsAfterCreates);
            run.Flag("seated_untouched",
                sp != null && sp.Grouptitle == "- NPC -" && sp.ControllingClient.OwnerID == firstOwner);
            bool deleted = false;
            Probe(() => deleted = module.DeleteNPC(agentId, scene));
            run.Flag("first_still_deletable", deleted);
        }),

        // The collision check reads every presence (171), so a plain seated
        // presence — a viewer stand-in, not the module's — refuses the create
        // too, and the refusal names it.
        ("create-collision-viewer", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var viewerId = UUID.Random();
            StandinViewer(scene, viewerId, out _);
            int circuitsBefore = scene.AuthenticateHandler.Circuits;
            UUID returned = UUID.Zero;
            IReadOnlyList<string> messages = Probe(() => returned = module.CreateNPC(
                "Cloner", "Npc", ScenarioPosition, viewerId, UUID.Random(), "- NPC -", UUID.Random(),
                true, scene, new AvatarAppearance()));
            var sp = scene.GetScenePresence(viewerId);
            run.Flag("returned_zero", returned == UUID.Zero);
            run.Flag("refusal_logged", messages.Any(m => m.Contains("refusing to create NPC")));
            run.Flag("refusal_names_viewer", messages.Any(m => m.Contains("Viewer Standin")));
            run.Num("circuits_before", circuitsBefore);
            run.Num("circuits_after", scene.AuthenticateHandler.Circuits);
            run.Flag("viewer_survives", sp != null);
            run.Flag("viewer_not_npc", sp != null && !sp.IsNPC);
        }),

        // `SetNPCAppearance` (121-149) with both modules present: the delete
        // runs with `silent` false (132-133), the look is replaced by the copy
        // (137-139), the rez follows (142-143), `SendAppearance` carries the
        // NPC's id (145-146), and the name, title and owner beside the
        // appearance stay.
        ("set-appearance-full", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var agentId = UUID.Random();
            var owner = UUID.Random();
            Probe(() => module.CreateNPC(
                "Looks", "Npc", ScenarioPosition, agentId, owner, "- NPC -", UUID.Random(),
                true, scene, new AvatarAppearance()));
            var sp = scene.GetScenePresence(agentId);
            AvatarAppearance before = sp.Appearance;
            var next = new AvatarAppearance();
            log.Reset();
            var factory = (RecordingAvatarFactoryModule)scene.RequestModuleInterface<IAvatarFactoryModule>();
            bool changed = false;
            Probe(() => changed = module.SetNPCAppearance(agentId, next, scene));
            run.Flag("changed", changed);
            run.Set("call_order", log.Order);
            run.Flag("appearance_replaced", !ReferenceEquals(sp.Appearance, before));
            run.Flag("copy_flag", sp.Appearance.CopiedVisualParams);
            run.Flag("copy_source_is_input", ReferenceEquals(sp.Appearance.Source, next));
            run.Flag("name_kept", sp.Name == "Looks Npc");
            run.Flag("grouptitle_kept", sp.Grouptitle == "- NPC -");
            run.Flag("owner_kept", sp.ControllingClient.OwnerID == owner);
            run.Num("send_appearance_calls", factory.Sent.Count);
            run.Flag("send_appearance_id_matches", factory.Sent.Count == 1 && factory.Sent[0] == agentId);
        }),

        // With no attachments module the change still completes: the two gated
        // calls (132-133, 142-143) do not run and only the send remains.
        ("set-appearance-no-attachments", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: false);
            var module = ShippedModule();
            var agentId = UUID.Random();
            Probe(() => module.CreateNPC(
                "Looks", "Npc", ScenarioPosition, agentId, UUID.Random(), "- NPC -", UUID.Random(),
                true, scene, new AvatarAppearance()));
            var sp = scene.GetScenePresence(agentId);
            AvatarAppearance before = sp.Appearance;
            log.Reset();
            bool changed = false;
            Probe(() => changed = module.SetNPCAppearance(agentId, new AvatarAppearance(), scene));
            run.Flag("changed", changed);
            run.Set("call_order", log.Order);
            run.Num("delete_calls", log.CountOf("delete-silent-false"));
            run.Num("rez_calls", log.CountOf("rez"));
            run.Num("send_appearance_calls", log.CountOf("send-appearance"));
            run.Flag("appearance_replaced", !ReferenceEquals(sp.Appearance, before));
        }),

        // The three refusals (123-129): a presence the module does not know, a
        // child presence, and a missing one. None runs a module-interface call.
        ("set-appearance-not-npc", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var viewerId = UUID.Random();
            var client = StandinViewer(scene, viewerId, out AvatarAppearance standin);
            // Promoted to root, so the child test (124) passes and the module's
            // dictionary (127-129) is what refuses.
            scene.GetScenePresence(viewerId).CompleteMovement(client, false);
            bool changed = true;
            Probe(() => changed = module.SetNPCAppearance(viewerId, new AvatarAppearance(), scene));
            run.Flag("changed", changed);
            run.Num("call_count", log.Calls.Count);
            run.Flag("appearance_untouched",
                ReferenceEquals(scene.GetScenePresence(viewerId).Appearance, standin));
        }),

        ("set-appearance-child", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var viewerId = UUID.Random();
            StandinViewer(scene, viewerId, out _);
            bool changed = true;
            Probe(() => changed = module.SetNPCAppearance(viewerId, new AvatarAppearance(), scene));
            run.Flag("changed", changed);
            run.Num("call_count", log.Calls.Count);
        }),

        ("set-appearance-missing", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            bool changed = true;
            Probe(() => changed = module.SetNPCAppearance(UUID.Random(), new AvatarAppearance(), scene));
            run.Flag("changed", changed);
            run.Num("call_count", log.Calls.Count);
        }),

        // `DeleteNPC` (417-449): the close runs `CloseAgent(agentID, false)`
        // (435) — `RemoveClient` (Scene.cs 4009-4129): the root's attachments
        // derez (4083) and the kill of the local id on every client
        // (4085-4091) — and the record goes after (436-439), the removal
        // logged (440-441).
        ("delete-full", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var agentId = UUID.Random();
            var observer = new KillObserver();
            scene.KillObservers.Add(observer);
            Probe(() => module.CreateNPC(
                "Gone", "Npc", ScenarioPosition, agentId, UUID.Random(), "- NPC -", UUID.Random(),
                true, scene, new AvatarAppearance()));
            uint localId = scene.GetScenePresence(agentId).LocalId;
            log.Reset();
            bool deleted = false;
            IReadOnlyList<string> messages = Probe(() => deleted = module.DeleteNPC(agentId, scene));
            run.Flag("deleted", deleted);
            run.Flag("presence_gone", scene.GetScenePresence(agentId) == null);
            run.Flag("circuit_gone", scene.AuthenticateHandler.GetAgentCircuitData(agentId) == null);
            run.Num("circuits", scene.AuthenticateHandler.Circuits);
            run.Flag("client_gone", !scene.Clients.ContainsKey(agentId));
            run.Num("kill_calls", observer.Killed.Count);
            run.Flag("kill_id_matches_seat",
                observer.Killed.Count == 1 && observer.Killed[0].Count == 1 && observer.Killed[0][0] == localId);
            run.Flag("kill_id_nonzero",
                observer.Killed.Count == 1 && observer.Killed[0][0] != 0);
            run.Set("call_order", log.Order);
            run.Flag("removed_logged", messages.Any(m => m.Contains("Removed NPC")));
        }),

        // An id the module does not know (421-431): false, nothing closed,
        // nothing logged.
        ("delete-unknown", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            bool deleted = true;
            IReadOnlyList<string> messages = Probe(() => deleted = module.DeleteNPC(UUID.Random(), scene));
            run.Flag("deleted", deleted);
            run.Flag("removed_logged", messages.Any(m => m.Contains("Removed NPC")));
            run.Num("circuits", scene.AuthenticateHandler.Circuits);
            run.Num("presence_count", scene.Presences.Count);
        }),

        // The second delete finds the record gone (421-431) and answers false.
        ("delete-twice", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: false);
            var module = ShippedModule();
            var agentId = UUID.Random();
            Probe(() => module.CreateNPC(
                "Twice", "Npc", ScenarioPosition, agentId, UUID.Random(), "- NPC -", UUID.Random(),
                true, scene, new AvatarAppearance()));
            bool first = false;
            bool second = true;
            Probe(() =>
            {
                first = module.DeleteNPC(agentId, scene);
                second = module.DeleteNPC(agentId, scene);
            });
            run.Flag("first_deleted", first);
            run.Flag("second_deleted", second);
            run.Num("circuits", scene.AuthenticateHandler.Circuits);
            run.Flag("presence_gone", scene.GetScenePresence(agentId) == null);
        }),

        // The collision check reads the presences, so after the delete freed
        // the id a create with the same id is admitted again.
        ("delete-recreate", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: false);
            var module = ShippedModule();
            var agentId = UUID.Random();
            Probe(() => module.CreateNPC(
                "Again", "Npc", ScenarioPosition, agentId, UUID.Random(), "- NPC -", UUID.Random(),
                true, scene, new AvatarAppearance()));
            bool deleted = false;
            UUID recreated = UUID.Zero;
            Probe(() =>
            {
                deleted = module.DeleteNPC(agentId, scene);
                recreated = module.CreateNPC(
                    "Again", "Npc", ScenarioPosition, agentId, UUID.Random(), "- NPC -", UUID.Random(),
                    true, scene, new AvatarAppearance());
            });
            var sp = scene.GetScenePresence(agentId);
            run.Flag("first_deleted", deleted);
            run.Flag("recreated_returned", recreated == agentId);
            run.Flag("recreated_seated", sp != null);
            run.Flag("recreated_npc_root", sp != null && sp.IsNPC && !sp.IsChildAgent);
            run.Num("circuits", scene.AuthenticateHandler.Circuits);
        }),

        // A presence the module does not know is not the module's to close:
        // the record check comes first, so the viewer stand-in survives with
        // its circuit and no kill runs.
        ("delete-non-npc-presence", run =>
        {
            var log = new CallLog();
            var scene = ScenarioScene(log, attachments: true);
            var module = ShippedModule();
            var viewerId = UUID.Random();
            var client = StandinViewer(scene, viewerId, out _);
            scene.GetScenePresence(viewerId).CompleteMovement(client, false);
            var observer = new KillObserver();
            scene.KillObservers.Add(observer);
            bool deleted = true;
            Probe(() => deleted = module.DeleteNPC(viewerId, scene));
            run.Flag("deleted", deleted);
            run.Flag("presence_survives", scene.GetScenePresence(viewerId) != null);
            run.Flag("circuit_survives", scene.AuthenticateHandler.GetAgentCircuitData(viewerId) != null);
            run.Num("kill_calls", observer.Killed.Count);
        }),
    };

    /// <summary>
    /// The verdicts every admitted create records, chosen id or drawn: the
    /// seat and its identity, the stored owner, group and appearance, the
    /// circuit's shape, and the arrival's two facts.
    /// </summary>
    static void AppendCreateVerdicts(
        CreateRun run,
        Scene scene,
        CallLog log,
        UUID checkedId,
        UUID returned,
        UUID owner,
        UUID groupId,
        AvatarAppearance input,
        bool chosen)
    {
        var sp = scene.GetScenePresence(checkedId);
        if (chosen)
            run.Flag("returned_matches_chosen", returned == checkedId);
        else
            run.Flag("returned_nonzero", returned != UUID.Zero);
        run.Num("circuits", scene.AuthenticateHandler.Circuits);
        run.Flag("seated", sp != null);
        run.Flag("presence_type_npc", sp != null && sp.IsNPC);
        run.Flag("root_after_create", sp != null && !sp.IsChildAgent);
        run.Flag("owner_stored", sp != null && sp.ControllingClient.OwnerID == owner);
        run.Flag("sense_as_agent", sp != null && sp.ControllingClient.SenseAsAgent);
        run.Flag("born_nonempty", sp != null && !string.IsNullOrEmpty(sp.ControllingClient.Born));
        if (chosen)
            run.Flag("active_group_matches", sp != null && sp.ControllingClient.ActiveGroupId == groupId);
        else
            run.Flag("active_group_zero", sp != null && sp.ControllingClient.ActiveGroupId == UUID.Zero);
        if (chosen)
            run.Set("grouptitle", sp?.Grouptitle ?? "<null>");
        else
            run.Flag("grouptitle_empty", sp != null && sp.Grouptitle == "");
        run.Flag("name_matches", sp != null && sp.Name == "Probe Npc");
        run.Flag("appearance_copy", sp != null && sp.Appearance != null && !ReferenceEquals(sp.Appearance, input));
        run.Flag("appearance_copy_flag", sp != null && sp.Appearance != null && sp.Appearance.CopiedVisualParams);
        run.Flag("appearance_source_is_input", sp != null && sp.Appearance != null && ReferenceEquals(sp.Appearance.Source, input));
        run.Num("movement_calls", sp?.MovementCalls ?? 0);
        run.Flag("movement_ground_false", sp != null && !sp.LastMovementGround);
        run.Num("attachments_rez_calls", log.CountOf("rez"));
        run.Flag("local_id_nonzero", sp != null && sp.LocalId != 0);
        AgentCircuitData acd = scene.AuthenticateHandler.GetAgentCircuitData(checkedId);
        run.Flag("circuit_matches_acd",
            acd != null && sp != null && sp.ControllingClient.CircuitCode == acd.circuitcode);
        run.Flag("circuit_below_int_max", acd != null && acd.circuitcode <= int.MaxValue);
        run.Num("send_appearance_calls", log.CountOf("send-appearance"));
        AppendArrivalVerdicts(run);
    }

    /// <summary>
    /// The arrival turn a fresh NPC gets: the look chain of
    /// `ScenePresence.cs` 2357–2367 — a new presence's `CameraAtAxis` and
    /// `Velocity` are zero, and OpenMetaverse's `Normalize` leaves a zero
    /// vector alone, so the chain falls through to the pin's fallback
    /// constant at 2366 — then `RotateToLookAt`'s formula at 2298–2315.
    /// The pinned `ScenePresence.cs` is not compiled here — the oracle
    /// mirrors the scene framework, as it does everywhere else — so this
    /// is a transcription of the chain, the fallback constant at 2366
    /// included: a probe of the chain, not a capture of pinned code. The
    /// region ports the same chain at `arrival_look` (QR21). Computing it
    /// here over the same OpenMetaverse types is what makes the scene
    /// tests' expected look and rotation reproducible from this command.
    /// </summary>
    static void AppendArrivalVerdicts(CreateRun run)
    {
        var look = new Vector3(0f, 0f, 0f);
        look.Normalize();
        if (MathF.Abs(look.X) < 0.01f && MathF.Abs(look.Y) < 0.01f)
        {
            look = new Vector3(0f, 0f, 0f);
            look.Z = 0f;
            look.Normalize();
            if (MathF.Abs(look.X) < 0.01f && MathF.Abs(look.Y) < 0.01f)
                look = new Vector3(0.99f, 0.042f, 0f);
        }
        run.Set("arrival_look", $"{look.X:R}, {look.Y:R}, {look.Z:R}");
        float n = look.X * look.X + look.Y * look.Y;
        if (n < 0.0001f)
        {
            run.Set("arrival_rotation", "0, 0, 0, 1");
        }
        else
        {
            n = look.X / MathF.Sqrt(n);
            float angle = MathF.Acos(n);
            angle *= 0.5f;
            float s = look.Y >= 0 ? MathF.Sin(angle) : -MathF.Sin(angle);
            run.Set("arrival_rotation", $"0, 0, {s:R}, {MathF.Cos(angle):R}");
        }
    }

    /// <summary>
    /// One variant's recorded outcome: the resolved fields, or the exception
    /// `Initialise` threw with its message.
    /// </summary>
    static void AppendOutcome(StringBuilder text, Outcome outcome)
    {
        if (outcome.Error != null)
        {
            text.Append("threw ").Append(outcome.Error).Append('\n');
            if (outcome.Message != null)
                text.Append("message ").Append(Escape(outcome.Message)).Append('\n');
            return;
        }
        text.Append("enabled ").Append(outcome.Enabled ? "true" : "false").Append('\n');
        text.Append("flags ").Append(outcome.Flags).Append('\n');
        text.Append("allow_not_owned ").Append(Bool(outcome.AllowNotOwned)).Append('\n');
        text.Append("allow_sense_as_avatar ").Append(Bool(outcome.AllowSenseAsAvatar)).Append('\n');
        text.Append("allow_clone_other_avatars ").Append(Bool(outcome.AllowCloneOtherAvatars)).Append('\n');
        text.Append("no_npc_group ").Append(Bool(outcome.NoNpcGroup)).Append('\n');
        text.Append("max ").Append(outcome.Max).Append('\n');
        if (outcome.Probed)
        {
            text.Append("circuits ").Append(outcome.Circuits).Append('\n');
            text.Append("avatar_exception ").Append(Bool(outcome.AvatarException)).Append('\n');
        }
    }

    /// <summary>
    /// The verbatim text of one section of an ini: the header line through the
    /// line before the next header. A text slice, not a parser; Nini parses
    /// the whole file in <see cref="Run"/>.
    /// </summary>
    static string ExtractSection(string ini, string name)
    {
        string[] lines = ini.Replace("\r\n", "\n").Split('\n');
        var section = new StringBuilder();
        bool inside = false;
        foreach (string line in lines)
        {
            string trimmed = line.TrimStart();
            if (!inside)
            {
                if (trimmed.StartsWith("[" + name + "]", StringComparison.Ordinal))
                    inside = true;
                else
                    continue;
            }
            else if (trimmed.StartsWith("[", StringComparison.Ordinal))
            {
                break;
            }
            section.Append(line).Append('\n');
        }
        if (!inside)
            throw new InvalidOperationException("the shipped ini has no [" + name + "] section");
        return section.ToString();
    }

    static string Bool(bool value) => value ? "true" : "false";

    /// <summary>
    /// One recorded run. <see cref="CreateCount"/> is the root-presence count the
    /// cap test at NPCModule.cs 164 is given, and `null` means the variant records
    /// `Initialise` alone. At the pin that count is `Scene.GetRootNPCCount`, which
    /// delegates to the root-agent count (Scene.cs 5708-5711, TB308); the oracle
    /// supplies the number, so no verdict here depends on which counter the pin
    /// meant and the count's source is P5.41's decision.
    /// </summary>
    sealed record Variant(string Id, string Section, int? CreateCount = null);

    static List<Variant> Variants() => new()
    {
        // The shipped section itself is the `shipped-section` variant below,
        // extracted from the embedded pin file. No [NPC] section at all:
        // Configs["NPC"] is null and both modules stay off (NPCModule.cs
        // 56-58, BotManager.cs 188-189).
        new("missing", """
[Terrain]
    InitialTerrain = "pinhead-island"
"""),
        // The section with no keys at all: it exists, so Enabled defaults true.
        new("bare", """
[NPC]

[Terrain]
    InitialTerrain = "pinhead-island"
"""),
        new("enabled-false", "[NPC]\n    Enabled = false\n"),
        new("enabled-true", "[NPC]\n    Enabled = true\n"),
        // Nini's GetBoolean throws ArgumentException on anything else.
        new("enabled-garbage", "[NPC]\n    Enabled = maybe\n"),
        new("enabled-empty", "[NPC]\n    Enabled =\n"),
        // Case and padding: the parser trims the value and the key match is
        // exact, so a wrongly cased key misses the read (NPCModule.cs 58).
        new("enabled-padded-case", "[NPC]\n    Enabled =  TRUE \n"),
        new("lower-key-miss", "[NPC]\n    enabled = false\n"),
        // The section name is exact-case too, and this is the spelling that tells
        // the two apart: `[npc]` with no keys. If `Configs["NPC"]` missed it the
        // module is off (`enabled false`); if Nini folded the case it would find
        // the section and answer `Enabled`'s default true. A lowercase section
        // *with* `Enabled = false` answers false either way and proves nothing.
        new("section-lower-miss", "[npc]\n"),
        // The cap field: the shipped default, the two unlimited spellings, a
        // configured value, and the two throws.
        new("cap-default", "[NPC]\n    Enabled = true\n"),
        new("cap-zero", "[NPC]\n    MaxNumberNPCsPerScene = 0\n"),
        new("cap-negative", "[NPC]\n    MaxNumberNPCsPerScene = -1\n"),
        new("cap-seven", "[NPC]\n    MaxNumberNPCsPerScene = 7\n"),
        new("cap-plus-sign", "[NPC]\n    MaxNumberNPCsPerScene = +12\n"),
        new("cap-leading-zero", "[NPC]\n    MaxNumberNPCsPerScene = 007\n"),
        new("cap-garbage", "[NPC]\n    MaxNumberNPCsPerScene = seven\n"),
        new("cap-overflow", "[NPC]\n    MaxNumberNPCsPerScene = 2147483648\n"),
        // The four flags, every one false.
        new("flags-false", """
[NPC]
    AllowNotOwned = false
    AllowSenseAsAvatar = false
    AllowCloneOtherAvatars = false
    NoNPCGroup = false
"""),
        // One flag false at a time. `flags-false` clears all four and every other
        // variant sets them, so with those alone the recorded int is 15 or 0 and
        // a wrong bit position in the comparison would still match: each of these
        // pins one of `NPCOptionsFlags`' four bits (INPCModule.cs 38-41) on its
        // own, which is what makes the recorded int worth comparing.
        new("flags-not-owned-false", """
[NPC]
    AllowNotOwned = false
"""),
        new("flags-sense-false", """
[NPC]
    AllowSenseAsAvatar = false
"""),
        new("flags-clone-false", """
[NPC]
    AllowCloneOtherAvatars = false
"""),
        new("flags-group-false", """
[NPC]
    NoNPCGroup = false
"""),
        // A disabled module reads none of them: the flags stay at None (59)
        // and the cap field keeps its initial 40 (48), because 62-74 are
        // inside `if (Enabled)`.
        new("disabled-keeps-initial-cap", """
[NPC]
    Enabled = false
    MaxNumberNPCsPerScene = 7
    AllowNotOwned = false
    AllowSenseAsAvatar = false
    AllowCloneOtherAvatars = false
    NoNPCGroup = false
"""),
        // The key spellings are exact: these three miss their reads.
        new("lower-flag-miss", """
[NPC]
    allownotowned = false
    allowsenseasavatar = false
    allowcloneotheravatars = false
    nonpcgroup = false
"""),
        // The cap gate itself: the pinned `CreateNPC` run with the root-presence
        // count the test at 162-166 is given. A refusal returns before the
        // circuit at 227, so `circuits 0` is the gate refusing and `circuits 1`
        // is a create it admitted. The `> 0` test is what makes 0 and a negative
        // value unlimited, and a field-only recording cannot tell that apart from
        // a cap of 0 refusing everything.
        new("gate-cap40-at-40", "[NPC]\n", 40),
        new("gate-cap40-below-40", "[NPC]\n", 39),
        new("gate-cap7-at-7", "[NPC]\n    MaxNumberNPCsPerScene = 7\n", 7),
        new("gate-cap7-below-7", "[NPC]\n    MaxNumberNPCsPerScene = 7\n", 6),
        new("gate-cap0-unlimited", "[NPC]\n    MaxNumberNPCsPerScene = 0\n", 1000),
        new("gate-cap-negative-unlimited", "[NPC]\n    MaxNumberNPCsPerScene = -1\n", 1000),
    };

    sealed class Outcome
    {
        public string Error;
        public string Message;
        public bool Enabled;
        public int Flags;
        public bool AllowNotOwned;
        public bool AllowSenseAsAvatar;
        public bool AllowCloneOtherAvatars;
        public bool NoNpcGroup;
        public int Max;
        public bool Probed;
        public int Circuits;
        public bool AvatarException;
    }

    /// <summary>
    /// Runs the pinned module's real Initialise over one configuration and
    /// reads the three resolved fields, the cap field by reflection.
    /// </summary>
    static Outcome Run(string section, int? createCount)
    {
        var outcome = new Outcome();
        try
        {
            IConfigSource source = new IniConfigSource(new StringReader(section));
            NPCModule module = new();
            module.Initialise(source);
            outcome.Enabled = module.Enabled;
            var flags = module.NPCOptionFlags;
            outcome.Flags = (int)flags;
            outcome.AllowNotOwned = (flags & NPCOptionsFlags.AllowNotOwned) != 0;
            outcome.AllowSenseAsAvatar = (flags & NPCOptionsFlags.AllowSenseAsAvatar) != 0;
            outcome.AllowCloneOtherAvatars = (flags & NPCOptionsFlags.AllowCloneOtherAvatars) != 0;
            outcome.NoNpcGroup = (flags & NPCOptionsFlags.NoNPCGroup) != 0;
            FieldInfo field = typeof(NPCModule).GetField(
                "m_MaxNumberNPCperScene", BindingFlags.Instance | BindingFlags.NonPublic);
            if (field == null)
                throw new InvalidOperationException("the pin's cap field moved or was renamed");
            outcome.Max = (int)field.GetValue(module);

            if (createCount is int count)
            {
                // The cap test is CreateNPC's first statement (162-166), so a
                // refusal returns before the circuit is registered (227). The
                // registered-circuit count is the discriminator: the returned id
                // cannot be one, because the zero-id constructor draws a random
                // id the pin never repeats (NPCAvatar.cs 80).
                var scene = new Scene { RootNPCCount = count };
                LoggerProvider.Clear();
                LoggerProvider.Capture = true;
                try
                {
                    module.CreateNPC(
                        "Probe", "Npc", new Vector3(128, 128, 25),
                        UUID.Zero, true, scene, new AvatarAppearance());
                }
                finally
                {
                    LoggerProvider.Capture = false;
                }
                outcome.Probed = true;
                outcome.Circuits = scene.AuthenticateHandler.Circuits;
                outcome.AvatarException = LoggerProvider.Messages().Any(message =>
                    message.Contains("exception creating NPC avatar", StringComparison.Ordinal));
            }
        }
        catch (Exception exception)
        {
            outcome.Error = exception.GetType().Name;
            outcome.Message = exception.Message;
        }
        return outcome;
    }

    /// <summary>
    /// The pin's shipped RegionServerDefaults.ini, embedded at build time
    /// (NpcOracle.csproj), so the shipped-master variant runs the real file.
    /// </summary>
    static string ShippedMaster()
    {
        Assembly assembly = Assembly.GetExecutingAssembly();
        string name = Array.Find(
            assembly.GetManifestResourceNames(),
            candidate => candidate.EndsWith("RegionServerDefaults.ini", StringComparison.Ordinal));
        if (name == null)
            return null;
        using Stream stream = assembly.GetManifestResourceStream(name);
        using var reader = new StreamReader(stream, Encoding.UTF8);
        return reader.ReadToEnd();
    }

    public static string Escape(string text)
    {
        if (text == null)
            return "";
        var builder = new StringBuilder(text.Length);
        foreach (char ch in text)
        {
            switch (ch)
            {
                case '\\': builder.Append("\\\\"); break;
                case '\n': builder.Append("\\n"); break;
                case '\r': builder.Append("\\r"); break;
                case '\t': builder.Append("\\t"); break;
                default: builder.Append(ch); break;
            }
        }
        return builder.ToString();
    }
}