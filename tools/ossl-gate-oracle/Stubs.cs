// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Test doubles for the scene graph the pinned OsslGate.cs reads. They are
// not a reimplementation of the gate: OsslGate.cs (compiled from the pin
// beside this file) holds every decision, and these types only supply the
// facts it reads - the land at a position, the estate owner and managers,
// the god sets, and the present scenes. Each stub mirrors the one member or
// expression the pin reads, at the pin's own shape and namespace, so the
// gate compiles against them unchanged. The fact sources that a real region
// computes elsewhere (the permissions module, the land channel) answer with
// the fixture's values here; their own logic is other rows (Q211, Phase 5).
//
// Enum values and the two copied expressions are the pin's, cited inline.

using System;
using System.Collections.Generic;
using Microsoft.Extensions.Logging;
using OpenSim.Framework;
using OpenMetaverse;
using OpenSim.Region.ScriptEngine.Shared.Api.Interfaces;

// --- OpenSim.Framework -----------------------------------------------------

namespace OpenSim.Framework
{
    /// <summary>
    /// The one mask bit OsslGate.cs reads. Source/OpenSim.Framework/Util.cs
    /// 54: <c>Modify = 1 &lt;&lt; 14</c>. The rest of the pin's enum is not
    /// referenced by the gate.
    /// </summary>
    public enum PermissionMask : uint
    {
        Modify = 1 << 14,
    }

    /// <summary>
    /// The ambient logger factory the gate's static field calls
    /// (Source/OpenSim.Framework/LoggerProvider.cs). Warnings are captured so
    /// the oracle can record the parse-error text the pin logs.
    /// </summary>
    public static class LoggerProvider
    {
        public static readonly List<string> Warnings = new();

        public static ILogger CreateLogger(Type type) => new CapturingLogger();
    }

    /// <summary>An ILogger that records warning-and-above messages.</summary>
    public sealed class CapturingLogger : ILogger
    {
        public IDisposable BeginScope<TState>(TState state) => new NoScope();

        public bool IsEnabled(LogLevel logLevel) => true;

        public void Log<TState>(
            LogLevel logLevel,
            EventId eventId,
            TState state,
            Exception exception,
            Func<TState, Exception, string> formatter)
        {
            if (logLevel >= LogLevel.Warning)
                LoggerProvider.Warnings.Add(formatter(state, exception));
        }

        private sealed class NoScope : IDisposable
        {
            public void Dispose() { }
        }
    }

    /// <summary>
    /// The parcel facts OsslGate.cs reads off <c>land.LandData</c>
    /// (OsslGate.cs 222, 227). Source/OpenSim.Framework/LandData.cs.
    /// </summary>
    public class LandData
    {
        public UUID OwnerID { get; set; }
        public UUID GroupID { get; set; }
    }

    /// <summary>
    /// The one member OsslGate.cs reads (OsslGate.cs 221-227):
    /// <c>land.LandData</c>. Source/OpenSim.Framework/ILandObject.cs.
    /// </summary>
    public interface ILandObject
    {
        LandData LandData { get; set; }
    }

    /// <summary>
    /// A land object over the fixture's <see cref="LandData"/>.
    /// </summary>
    public sealed class StubLandObject : ILandObject
    {
        public StubLandObject(LandData landData) => LandData = landData;

        public LandData LandData { get; set; }
    }

    /// <summary>
    /// The estate facts OsslGate.cs reads (OsslGate.cs 229-232):
    /// <c>EstateOwner</c> and <c>IsEstateManagerOrOwner</c>.
    /// Source/OpenSim.Framework/EstateSettings.cs 376-379:
    /// <c>m_EstateOwner.Equals(avatarID) || l_EstateManagers.Contains(avatarID)</c>,
    /// copied verbatim so the caller-dependent answer is the pin's.
    /// </summary>
    public class EstateSettings
    {
        public UUID EstateOwner { get; set; } = UUID.Zero;

        public List<UUID> EstateManagers { get; } = new();

        public bool IsEstateManagerOrOwner(UUID avatarID) =>
            EstateOwner.Equals(avatarID) || EstateManagers.Contains(avatarID);
    }

    /// <summary>
    /// The region info OsslGate.cs reads through (OsslGate.cs 229-232):
    /// <c>world.RegionInfo.EstateSettings</c>.
    /// Source/OpenSim.Framework/RegionInfo.cs.
    /// </summary>
    public class RegionInfo
    {
        public EstateSettings EstateSettings { get; set; } = new();
    }

    /// <summary>
    /// The inventory item OsslGate.cs reads (OsslGate.cs 216, 224-227,
    /// 242-245): OwnerID, GroupID, CreatorID, CurrentPermissions.
    /// Source/OpenSim.Framework/TaskInventoryItem.cs.
    /// </summary>
    public class TaskInventoryItem
    {
        public UUID OwnerID { get; set; }
        public UUID GroupID { get; set; }
        public UUID CreatorID { get; set; }
        public uint CurrentPermissions { get; set; }
    }
}

