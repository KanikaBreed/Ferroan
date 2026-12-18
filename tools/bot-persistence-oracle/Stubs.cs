// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Test doubles for the world the pinned BotPersistenceManager.cs reads. They
// are not a reimplementation of the manager: BotPersistenceManager.cs (compiled
// from the pin beside this file, see BotPersistenceOracle.csproj) holds every
// decision the oracle records — the eight BotPersistError constants (33-43), the
// [BotPersistence] section lookup and the nine config reads (121-152), the
// CREATE TABLE and the three CREATE INDEX statements (186-221), the capacity
// ladder (599-647), the TTL arithmetic (288-292) and the appearance serialisation
// (294-310, 353-354). These types only supply the world those lines reach
// through, at the pin's own shape and namespace, so the pinned file compiles
// against them unchanged.
//
// What is NOT doubled, because the pin already ships it or a cached package does:
//   - OpenSim.VersionInfo is doubled here and nothing else; the pin's own
//     VersionInfo.cs reads Nerdbank.GitVersioning's `ThisAssembly` generated
//     fields (VersionInfo.cs 35-37) and this project runs no version generator.
//     EntityTransferContext.cs, its only consumer in this recording, IS the pin's.
//   - ParcelFlags, DllmapConfigHelper, RegisterAssembly, UUID, Vector3,
//     Quaternion, OSDMap, OSD and OSDParser all come from UtopiaSkye.OpenMetaverse
//     / .Types / .StructuredData 1.2.9. ParcelFlags in particular is NOT defined
//     anywhere under the pin's Source/ — grep for `enum ParcelFlags` over the
//     whole Pin10 checkout returns nothing — it is OpenMetaverse's, and
//     BotPersistenceManager.cs 582 and 587 cast it. This oracle reads the two
//     bit values out of that assembly rather than transcribing them.
//   - DllmapConfigHelper.RegisterAssembly, called at BotPersistenceManager.cs
//     171 before the connection opens, is likewise not in the pin's Source/; it
//     lives in OpenMetaverse.dll from UtopiaSkye.OpenMetaverse 1.2.9, so it is
//     the package's real code and not a double.
//   - SQLiteConnection, the WAL pragma, the CREATE TABLE, the INSERT, the three
//     capacity COUNTs and every reader are the real System.Data.SQLite 2.0.4 over
//     the real native engine, writing a real database file on disk.
//
// LandData, ILandObject, ILandChannel, Scene, ScenePresence, RegionInfo,
// EstateSettings, AvatarAppearance, SceneObjectPart, IClientAPI, INPCModule and
// BotManager are doubled: each carries only the member the pinned file names,
// and the members it never reaches are noted at the type. BotManager is doubled
// rather than compiled because the real one (BotManager.cs, 1700+ lines) pulls
// in the NPC module, the outfit store and the scene's rez path, none of which
// this row's evidence needs; the five members below are the whole of what
// BotPersistenceManager.cs calls on it (263, 313, 1096, 1128, 1268).

using System;
using System.Collections.Generic;
using Microsoft.Extensions.Logging;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Region.Framework.Scenes;

// --- OpenSim -----------------------------------------------------------------

namespace OpenSim
{
    /// <summary>
    /// The two version floats <c>EntityTransferContext</c>'s constructor reads
    /// (EntityTransferContext.cs 34-35). Source/OpenSim.Framework/VersionInfo.cs.
    /// Both are 0.8f at Pin10; the pin's own class is not compiled because its
    /// three <c>const string</c> members are Nerdbank.GitVersioning's
    /// <c>ThisAssembly</c> fields, which no target in this project generates.
    /// </summary>
    public static class VersionInfo
    {
        public static readonly float SimulationServiceVersionAcceptedMax = 0.8f;
        public static readonly float SimulationServiceVersionSupportedMax = 0.8f;
    }
}

// --- OpenSim.Framework -------------------------------------------------------

namespace OpenSim.Framework
{
    /// <summary>
    /// The ambient logger factory the manager's static field calls
    /// (BotPersistenceManager.cs 82). Source/OpenSim.Framework/LoggerProvider.cs.
    /// The real one defers to a factory registered at startup; this one hands
    /// back a logger that records, because the row's evidence includes which of
    /// the manager's log lines ran: the missing-section line at 125, the
    /// "Disabled in config." line at 132 and the serialisation warning at
    /// 307-308.
    /// </summary>
    public static class LoggerProvider
    {
        private static readonly List<string> s_messages = new();

