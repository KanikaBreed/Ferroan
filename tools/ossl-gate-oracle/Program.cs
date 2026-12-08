// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The OSSL gate oracle (P4.16). It runs the pinned Phlox.ScriptEngine
// OsslGate.cs - compiled from the task-owned checkout named by FerroanRef,
// not copied - over a matrix of [OSSL] configurations and scene facts, and
// records what the pin decides: the master switch, the threat maximum, and
// the reason or thrown text for each call. The scene graph the gate reads is
// the stub set in Stubs.cs; the gate's own decision code is the pin's.
//
// Two files are written:
//
//   cases.txt    synthetic configurations, one case per block, with the
//                gate's answers and the warnings it logged.
//   shipped.txt  the shipped config-include/osslDefaultEnable.ini (embedded
//                at build time, expanded with the pin's Nini) under an empty
//                scene - the row's stub, where no role token is granted.
//
// digest.txt is SHA-256 of cases.txt and shipped.txt joined.
//
// The threat level of a call is recorded as the enum word; the gate's own
// OSFunctionThreatLevel word is separate and is reported through the maximum
// it resolves to (the pin's switch has no "Nuisance" case).

using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using InWorldz.Phlox.VM;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.ScriptEngine.Shared.Api.Interfaces;
using Phlox.ScriptEngine;

namespace Ferroan.OsslGateOracle;

internal static class Program
{
    private const string HostId = "00000000-0000-0000-0000-000000000001";
    private const string OtherId = "00000000-0000-0000-0000-000000000002";
    private const string CreatorId = "00000000-0000-0000-0000-00000000000c";
    private const string GroupId = "00000000-0000-0000-0000-00000000000a";
    private const string ZeroId = "00000000-0000-0000-0000-000000000000";

    private static int Main(string[] args)
    {
        if (args.Length != 4 || (args[0] != "generate" && args[0] != "verify") || args[2] != "--revision")
        {
            Console.Error.WriteLine("usage: OsslGateOracle generate|verify <directory> --revision <sha>");
            return 2;
        }
        string action = args[0];
        string directory = Path.GetFullPath(args[1]);
        string revision = args[3];
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;

        string casesText;
        string shippedText;
        try
        {
            casesText = RenderCases();
            shippedText = RenderShipped(revision);
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("ossl-gate oracle: " + e);
            return 1;
        }

        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        byte[] caseBytes = utf8.GetBytes(casesText);
        byte[] shippedBytes = utf8.GetBytes(shippedText);
        string digest = Hex(SHA256.HashData(caseBytes.Concat(shippedBytes).ToArray())) + "\n";
        var files = new (string Name, byte[] Bytes)[]
        {
            ("cases.txt", caseBytes),
            ("shipped.txt", shippedBytes),
            ("digest.txt", utf8.GetBytes(digest)),
        };

        if (action == "generate")
        {
            Directory.CreateDirectory(directory);
            foreach (var (name, bytes) in files)
                File.WriteAllBytes(Path.Combine(directory, name), bytes);
            Console.WriteLine($"ossl-gate oracle: wrote {directory} ({digest.Trim()})");
            return 0;
        }

        int failures = 0;
        foreach (var (name, bytes) in files)
        {
            if (!SameBytes(Path.Combine(directory, name), bytes))
            {
                Console.Error.WriteLine($"ossl-gate oracle: {name} differs from this run");
                failures++;
            }
        }
        if (failures != 0)
            return 1;
        Console.WriteLine($"ossl-gate oracle: {directory} matches ({digest.Trim()})");
        return 0;
    }

    // ── The case matrix ──────────────────────────────────────────────────────

    private sealed class Call
    {
        public string Kind; // "master", "test", "check"
        public string Level; // threat word for test/check
        public string Function;

        public Call(string kind, string level = null, string function = null)
        {
            Kind = kind;
            Level = level;
            Function = function;
        }
    }

    private sealed class Case
    {
        public string Id;
        public string Ini;
        public string HostOwner = HostId;
        public string[] HostPosition = { "12.5", "40", "23" };
        public bool HasItem;
        public string ItemOwner, ItemCreator, ItemGroup;
        public uint ItemPerms;
        public bool HasLand;
        public string LandOwner, LandGroup;
        public string EstateOwner = ZeroId;
        public string[] EstateManagers = System.Array.Empty<string>();
        public string[] GridGods = System.Array.Empty<string>();
        public string[] Administrators = System.Array.Empty<string>();
        // uuid:state where state is d (deleted), g (god) or dg (deleted god)
        public string[] Presence = System.Array.Empty<string>();
        public bool ExpectConstructError;
        public List<Call> Calls = new();
    }

