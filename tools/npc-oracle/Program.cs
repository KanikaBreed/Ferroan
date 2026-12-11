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
// negative value" evidence rather than a reading of five lines. A create it
// admits is not ported: the move, sit and chat paths are P5.41 to P5.44.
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
        string text = Render(revision);
        string scratch = directory + ".partial";
        if (Directory.Exists(scratch))
            Directory.Delete(scratch, true);
        Directory.CreateDirectory(scratch);
        WriteAll(scratch, text);
        Publish(scratch, directory);
        Directory.Delete(scratch, true);
        Console.WriteLine("generate: " + Variants().Count + " NPC configuration variants");
    }

    static void Verify(string directory, string revision)
    {
        string expected = ReadAll(directory);
        string actual = Render(revision);
        if (expected != actual)
        {
            // Name the first differing line so a drift is findable.
            string[] left = expected.Split('\n');
            string[] right = actual.Split('\n');
            for (int index = 0; index < Math.Min(left.Length, right.Length); index++)
            {
                if (left[index] != right[index])
                {
                    throw new InvalidOperationException(
                        $"{ConfigFile} line {index + 1} differs\ncommitted: {left[index]}\nrecorded:  {right[index]}");
                }
            }
            throw new InvalidOperationException($"{ConfigFile} length differs");
        }
        string digest = File.ReadAllText(Path.Combine(directory, DigestFile));
        if (digest != Sha256Line(actual))
            throw new InvalidOperationException($"{DigestFile} does not match {ConfigFile}");
        Console.WriteLine("verify: " + Variants().Count + " NPC configuration variants match the pin");
    }

    static void WriteAll(string directory, string text)
    {
        File.WriteAllText(Path.Combine(directory, ConfigFile), text);
        File.WriteAllText(Path.Combine(directory, DigestFile), Sha256Line(text));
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

    static void Publish(string scratch, string directory)
    {
        Directory.CreateDirectory(directory);
        foreach (string name in new[] { ConfigFile, DigestFile })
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
                // cannot be one, because the stub avatar draws none and the real
                // constructor draws a random id the pin never repeats.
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