        public static void Clear() => s_messages.Clear();

        public static IReadOnlyList<string> Messages() => s_messages.AsReadOnly();

        public static ILogger CreateLogger(Type type) => new CapturingLogger();

        internal static void Record(string entry) => s_messages.Add(entry);
    }

    /// <summary>
    /// An ILogger that records every call as "<level> <message>".
    /// <see cref="IsEnabled"/> answers true unconditionally: whether a level is
    /// on is not this row's evidence, and a false here would let an extension
    /// method skip the record and turn a logged line into a silent one.
    /// </summary>
    public sealed class CapturingLogger : ILogger
    {
        public IDisposable BeginScope<TState>(TState state) => null;

        public bool IsEnabled(LogLevel logLevel) => true;

        public void Log<TState>(
            LogLevel logLevel,
            EventId eventId,
            TState state,
            Exception exception,
            Func<TState, Exception, string> formatter)
        {
            LoggerProvider.Record(LevelName(logLevel) + " " + formatter(state, exception));
        }

        private static string LevelName(LogLevel level) => level switch
        {
            LogLevel.Trace => "trace",
            LogLevel.Debug => "debug",
            LogLevel.Information => "information",
            LogLevel.Warning => "warning",
            LogLevel.Error => "error",
            LogLevel.Critical => "critical",
            _ => "none",
        };
    }

    /// <summary>
    /// The region info the manager reads (152, 159-160, 280, 601, 782, 846, 892,
    /// 911, 1003, 1009, 1056, 1214, 1232, 1290): RegionID for the per-region
    /// database name and for every capacity and cleanup query, RegionName for
    /// the log lines, and EstateSettings for the respawn ban test at 1035.
    /// Source/OpenSim.Framework/RegionInfo.cs.
    /// </summary>
    public class RegionInfo
    {
        public UUID RegionID = UUID.Zero;
        public string RegionName { get; set; } = "";
        public EstateSettings EstateSettings { get; set; } = new EstateSettings();
    }

    /// <summary>
    /// The estate the respawn validator asks about the owner (1035).
    /// Source/OpenSim.Framework/EstateSettings.cs 386.
    /// <c>LoadPersistentBots</c> is not run by this recording, so no scenario
    /// reaches the ban test; the double answers false and records nothing.
    /// </summary>
    public class EstateSettings
    {
        public bool Banned { get; set; }

        public bool IsBanned(UUID avatarID) => Banned;
    }

    /// <summary>
    /// The avatar look the manager packs into <c>appearance_data</c> (296-303,
    /// 717-719, 1081-1082). Source/OpenSim.Framework/AvatarAppearance.cs: the
    /// pin's <c>Pack</c> returns an <c>OSDMap</c> (781) and <c>Unpack</c> takes
    /// one (939). The real pack walks twenty-odd appearance fields — shape, skin,
    /// hair, eyes, attachments, the path layer — none of which this row's
    /// evidence turns on and none of which the manager reads beyond handing the
    /// map to <c>OSDParser.SerializeLLSDXmlString</c>.
    /// <para>
    /// The double therefore carries one field of its own, <see cref="Marker"/>,
    /// which <see cref="Pack"/> writes into the map under the key
    /// <c>Q632Marker</c>. That is what lets the appearance-data scenario show the
    /// stored bytes are the bot's own look: two bots pack two different markers
    /// and a third presence carries the owner's, so a stored owner's look or an
    /// empty map would not match. <see cref="ThrowOnPack"/> makes <c>Pack</c>
    /// throw, which is the only way to reach the catch at 305-309.
    /// </para>
    /// </summary>
    public class AvatarAppearance
    {
        /// <summary>The marker word this look carries; empty by default.</summary>
        public string Marker { get; set; } = "";

        /// <summary>When set, <see cref="Pack"/> throws instead of returning.</summary>
        public bool ThrowOnPack { get; set; }

        /// <summary>The map the last <see cref="Unpack"/> was handed, if any.</summary>
        public OSDMap LastUnpacked { get; private set; }