// --- OpenSim.Region.Framework.Interfaces -----------------------------------

namespace OpenSim.Region.Framework.Interfaces
{
    using OpenSim.Framework;
    using OpenMetaverse;

    /// <summary>
    /// The one method OsslGate.cs calls (OsslGate.cs 221, 226):
    /// <c>GetLandObject(Vector3)</c>. Source/OpenSim.Framework/ILandChannel.cs
    /// 64. The other overloads are not referenced by the gate.
    /// </summary>
    public interface ILandChannel
    {
        ILandObject GetLandObject(Vector3 position);
    }
}

// --- OpenSim.Region.Framework.Scenes ---------------------------------------

namespace OpenSim.Region.Framework.Scenes
{
    using OpenSim.Framework;
    using OpenSim.Region.Framework.Interfaces;
    using OpenMetaverse;

    /// <summary>
    /// The host part OsslGate.cs reads (OsslGate.cs 216-217, 221): OwnerID
    /// and AbsolutePosition. Source/OpenSim.Region.Framework/Scenes/
    /// SceneObjectPart.cs.
    /// </summary>
    public class SceneObjectPart
    {
        public UUID OwnerID { get; set; }
        public Vector3 AbsolutePosition { get; set; }
    }

    /// <summary>
    /// The presence OsslGate.cs reads (OsslGate.cs 237-238): IsDeleted and
    /// IsGod. Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs 126.
    /// </summary>
    public class ScenePresence
    {
        public bool IsDeleted { get; set; }
        public bool IsGod { get; set; }
    }

    /// <summary>
    /// The permission answers OsslGate.cs reads (OsslGate.cs 233-234):
    /// IsGridGod and IsAdministrator. A real region computes these in the
    /// permissions module (Q211); here they answer with the fixture's sets.
    /// </summary>
    public class ScenePermissions
    {
        public HashSet<UUID> GridGods { get; } = new();
        public HashSet<UUID> Administrators { get; } = new();

        public bool IsGridGod(UUID user) => GridGods.Contains(user);

        public bool IsAdministrator(UUID user) => Administrators.Contains(user);
    }

    /// <summary>
    /// The scene OsslGate.cs reads through (OsslGate.cs 221-239): LandChannel,
    /// RegionInfo, Permissions, GetScenePresence. Source/OpenSim.Region.
    /// Framework/Scenes/SceneBase.cs 156, 169, 254 and Scene.cs 5725. Only
    /// the members the gate touches are here.
    /// </summary>
    public class Scene
    {
        public ILandChannel LandChannel { get; set; }
        public RegionInfo RegionInfo { get; set; } = new();
        public ScenePermissions Permissions { get; set; } = new();

        private readonly Dictionary<UUID, ScenePresence> m_presence = new();

        public void SetPresence(UUID id, ScenePresence presence) => m_presence[id] = presence;

        public ScenePresence GetScenePresence(UUID agentID) =>
            m_presence.TryGetValue(agentID, out ScenePresence sp) ? sp : null;
    }
}

// --- OpenSim.Region.ScriptEngine.Shared.Api.Interfaces ---------------------

namespace OpenSim.Region.ScriptEngine.Shared.Api.Interfaces
{
    /// <summary>
    /// The pin's threat enum, copied value-for-value from
    /// Source/OpenSim.Region.ScriptEngine.Shared/Api/Interfaces/IOSSL_Api.cs
    /// 49. The gate compares these with <c>&lt;=</c>, so the values are the
    /// pinned behaviour.
    /// </summary>
    public enum ThreatLevel
    {
        NoAccess = -1,
        None = 0,
        Nuisance = 1,
        VeryLow = 2,
        Low = 3,
        Moderate = 4,
        High = 5,
        VeryHigh = 6,
        Severe = 7,
    }
}

// --- Phlox.ScriptEngine ----------------------------------------------------

namespace Phlox.ScriptEngine
{
    using OpenSim.Framework;
    using OpenSim.Region.Framework.Scenes;
    using OpenSim.Region.ScriptEngine.Shared.Api.Interfaces;

    /// <summary>
    /// The contract OsslGate.cs implements, copied signature-for-signature
    /// from Source/Phlox.ScriptEngine/IScriptHostServiceParts.cs 32-41. The
    /// gate's own file is the implementation; this only lets it compile.
    /// </summary>
    public interface IScriptOsslChecks
    {
        bool Enabled { get; }

        void Check();

        void Check(ThreatLevel level, string function, Scene world, SceneObjectPart host, TaskInventoryItem item);

        string Test(ThreatLevel level, string function, Scene world, SceneObjectPart host, TaskInventoryItem item);
    }
}