    private static string RenderCases()
    {
        var sb = new StringBuilder();
        sb.Append("# Ferroan OSSL gate oracle cases (P4.16). Generated by\n");
        sb.Append("# tools/ossl-gate-oracle from the pinned OsslGate.cs. Do not edit by hand.\n");
        sb.Append("# One block per case. `ini` is the configuration text with \\n, \\t and \\\\ escaped.\n");
        sb.Append("# `host` is the owner UUID and the three position words. `item`/`land` are either\n");
        sb.Append("# `none` or their fields. `estate`, `gridgods`, `admins` and `presence` are the scene\n");
        sb.Append("# facts the gate reads; `none` is empty. `gate` is the master switch and the threat\n");
        sb.Append("# maximum the pin resolved. Each `master`/`test`/`check` line is one call and its\n");
        sb.Append("# answer: `ok`, or `denied` and the escaped reason or thrown text. `warn` lines are\n");
        sb.Append("# the parse warnings the pin logged, escaped. `construct-error` marks a configuration\n");
        sb.Append("# the pin's constructor rejects.\n");
        foreach (Case c in BuildCases())
            sb.Append(RunCase(c));
        return sb.ToString();
    }

    private static string RenderCase(Case c)
    {
        var sb = new StringBuilder();
        sb.Append("case ").Append(c.Id).Append('\n');
        sb.Append("ini ").Append(Escape(c.Ini)).Append('\n');
        sb.Append("host ").Append(c.HostOwner).Append(' ')
          .Append(string.Join(" ", c.HostPosition)).Append('\n');
        if (c.HasItem)
            sb.Append("item ").Append(c.ItemOwner).Append(' ').Append(c.ItemCreator).Append(' ')
              .Append(c.ItemGroup).Append(' ').Append(c.ItemPerms.ToString(CultureInfo.InvariantCulture)).Append('\n');
        else
            sb.Append("item none\n");
        if (c.HasLand)
            sb.Append("land ").Append(c.LandOwner).Append(' ').Append(c.LandGroup).Append('\n');
        else
            sb.Append("land none\n");
        sb.Append("estate ").Append(c.EstateOwner).Append(' ')
          .Append(c.EstateManagers.Length == 0 ? "none" : string.Join(",", c.EstateManagers)).Append('\n');
        sb.Append("gridgods ").Append(c.GridGods.Length == 0 ? "none" : string.Join(",", c.GridGods)).Append('\n');
        sb.Append("admins ").Append(c.Administrators.Length == 0 ? "none" : string.Join(",", c.Administrators)).Append('\n');
        sb.Append("presence ").Append(c.Presence.Length == 0 ? "none" : string.Join(",", c.Presence)).Append('\n');
        if (c.ExpectConstructError)
        {
            sb.Append("construct-error\n");
            sb.Append("end\n");
            return sb.ToString();
        }
        sb.Append("end\n");
        return sb.ToString();
    }