        public OSDMap Pack(EntityTransferContext ctx)
        {
            if (ThrowOnPack)
                throw new InvalidOperationException("Q632 probe: this look refuses to pack");

            OSDMap map = new OSDMap();
            if (ctx != null)
            {
                map["InboundVersion"] = OSD.FromReal(ctx.InboundVersion);
                map["OutboundVersion"] = OSD.FromReal(ctx.OutboundVersion);
                map["WearablesCount"] = OSD.FromInteger(ctx.WearablesCount);
            }
            map["Q632Marker"] = OSD.FromString(Marker ?? "");
            return map;
        }

        public void Unpack(OSDMap data) => LastUnpacked = data;
    }

    /// <summary>
    /// The parcel data the manager reads (279, 574-588): OwnerID and GroupID for
    /// the rez-right branches, Flags for the two <c>ParcelFlags</c> bits, and
    /// GlobalID as the parcel id every capacity query groups by.
    /// Source/OpenSim.Framework/LandData.cs. The real class carries the whole
    /// viewer parcel record — name, desc, auction, media, the access lists — and
    /// a <c>ParcelFlags</c>-derived default (LandData.cs 60-64); none of that is
    /// read here, so only the four members the manager names are doubled.
    /// </summary>
    public class LandData
    {
        public UUID OwnerID { get; set; } = UUID.Zero;
        public UUID GroupID { get; set; } = UUID.Zero;
        public uint Flags { get; set; }
        public UUID GlobalID { get; set; } = UUID.Zero;
    }

    /// <summary>
    /// The parcel the manager asks the land channel for (271-272, 1024) and reads
    /// one member off (279, 574). Source/OpenSim.Framework/ILandObject.cs. The
    /// real interface declares the whole land-object surface — the avatar and
    /// object tests, the media and parcel queries, the event hooks; the manager
    /// reads <c>LandData</c> and nothing else.
    /// </summary>
    public interface ILandObject
    {
        LandData LandData { get; set; }
    }

    /// <summary>
    /// The client the manager asks for the agent's active group (596).
    /// Source/OpenSim.Framework/IClientAPI.cs 681. The real interface is the
    /// several-hundred-member viewer protocol; the manager reads
    /// <c>ActiveGroupId</c> alone, and only through the group branch of
    /// <c>CheckRezRights</c> (580-584), which no scenario in this recording
    /// reaches — every parcel here carries <c>CreateObjects</c> and
    /// <c>GroupID</c> zero, so the first branch or the last one answers.
    /// </summary>
    public interface IClientAPI
    {
        UUID ActiveGroupId { get; set; }
    }
}

// --- OpenSim.Region.Framework.Interfaces -------------------------------------

namespace OpenSim.Region.Framework.Interfaces
{
    using OpenSim.Framework;

    /// <summary>
    /// The land channel the manager resolves a parcel through (271-272, 1024).
    /// Source/OpenSim.Framework/ILandChannel.cs declares it in this namespace and
    /// gives it six <c>GetLandObject</c> overloads — int/int, float/float,
    /// Vector3, local id and the clipped variants. The manager calls the
    /// float/float one twice and nothing else, so that is the only overload
    /// doubled.
    /// </summary>
    public interface ILandChannel
    {
        ILandObject GetLandObject(float x, float y);
    }

    /// <summary>
    /// The NPC module the respawn path asks the scene for (1110) and calls
    /// <c>SetNPCAppearance</c> on (1112). Source/OpenSim.Region.Framework/
    /// Interfaces/INPCModule.cs declares it with the eleven other members the
    /// script functions reach. <c>SpawnBot</c> is not run by this recording, so
    /// only <c>SetNPCAppearance</c> — the one member BotPersistenceManager.cs
    /// names — is declared here.
    /// </summary>
    public interface INPCModule
    {
        bool SetNPCAppearance(UUID agentID, AvatarAppearance appearance, Scene scene);
    }
}

// --- OpenSim.Region.Framework.Scenes -----------------------------------------

namespace OpenSim.Region.Framework.Scenes
{
    using OpenSim.Framework;
    using OpenSim.Region.Framework.Interfaces;

    /// <summary>
    /// The scene the manager reads: RegionInfo (152, 159-160, 280, 601, 782,
    /// 846, 892, 911, 1003, 1009, 1056, 1214, 1232, 1290), LandChannel (271,
    /// 1024), GetScenePresence (267, 595, 705, 1115), GetSceneObjectPart (817)
    /// and RequestModuleInterface (1110). Source/OpenSim.Region.Framework/
    /// Scenes/Scene.cs and SceneBase.cs.
    /// </summary>
    public class Scene
    {
        private readonly Dictionary<UUID, ScenePresence> m_presences = new();
        private readonly HashSet<UUID> m_parts = new();