    private static IEnumerable<Case> BuildCases()
    {
        // No [OSSL] and no [InWorldz.Phlox]: the defaults, and the threat test.
        yield return ThreatDefaults();
        // An existing but empty [OSSL] wins over [InWorldz.Phlox] (TB160).
        yield return OssLEmptyWins();
        // No [OSSL]: [InWorldz.Phlox] is read, with the owner prefix.
        yield return EngineSection();
        // Section names are case-sensitive.
        yield return CaseSensitiveSection();
        // A garbage boolean is rejected by the constructor.
        yield return GarbageBoolean();
        // PermissionErrorToOwner is read by the same Nini GetBoolean, so a
        // value that is neither true nor false is rejected there too.
        yield return GarbageOwnerBoolean();
        // The OSFunctionThreatLevel words, including the missing Nuisance case.
        yield return ThreatWord("Low", "Low");
        yield return ThreatWord("VeryHigh", "VeryHigh");
        yield return ThreatWord("Nuisance", "VeryLow");
        yield return ThreatWord("bogus", "VeryLow");
        // true / false lines.
        yield return SimpleLine("allow-true", "Allow_osX = true\n", ThreatLevel.High, "osX");
        yield return SimpleLine("allow-false", "Allow_osX = false\n", ThreatLevel.VeryLow, "osX");
        yield return SimpleLine("allow-case-variant", "Allow_osX = TRUE\n", ThreatLevel.Severe, "osX");
        yield return SimpleLine("allow-junk-disables", "Allow_osX = yes\n", ThreatLevel.VeryLow, "osX");
        // A boolean Allow_ line is honoured and the Creators_ line is not parsed.
        yield return BoolBeatsCreators("allow-true-ignores-creators", "true");
        yield return BoolBeatsCreators("allow-false-ignores-creators", "false");
        // A boolean value with spaces around it: what the pin's Nini hands
        // to bool.TryParse and GetBoolean decides the answer.
        yield return PaddedAllowBoolean();
        yield return PaddedMasterBoolean();
        // A blank Allow_ line falls to the threat test.
        yield return BlankLineThreat();
        // Owner UUID grants read the host owner, not the item owner.
        yield return OwnerUuidHost();
        yield return OwnerUuidNotItemOwner();
        // A zero UUID in the owner list sets no flag.
        yield return SimpleLine("zero-uuid-owner", $"Allow_osX = {ZeroId}\n", ThreatLevel.VeryLow, "osX");
        // A mixed owner-and-token line.
        yield return MixedOwnerToken();
        // Every role token under an empty scene is refused with the pin's text.
        foreach (string token in new[]
                 {
                     "PARCEL_OWNER", "PARCEL_GROUP_MEMBER", "ESTATE_MANAGER",
                     "ESTATE_OWNER", "ACTIVE_GOD", "GOD", "GRID_GOD",
                 })
            yield return RoleTokenNoFacts(token);
        // The grant branches, with the matching scene fact.
        yield return ParcelOwnerGranted();
        yield return ParcelGroupMemberGranted();
        yield return ParcelGroupMemberNoItem();
        // The zero-group guard and the owner choice, with the facts that
        // decide them (OsslGate.cs 216, 222, 227).
        yield return ParcelGroupMemberZeroGroup();
        yield return ParcelOwnerItemNotHost();
        yield return ParcelOwnerHostNotItem();
        yield return EstateOwnerGranted();
        yield return EstateManagerGranted();
        yield return GridGodGranted();
        yield return GodGranted();
        yield return ActiveGodGranted();
        yield return ActiveGodDeleted();
        // The five role branches with an item present: the pin's ownerId is
        // the item owner (OsslGate.cs 216), so a fact naming the item owner
        // grants and a fact naming the host refuses.
        foreach (string token in new[]
                 {
                     "ESTATE_OWNER", "ESTATE_MANAGER", "GRID_GOD", "GOD", "ACTIVE_GOD",
                 })
        {
            yield return RoleTokenItem(token, true);
            yield return RoleTokenItem(token, false);
        }
        // Creator grants and the two prim-owner refusals.
        yield return CreatorsOk();
        yield return CreatorNotPrimOwner();
        yield return CreatorNotOwnerNoModify();
        yield return CreatorNotInList();
        yield return CreatorsNoItem();
        yield return CreatorsZeroAndJunk();
        // The owner prefix.
        yield return ErrorToOwner();
        // UUID parsing boundaries in an owner list.
        yield return UuidBoundaries();
        // A lower-case token is upper-cased before matching.
        yield return LowerCaseToken();
        // Empty comma entries are skipped.
        yield return EmptyCommaEntries();
    }

    private static Case ThreatDefaults() => new()
    {
        Id = "no-sections",
        Ini = "[Startup]\nPhysics = ubODE\n",
        Calls =
        {
            new("master"),
            new("test", "VeryLow", "osX"),
            new("test", "Low", "osX"),
            new("test", "Severe", "osX"),
        },
    };

    private static Case OssLEmptyWins() => new()
    {
        Id = "ossl-empty-wins",
        Ini = "[OSSL]\n[InWorldz.Phlox]\nAllowOSFunctions = false\n",
        Calls =
        {
            new("master"),
            new("test", "VeryLow", "osX"),
            new("test", "High", "osX"),
        },
    };

    private static Case EngineSection() => new()
    {
        Id = "engine-section",
        Ini = "[InWorldz.Phlox]\nAllowOSFunctions = false\nPermissionErrorToOwner = true\n",
        Calls =
        {
            new("master"),
            new("check", "VeryLow", "osX"),
        },
    };

    private static Case CaseSensitiveSection() => new()
    {
        Id = "case-sensitive-section",
        Ini = "[ossl]\nAllowOSFunctions = false\n",
        Calls = { new("master") },
    };

    private static Case GarbageBoolean() => new()
    {
        Id = "garbage-boolean",
        Ini = "[OSSL]\nAllowOSFunctions = yes\n",
        ExpectConstructError = true,
    };

    private static Case GarbageOwnerBoolean() => new()
    {
        Id = "garbage-owner-boolean",
        Ini = "[OSSL]\nPermissionErrorToOwner = 1\n",
        ExpectConstructError = true,
    };