        public RegionInfo RegionInfo { get; set; } = new RegionInfo();

        public ILandChannel LandChannel { get; set; }

        /// <summary>Seats a presence under an agent id, as the region does on login.</summary>
        public void AddPresence(UUID agentID, ScenePresence presence) => m_presences[agentID] = presence;

        public ScenePresence GetScenePresence(UUID agentID) =>
            m_presences.TryGetValue(agentID, out ScenePresence presence) ? presence : null;

        /// <summary>
        /// Declares that a part exists under an id, so the orphaned-script sweep
        /// at 817-819 finds it and leaves its row alone. Q633's cleanup recording
        /// seeds the creator objects that still exist; an id never seeded answers
        /// null and orphans the row that names it, as the pin does when the part
        /// is gone.
        /// </summary>
        public void AddPart(UUID fullID) => m_parts.Add(fullID);

        /// <summary>
        /// The part the orphan sweep null-tests (817-819): non-null for an id
        /// <see cref="AddPart"/> seeded, null otherwise. Q632 never ran
        /// <c>RunCleanup</c>, so this answered null unconditionally there.
        /// </summary>
        public SceneObjectPart GetSceneObjectPart(UUID fullID) =>
            m_parts.Contains(fullID) ? new SceneObjectPart() : null;

        /// <summary>
        /// Always the default here: the only caller is <c>SpawnBot</c> at 1110,
        /// reached from <c>LoadPersistentBots</c>, which this recording does not
        /// run. The real one looks the interface up in <c>ModuleInterfaces</c>
        /// (SceneBase.cs 493-500).
        /// </summary>
        public T RequestModuleInterface<T>() => default;
    }

    /// <summary>
    /// The presence the manager reads off a bot: AbsolutePosition for the parcel
    /// lookup (271-272), Rotation and AbsolutePosition for the stored row (346-
    /// 352), Appearance for the packed look (296-303, 710, 717), Firstname and
    /// Lastname for the stored names (344-345) and ControllingClient for the
    /// active group (596). Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
    /// 481, 659-660, 769, 784, 951.
    /// </summary>
    public class ScenePresence
    {
        public Vector3 AbsolutePosition { get; set; }

        public Quaternion Rotation { get; set; } = new Quaternion(0f, 0f, 0f, 1f);

        public AvatarAppearance Appearance { get; set; }

        public string Firstname { get; set; }

        public string Lastname { get; set; }

        public IClientAPI ControllingClient { get; set; }
    }

    /// <summary>
    /// A prim in the scene. The manager only ever null-tests it (817-819), in the
    /// orphan sweep this recording does not run, so the double has no members.
    /// Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs.
    /// </summary>
    public class SceneObjectPart
    {
    }

    /// <summary>One client double, carrying only the active group id.</summary>
    public sealed class StubClient : IClientAPI
    {
        public UUID ActiveGroupId { get; set; } = UUID.Zero;
    }

    /// <summary>One parcel the stub land channel answers with.</summary>
    public sealed class StubParcel
    {
        public UUID GlobalID;
        public uint Flags;
        public float MinX;
        public float MaxX;
    }

    /// <summary>
    /// A land object double over a <see cref="LandData"/>.
    /// </summary>
    public sealed class StubLandObject : ILandObject
    {
        public LandData LandData { get; set; } = new LandData();
    }

    /// <summary>
    /// The land channel the pinned manager resolves (271-272, 1024). Parcels are
    /// world-coordinate bands rather than the real 4 m grid (LandChannel resolves
    /// through <c>m_landGrid</c>): the manager passes the bot's absolute X and Y
    /// and reads back one <c>LandData</c>, so what the recording needs is a
    /// channel that puts a chosen parcel under a chosen position and can answer
    /// null for a position no parcel covers — the null being the
    /// <c>NO_PERMISSION</c> return at 273.
    /// </summary>
    public sealed class StubLandChannel : ILandChannel
    {
        private readonly List<StubParcel> m_parcels = new();

        public IReadOnlyList<StubParcel> Parcels => m_parcels;