    private static Case ThreatWord(string word, string expectedMax) => new()
    {
        Id = "threat-" + word,
        Ini = $"[OSSL]\nOSFunctionThreatLevel = {word}\n",
        Calls = { new("test", expectedMax, "osX") },
    };

    private static Case SimpleLine(string id, string allowLine, ThreatLevel level, string function) => new()
    {
        Id = id,
        Ini = "[OSSL]\n" + allowLine,
        Calls = { new("test", LevelWord(level), function) },
    };

    private static Case BoolBeatsCreators(string id, string value) => new()
    {
        Id = id,
        Ini = $"[OSSL]\nAllow_osX = {value}\nCreators_osX = {CreatorId}\n",
        HasItem = true,
        ItemOwner = CreatorId,
        ItemCreator = CreatorId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        Calls = { new("test", "Severe", "osX") },
    };

    // Spaces around a per-function boolean. The pin hands the parsed value
    // to bool.TryParse (OsslGate.cs 146), which does not trim; whether the
    // padding survives depends on the config parser, and this records the
    // pin's end-to-end answer through the real Nini.
    private static Case PaddedAllowBoolean() => new()
    {
        Id = "padded-allow-boolean",
        Ini = "[OSSL]\nAllow_osX =  true \n",
        Calls = { new("test", "VeryLow", "osX") },
    };

    // The same question for the master switch, which the pin reads through
    // Nini's GetBoolean (OsslGate.cs 94) rather than bool.TryParse.
    private static Case PaddedMasterBoolean() => new()
    {
        Id = "padded-master-boolean",
        Ini = "[OSSL]\nAllowOSFunctions = false \n",
        Calls = { new("master"), new("test", "VeryLow", "osX") },
    };

    private static Case BlankLineThreat() => new()
    {
        Id = "blank-line-threat",
        Ini = "[OSSL]\nAllow_osX =   \n",
        Calls =
        {
            new("test", "VeryLow", "osX"),
            new("test", "High", "osX"),
        },
    };

    private static Case OwnerUuidHost() => new()
    {
        Id = "owner-uuid-host",
        Ini = $"[OSSL]\nAllow_osX = {HostId}\n",
        HostOwner = HostId,
        Calls =
        {
            new("test", "VeryLow", "osX"),
        },
    };