        /// <summary>
        /// Finds the parcel with this global id, creating it on its own band if
        /// it is not there yet. Bands never overlap, so a position inside one
        /// resolves to exactly one parcel.
        /// </summary>
        public StubParcel Parcel(UUID globalID, uint flags)
        {
            foreach (StubParcel parcel in m_parcels)
            {
                if (parcel.GlobalID == globalID)
                    return parcel;
            }

            int index = m_parcels.Count;
            StubParcel created = new StubParcel
            {
                GlobalID = globalID,
                Flags = flags,
                MinX = index * 1000f,
                MaxX = (index + 1) * 1000f,
            };
            m_parcels.Add(created);
            return created;
        }

        public ILandObject GetLandObject(float x, float y)
        {
            foreach (StubParcel parcel in m_parcels)
            {
                if (x >= parcel.MinX && x < parcel.MaxX)
                {
                    return new StubLandObject
                    {
                        LandData = new LandData
                        {
                            OwnerID = UUID.Zero,
                            GroupID = UUID.Zero,
                            Flags = parcel.Flags,
                            GlobalID = parcel.GlobalID,
                        },
                    };
                }
            }

            return null;
        }
    }
}

// --- OpenSim.Region.OptionalModules.World.NPC --------------------------------

namespace OpenSim.Region.OptionalModules.World.NPC
{
    using OpenSim.Region.Framework.Scenes;

    /// <summary>
    /// The bot manager the persistence manager holds (99) and calls five members
    /// of: <c>CheckPermission</c> (263, 389, 467), <c>GetBotTags</c> (313),
    /// <c>RespawnBot</c> (1096), <c>AddTagToBot</c> (1128) and
    /// <c>GetBotOwner</c> (1268). Source/OpenSim.Region.OptionalModules/
    /// World/NPC/BotManager.cs declares those at 596, 1729, 454, 1708 and 590.
    /// <para>
    /// The real BotManager is not compiled here — Q631 records it in its own
    /// fixture (fixtures/npc/session.txt) against the real file, and compiling it
    /// would drag in the NPC module, the outfit store and the scene's rez path
    /// for members this row never reaches. The double keeps the pin's five
    /// signatures and nothing else.
    /// </para>
    /// <para>
    /// <see cref="CheckPermission"/> answers from the owner map the harness seeds,
    /// which is what makes the <c>NOT_FOUND</c> return at 264 reachable: a bot
    /// whose owner was never registered refuses. <see cref="GetBotTags"/> answers
    /// from a per-bot map the harness leaves empty, so <c>tagsJson</c> is null and
    /// the stored <c>tags</c> column is SQL NULL in every scenario here; the real
    /// one reads the bot's tag list (1729-1740). <see cref="RespawnBot"/> answers
    /// <c>UUID.Zero</c> with a reason, the failure the pin logs at 1103-1105,
    /// because the respawn timer this would feed is never started.
    /// <see cref="AddTagToBot"/> records nothing: it is reached only from
    /// <c>SpawnBot</c>.
    /// </para>
    /// </summary>
    public class BotManager
    {
        private readonly Dictionary<UUID, UUID> m_owners = new();
        private readonly Dictionary<UUID, List<string>> m_tags = new();

        /// <summary>Registers the owner a bot id belongs to, as CreateBot does.</summary>
        public void SetOwner(UUID botID, UUID ownerID) => m_owners[botID] = ownerID;

        /// <summary>Gives a bot the tag list the next SetPersistent serialises.</summary>
        public void SetTags(UUID botID, List<string> tags) => m_tags[botID] = tags;

        public bool CheckPermission(UUID botID, UUID callerID) =>
            m_owners.TryGetValue(botID, out UUID owner) && owner == callerID;

        public List<string> GetBotTags(UUID botID) =>
            m_tags.TryGetValue(botID, out List<string> tags) ? tags : new List<string>();

        public UUID RespawnBot(
            Scene scene,
            UUID botID,
            string firstName,
            string lastName,
            Vector3 startPos,
            UUID scriptItemID,
            UUID ownerID,
            out string reason)
        {
            reason = "Q632 probe: the respawn timer was never started";
            return UUID.Zero;
        }

        public void AddTagToBot(UUID botID, string tag, UUID ownerID)
        {
        }

        public UUID GetBotOwner(UUID botID) =>
            m_owners.TryGetValue(botID, out UUID owner) ? owner : UUID.Zero;
    }
}