    private static Case OwnerUuidNotItemOwner() => new()
    {
        Id = "owner-uuid-not-item-owner",
        // The list names the item owner, but the grant reads the host owner.
        Ini = $"[OSSL]\nAllow_osX = {OtherId}\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = OtherId,
        ItemCreator = OtherId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case MixedOwnerToken() => new()
    {
        Id = "mixed-owner-token",
        Ini = $"[OSSL]\nAllow_osX = {HostId},PARCEL_OWNER\n",
        HostOwner = HostId,
        Calls =
        {
            new("test", "VeryLow", "osX"),
        },
    };

    private static Case RoleTokenNoFacts(string token) => new()
    {
        Id = "role-" + token.ToLowerInvariant(),
        Ini = $"[OSSL]\nAllow_osX = {token}\n",
        HostOwner = HostId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case ParcelOwnerGranted() => new()
    {
        Id = "parcel-owner-granted",
        Ini = "[OSSL]\nAllow_osX = PARCEL_OWNER\n",
        HostOwner = HostId,
        HasLand = true,
        LandOwner = HostId,
        LandGroup = ZeroId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case ParcelGroupMemberGranted() => new()
    {
        Id = "parcel-group-member-granted",
        Ini = "[OSSL]\nAllow_osX = PARCEL_GROUP_MEMBER\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = HostId,
        ItemCreator = HostId,
        ItemGroup = GroupId,
        ItemPerms = 0,
        HasLand = true,
        LandOwner = HostId,
        LandGroup = GroupId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case ParcelGroupMemberNoItem() => new()
    {
        Id = "parcel-group-member-no-item",
        Ini = "[OSSL]\nAllow_osX = PARCEL_GROUP_MEMBER\n",
        HostOwner = HostId,
        HasLand = true,
        LandOwner = HostId,
        LandGroup = GroupId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    // A matching zero group is still refused: the pin tests
    // !GroupID.IsZero() after the equality (OsslGate.cs 227).
    private static Case ParcelGroupMemberZeroGroup() => new()
    {
        Id = "parcel-group-member-zero-group",
        Ini = "[OSSL]\nAllow_osX = PARCEL_GROUP_MEMBER\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = HostId,
        ItemCreator = HostId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        HasLand = true,
        LandOwner = HostId,
        LandGroup = ZeroId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    // PARCEL_OWNER reads the item owner when an item exists (OsslGate.cs
    // 216, 222): the land belongs to the host owner and the item to someone
    // else, so the call is refused.
    private static Case ParcelOwnerItemNotHost() => new()
    {
        Id = "parcel-owner-item-not-host",
        Ini = "[OSSL]\nAllow_osX = PARCEL_OWNER\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = OtherId,
        ItemCreator = OtherId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        HasLand = true,
        LandOwner = HostId,
        LandGroup = ZeroId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    // The same choice the other way: the land belongs to the item owner and
    // the host is someone else, so the item owner matches and the call is
    // allowed.
    private static Case ParcelOwnerHostNotItem() => new()
    {
        Id = "parcel-owner-host-not-item",
        Ini = "[OSSL]\nAllow_osX = PARCEL_OWNER\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = OtherId,
        ItemCreator = OtherId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        HasLand = true,
        LandOwner = OtherId,
        LandGroup = ZeroId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case EstateOwnerGranted() => new()
    {
        Id = "estate-owner-granted",
        Ini = "[OSSL]\nAllow_osX = ESTATE_OWNER\n",
        HostOwner = HostId,
        EstateOwner = HostId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case EstateManagerGranted() => new()
    {
        Id = "estate-manager-granted",
        Ini = "[OSSL]\nAllow_osX = ESTATE_MANAGER\n",
        HostOwner = HostId,
        EstateManagers = new[] { HostId },
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case GridGodGranted() => new()
    {
        Id = "grid-god-granted",
        Ini = "[OSSL]\nAllow_osX = GRID_GOD\n",
        HostOwner = HostId,
        GridGods = new[] { HostId },
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case GodGranted() => new()
    {
        Id = "god-granted",
        Ini = "[OSSL]\nAllow_osX = GOD\n",
        HostOwner = HostId,
        Administrators = new[] { HostId },
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case ActiveGodGranted() => new()
    {
        Id = "active-god-granted",
        Ini = "[OSSL]\nAllow_osX = ACTIVE_GOD\n",
        HostOwner = HostId,
        Presence = new[] { HostId + ":g" },
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case ActiveGodDeleted() => new()
    {
        Id = "active-god-deleted",
        Ini = "[OSSL]\nAllow_osX = ACTIVE_GOD\n",
        HostOwner = HostId,
        // A deleted presence is not an active god.
        Presence = new[] { HostId + ":d" },
        Calls = { new("test", "VeryLow", "osX") },
    };

    // One role branch with an item owned by someone else: the grant case
    // names the item owner in the world fact and the pin allows; the refusal
    // case names the host and the pin refuses, because the branch's subject
    // is `item?.OwnerID ?? host.OwnerID` (OsslGate.cs 216) and the item
    // exists. A branch that read the host owner answers the opposite in each
    // case, and the grant case also separates the pin from an
    // implementation that grants when the fact matches either owner.
    private static Case RoleTokenItem(string token, bool factNamesItemOwner) => new()
    {
        Id = token.ToLowerInvariant().Replace('_', '-')
            + (factNamesItemOwner ? "-grants-the-item-owner" : "-refuses-the-host-owner"),
        Ini = $"[OSSL]\nAllow_osX = {token}\n",
        HostOwner = HostId,
        HasItem = true,
        // The item belongs to someone else: the subject is the item owner.
        ItemOwner = OtherId,
        ItemCreator = CreatorId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        EstateOwner = token == "ESTATE_OWNER" ? (factNamesItemOwner ? OtherId : HostId) : ZeroId,
        EstateManagers = token == "ESTATE_MANAGER"
            ? new[] { factNamesItemOwner ? OtherId : HostId }
            : Array.Empty<string>(),
        GridGods = token == "GRID_GOD"
            ? new[] { factNamesItemOwner ? OtherId : HostId }
            : Array.Empty<string>(),
        Administrators = token == "GOD"
            ? new[] { factNamesItemOwner ? OtherId : HostId }
            : Array.Empty<string>(),
        Presence = token == "ACTIVE_GOD"
            ? new[] { (factNamesItemOwner ? OtherId : HostId) + ":g" }
            : Array.Empty<string>(),
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case CreatorsOk() => new()
    {
        Id = "creators-ok",
        Ini = $"[OSSL]\nCreators_osX = {CreatorId}\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = CreatorId,
        ItemCreator = CreatorId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case CreatorNotPrimOwner() => new()
    {
        Id = "creator-not-prim-owner",
        Ini = $"[OSSL]\nCreators_osX = {CreatorId}\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = OtherId,
        ItemCreator = CreatorId,
        ItemGroup = ZeroId,
        // The Modify bit (1 << 14) with a creator that is not the owner.
        ItemPerms = 1 << 14,
        Calls = { new("test", "VeryLow", "osX") },
    };

    // The Modify conjunct on its own: the creator is not the prim owner, but
    // holds no Modify bit, so the second refusal does not fire and the call
    // is allowed (OsslGate.cs 244). Deleting the permission-bit conjunct from
    // the port would refuse this case; allowing it unconditionally would not
    // change `creator-not-prim-owner`, so both are recorded.
    private static Case CreatorNotOwnerNoModify() => new()
    {
        Id = "creator-not-owner-no-modify",
        Ini = $"[OSSL]\nCreators_osX = {CreatorId}\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = OtherId,
        ItemCreator = CreatorId,
        ItemGroup = ZeroId,
        // No permission bits at all: the owner is someone else, Modify is clear.
        ItemPerms = 0,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case CreatorNotInList() => new()
    {
        Id = "creator-not-in-list",
        Ini = $"[OSSL]\nCreators_osX = {CreatorId}\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = HostId,
        ItemCreator = HostId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case CreatorsNoItem() => new()
    {
        Id = "creators-no-item",
        Ini = $"[OSSL]\nCreators_osX = {CreatorId}\n",
        HostOwner = HostId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case CreatorsZeroAndJunk() => new()
    {
        Id = "creators-zero-and-junk",
        // The zero UUID is skipped without an error; the junk logs one and
        // sets no flag, but the valid creator still grants.
        Ini = $"[OSSL]\nCreators_osX = {ZeroId},junk,{CreatorId}\n",
        HostOwner = HostId,
        HasItem = true,
        ItemOwner = CreatorId,
        ItemCreator = CreatorId,
        ItemGroup = ZeroId,
        ItemPerms = 0,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case ErrorToOwner() => new()
    {
        Id = "error-to-owner",
        Ini = "[OSSL]\nAllow_osX = false\nPermissionErrorToOwner = true\n",
        HostOwner = HostId,
        Calls =
        {
            new("check", "VeryLow", "osX"),
        },
    };

    private static Case UuidBoundaries() => new()
    {
        Id = "uuid-boundaries",
        // Each owner list is one boundary string. The ones the pin's
        // UUID.TryParse rejects log a parse error and set no owner flag, so
        // the line disables; the ones it accepts grant the host owner only
        // when they resolve to it. None of these resolve to the host owner,
        // so every one is either "disabled" (rejected or zero) or the plain
        // refusal (a different valid UUID).
        Ini =
            "[OSSL]\n"
            + $"Allow_osShort = 11f8aa9c-b071-4242-836b-13b7abe0d48\n"
            + $"Allow_osBrace = {{11f8aa9c-b071-4242-836b-13b7abe0d489}}\n"
            + $"Allow_osUrn = urn:uuid:11f8aa9c-b071-4242-836b-13b7abe0d489\n"
            + $"Allow_osInner = 11f8aa9c b071 4242 836b 13b7abe0d489\n"
            + $"Allow_osLong = 11f8aa9cb0714242836b13b7abe0d489x\n"
            + $"Allow_osNonHex = 11f8aa9cb0714242836b13b7abe0d48z\n"
            + $"Allow_osOther = 11f8aa9c-b071-4242-836b-13b7abe0d489\n"
            // The bare 32-hex-digit form and a dashed value with a trailing
            // space: the two shapes `parse_openmetaverse_uuid` accepts that
            // the cases above never send through the pin's UUID.TryParse.
            + $"Allow_osBare32 = 11f8aa9cb0714242836b13b7abe0d489\n"
            + $"Allow_osTrailSpace = 11f8aa9c-b071-4242-836b-13b7abe0d489 \n",
        HostOwner = HostId,
        Calls =
        {
            new("test", "VeryLow", "osShort"),
            new("test", "VeryLow", "osBrace"),
            new("test", "VeryLow", "osUrn"),
            new("test", "VeryLow", "osInner"),
            new("test", "VeryLow", "osLong"),
            new("test", "VeryLow", "osNonHex"),
            new("test", "VeryLow", "osOther"),
            new("test", "VeryLow", "osBare32"),
            new("test", "VeryLow", "osTrailSpace"),
        },
    };

    private static Case LowerCaseToken() => new()
    {
        Id = "lower-case-token",
        Ini = "[OSSL]\nAllow_osX = parcel_owner\n",
        HostOwner = HostId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static Case EmptyCommaEntries() => new()
    {
        Id = "empty-comma-entries",
        Ini = $"[OSSL]\nAllow_osX = ,,{HostId},,\n",
        HostOwner = HostId,
        Calls = { new("test", "VeryLow", "osX") },
    };

    private static string LevelWord(ThreatLevel level) => level.ToString();

    // ── Running one case ─────────────────────────────────────────────────────

    private static string RunCase(Case c)
    {
        LoggerProvider.Warnings.Clear();
        var source = new IniConfigSource(new StringReader(c.Ini));
        OsslGate gate;
        try
        {
            gate = new OsslGate(source);
        }
        catch (ArgumentException)
        {
            // Nini's GetBoolean raises on a value that is not true or false.
            return RenderCaseWithAnswers(c, null);
        }

        var world = BuildWorld(c);
        var host = new SceneObjectPart
        {
            OwnerID = UUID.Parse(c.HostOwner),
            AbsolutePosition = new Vector3(
                float.Parse(c.HostPosition[0], CultureInfo.InvariantCulture),
                float.Parse(c.HostPosition[1], CultureInfo.InvariantCulture),
                float.Parse(c.HostPosition[2], CultureInfo.InvariantCulture)),
        };
        TaskInventoryItem item = null;
        if (c.HasItem)
        {
            item = new TaskInventoryItem
            {
                OwnerID = UUID.Parse(c.ItemOwner),
                CreatorID = UUID.Parse(c.ItemCreator),
                GroupID = UUID.Parse(c.ItemGroup),
                CurrentPermissions = c.ItemPerms,
            };
        }

        var answers = new List<string>();
        answers.Add("gate " + (gate.Enabled ? "true" : "false") + " " + gate.MaxThreatLevel);
        foreach (Call call in c.Calls)
        {
            switch (call.Kind)
            {
                case "master":
                    answers.Add("master " + RunMaster(gate));
                    break;
                case "test":
                    answers.Add("test " + call.Level + " " + call.Function + " " +
                                RunTest(gate, call, world, host, item));
                    break;
                case "check":
                    answers.Add("check " + call.Level + " " + call.Function + " " +
                                RunCheck(gate, call, world, host, item));
                    break;
            }
        }
        foreach (string warning in LoggerProvider.Warnings)
            answers.Add("warn " + Escape(warning));
        return RenderCaseWithAnswers(c, answers);
    }

    private static string RenderCaseWithAnswers(Case c, List<string> answers)
    {
        string head = RenderCase(c);
        if (answers == null)
            return head;
        // RenderCase already wrote `end`; splice the answers before it.
        int end = head.LastIndexOf("end\n", StringComparison.Ordinal);
        return head[..end] + string.Join("\n", answers) + "\nend\n";
    }

    private static Scene BuildWorld(Case c)
    {
        var world = new Scene();
        // Land channel.
        if (c.HasLand)
        {
            var landData = new LandData
            {
                OwnerID = UUID.Parse(c.LandOwner),
                GroupID = UUID.Parse(c.LandGroup),
            };
            world.LandChannel = new StubChannel(new StubLandObject(landData));
        }
        else
        {
            world.LandChannel = new StubChannel(null);
        }
        // Estate.
        world.RegionInfo.EstateSettings.EstateOwner = UUID.Parse(c.EstateOwner);
        foreach (string manager in c.EstateManagers)
            world.RegionInfo.EstateSettings.EstateManagers.Add(UUID.Parse(manager));
        // Gods.
        foreach (string god in c.GridGods)
            world.Permissions.GridGods.Add(UUID.Parse(god));
        foreach (string admin in c.Administrators)
            world.Permissions.Administrators.Add(UUID.Parse(admin));
        // Presence.
        foreach (string entry in c.Presence)
        {
            int colon = entry.IndexOf(':');
            UUID id = UUID.Parse(entry[..colon]);
            string state = entry[(colon + 1)..];
            world.SetPresence(id, new ScenePresence
            {
                IsDeleted = state.Contains('d'),
                IsGod = state.Contains('g'),
            });
        }
        return world;
    }

    private sealed class StubChannel : OpenSim.Region.Framework.Interfaces.ILandChannel
    {
        private readonly ILandObject m_land;

        public StubChannel(ILandObject land) => m_land = land;

        public ILandObject GetLandObject(Vector3 position) => m_land;
    }

    private static string RunMaster(OsslGate gate)
    {
        try
        {
            gate.Check();
            return "ok";
        }
        catch (VMException e)
        {
            return "denied " + Escape(e.Message);
        }
    }

    private static string RunTest(OsslGate gate, Call call, Scene world, SceneObjectPart host, TaskInventoryItem item)
    {
        string reason = gate.Test(Enum.Parse<ThreatLevel>(call.Level, true), call.Function, world, host, item);
        return string.IsNullOrEmpty(reason) ? "ok" : "denied " + Escape(reason);
    }

    private static string RunCheck(OsslGate gate, Call call, Scene world, SceneObjectPart host, TaskInventoryItem item)
    {
        try
        {
            gate.Check(Enum.Parse<ThreatLevel>(call.Level, true), call.Function, world, host, item);
            return "ok";
        }
        catch (VMException e)
        {
            return "denied " + Escape(e.Message);
        }
    }

    // ── The shipped configuration ────────────────────────────────────────────

    private static string RenderShipped(string revision)
    {
        // The shipped include is embedded at build time (OsslGateOracle.csproj)
        // so the oracle reads the real file without a runtime path.
        string ini = ReadEmbedded("osslDefaultEnable.ini");
        var source = new IniConfigSource(new StringReader(ini));
        source.ExpandKeyValues();
        source.ReplaceKeyValues();
        LoggerProvider.Warnings.Clear();
        var gate = new OsslGate(source);
        // The row's stub: an empty scene grants no role token.
        var world = new Scene { LandChannel = new StubChannel(null) };
        var host = new SceneObjectPart { OwnerID = UUID.Parse(HostId), AbsolutePosition = new Vector3(12.5f, 40f, 23f) };

        var sb = new StringBuilder();
        sb.Append("# Ferroan OSSL gate oracle: the shipped config-include/osslDefaultEnable.ini\n");
        sb.Append("# (P4.16), expanded with the pin's Nini and read by the pinned OsslGate.cs at\n");
        sb.Append("# revision ").Append(revision).Append(". Generated; do not edit by hand.\n");
        sb.Append("# The scene is empty, so the row's stub grants no role token. Each line is one\n");
        sb.Append("# call: `master`, or `test`/`check` with the threat word and the function, then\n");
        sb.Append("# `ok` or `denied` and the escaped reason or thrown text.\n");
        sb.Append("pin ").Append(revision).Append('\n');
        sb.Append("gate ").Append(gate.Enabled ? "true" : "false").Append(' ').Append(gate.MaxThreatLevel).Append('\n');
        sb.Append("master ").Append(RunMaster(gate)).Append('\n');
        string[] shipped =
        {
            "osGetGridName", "osRegexIsMatch", "osAvatarPlayAnimation", "osConsoleCommand",
            "osDie", "osWindVolumeCreate", "osGetGridHomeURI", "osGetAgents", "osSetSunParam",
        };
        ThreatLevel[] levels =
        {
            ThreatLevel.VeryLow, ThreatLevel.Severe, ThreatLevel.VeryLow, ThreatLevel.Severe,
            ThreatLevel.Moderate, ThreatLevel.High, ThreatLevel.Moderate, ThreatLevel.VeryLow,
            ThreatLevel.Moderate,
        };
        for (int i = 0; i < shipped.Length; i++)
        {
            string reason = gate.Test(levels[i], shipped[i], world, host, null);
            sb.Append("test ").Append(levels[i]).Append(' ').Append(shipped[i]).Append(' ')
              .Append(string.IsNullOrEmpty(reason) ? "ok" : "denied " + Escape(reason)).Append('\n');
        }
        foreach (string warning in LoggerProvider.Warnings)
            sb.Append("warn ").Append(Escape(warning)).Append('\n');
        return sb.ToString();
    }

    private static string ReadEmbedded(string name)
    {
        Assembly assembly = Assembly.GetExecutingAssembly();
        foreach (string resource in assembly.GetManifestResourceNames())
        {
            if (resource.EndsWith(name, StringComparison.OrdinalIgnoreCase))
            {
                using Stream stream = assembly.GetManifestResourceStream(resource);
                using var reader = new StreamReader(stream, Encoding.UTF8);
                return reader.ReadToEnd();
            }
        }
        throw new InvalidOperationException("embedded resource " + name + " not found");
    }

    // ── Shared helpers ─────────────────────────────────────────────────────--

    private static string Escape(string text)
    {
        if (text == null)
            return "";
        var sb = new StringBuilder(text.Length);
        foreach (char ch in text)
        {
            switch (ch)
            {
                case '\\': sb.Append("\\\\"); break;
                case '\n': sb.Append("\\n"); break;
                case '\r': sb.Append("\\r"); break;
                case '\t': sb.Append("\\t"); break;
                default: sb.Append(ch); break;
            }
        }
        return sb.ToString();
    }

    private static string Hex(byte[] bytes)
    {
        var sb = new StringBuilder(bytes.Length * 2);
        foreach (byte b in bytes)
            sb.Append(b.ToString("x2"));
        return sb.ToString();
    }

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
                if (n == 0)
                    break;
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
}