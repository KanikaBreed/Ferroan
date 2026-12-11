// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Test doubles for the scene graph the pinned NPCModule.cs and INPCModule.cs
// read. They are not a reimplementation of the module: NPCModule.cs and
// INPCModule.cs (compiled from the pin beside this file) hold every decision
// the oracle records, and these types only supply the world the module's other
// methods would touch. The configuration recordings run `Initialise` alone and
// reach none of them; the cap-gate recordings run `CreateNPC` to its first
// statement and, when the gate admits, to `AddNewCircuit` at NPCModule.cs 227.
// Each stub mirrors the one member or expression the pin's NPCModule.cs reads,
// at the pin's own shape and namespace, so both files compile against them
// unchanged.
//
// The interfaces NPCModule implements are the pin's own files, compiled from
// the checkout, not stubbed here: PresenceType.cs, IRegionModuleBase.cs,
// ISharedRegionModule.cs and INPCModule.cs (see NpcOracle.csproj). NPCAvatar
// is stubbed because the real one implements IClientAPI, whose surface the
// recording never reaches; the stub carries the members NPCModule.cs calls on
// it (NPCModule.cs 178-243, 294-415, 482-486) and the INPC members
// INPCModule.cs declares (35-70).

using System;
using System.Collections.Generic;
using Microsoft.Extensions.Logging;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;

// --- OpenSim.Framework -----------------------------------------------------

namespace OpenSim.Framework
{
    /// <summary>
    /// The ambient logger factory the module's static field calls
    /// (NPCModule.cs 41). Source/OpenSim.Framework/LoggerProvider.cs.
    /// </summary>
    public static class LoggerProvider
    {
        private static readonly List<string> s_messages = new();

        /// <summary>
        /// On for a create probe only. `CreateNPC` logs one line when the avatar
        /// constructor throws (NPCModule.cs 190-194), and the recording needs it
        /// to tell a refusal at the cap test (165) from a create that failed
        /// after passing it (193). `Initialise` logs nothing, so a configuration
        /// recording that reaches the logger is still a bug.
        /// </summary>
        public static bool Capture { get; set; }

        public static void Clear() => s_messages.Clear();

        public static IReadOnlyList<string> Messages() => s_messages.AsReadOnly();

        public static ILogger CreateLogger(Type type) => new CapturingLogger();

        internal static void Record(string message) => s_messages.Add(message);
    }

    /// <summary>An ILogger that records nothing unless a create probe is on.</summary>
    public sealed class CapturingLogger : ILogger
    {
        public IDisposable BeginScope<TState>(TState state) => throw new NotSupportedException();

        public bool IsEnabled(LogLevel logLevel) => LoggerProvider.Capture;

        public void Log<TState>(
            LogLevel logLevel,
            EventId eventId,
            TState state,
            Exception exception,
            Func<TState, Exception, string> formatter)
        {
            if (!LoggerProvider.Capture)
                throw new NotSupportedException("the NPC module logged outside a create probe");
            LoggerProvider.Record(formatter(state, exception));
        }
    }

    /// <summary>
    /// The region info NPCModule.cs reads (202, 261): RegionName, and the
    /// scope id NPCAvatar's constructor stores. Source/OpenSim.Framework/
    /// RegionInfo.cs.
    /// </summary>
    public class RegionInfo
    {
        public string RegionName { get; set; } = "";
        public UUID ScopeID { get; set; }
    }
}

// --- OpenSim.Region.Framework.Interfaces ------------------------------------

namespace OpenSim.Region.Framework.Interfaces
{
    /// <summary>
    /// The attachments module NPCModule.cs reaches through the scene
    /// (132-133, 142-143): RezAttachments and DeleteAttachmentsFromScene, both
    /// called with the NPC's ScenePresence. Source/OpenSim.Region.Framework/
    /// Interfaces/IAttachmentsModule.cs.
    /// </summary>
    public interface IAttachmentsModule
    {
        void RezAttachments(ScenePresence npc);

        void DeleteAttachmentsFromScene(ScenePresence npc, bool deleteAttachments);
    }

    /// <summary>
    /// The avatar factory NPCModule.cs requests (145-146): SendAppearance.
    /// Source/OpenSim.Region.Framework/Interfaces/IAvatarFactoryModule.cs.
    /// </summary>
    public interface IAvatarFactoryModule
    {
        void SendAppearance(UUID agentID);
    }
}

// --- OpenSim.Region.Framework.Scenes ----------------------------------------

namespace OpenSim.Region.Framework.Scenes
{
    using OpenSim.Region.Framework.Interfaces;
    using OpenSim.Region.OptionalModules.World.NPC;

    /// <summary>
    /// The appearance NPCModule.cs copies (137-139, 211): the two-argument
    /// copy constructor. Source/OpenSim.Framework/AvatarAppearance.cs.
    /// </summary>
    public class AvatarAppearance
    {
        public AvatarAppearance()
        {
        }

        public AvatarAppearance(AvatarAppearance copy, bool copyVisualParams)
        {
        }
    }

    /// <summary>
    /// The circuit data CreateNPC builds (204-212): the six fields the object
    /// initializer writes. Source/OpenSim.Region.Framework/Scenes/
    /// AgentCircuitData.cs.
    /// </summary>
    public class AgentCircuitData
    {
        public uint circuitcode;
        public UUID AgentID;
        public string firstname;
        public string lastname;
        public Dictionary<string, object> ServiceURLs;
        public AvatarAppearance Appearance;
    }

    /// <summary>
    /// The authenticate handler CreateNPC registers the in-memory circuit with
    /// (227). Source/OpenSim.Region.Framework/Scenes/AuthenticateHandler.cs.
    /// </summary>
    public class AuthenticateHandler
    {
        /// <summary>
        /// How many circuits <c>CreateNPC</c> registered (227). The cap test at
        /// 162-166 returns before it, so 0 with no avatar-construction exception
        /// is a refusal at the gate and 1 is a create the gate admitted. The
        /// recorded id cannot say that: the stub avatar draws none, and the real
        /// one draws a random id the pin never repeats.
        /// </summary>
        public int Circuits { get; private set; }

        public void AddNewCircuit(AgentCircuitData acd)
        {
            Circuits++;
        }
    }

    /// <summary>
    /// The presence NPCModule.cs reads and writes (123-146, 230-238, 253-284,
    /// 335-341, 371-373): the twelve members the module touches. Every one is
    /// a storage property or a no-op call; no recording reads one back, because
    /// `CreateNPC`'s admitted path never reaches it here — `Scene`'s
    /// `TryGetScenePresence` answers false. Source/OpenSim.Region.Framework/
    /// Scenes/ScenePresence.cs.
    /// </summary>
    public class ScenePresence
    {
        public UUID UUID { get; set; }
        public string Name { get; set; } = "";
        public bool IsChildAgent { get; set; }
        public bool IsSatOnObject { get; set; }
        public bool SitGround { get; set; }
        public string Grouptitle { get; set; }
        public Vector3 Velocity { get; set; }
        public AvatarAppearance Appearance { get; set; }

        public void CompleteMovement(NPCAvatar avatar, bool ground)
        {
        }

        public void MoveToTarget(Vector3 pos, bool noFly, bool landAtTarget, bool running)
        {
        }

        public void ResetMoveToTarget()
        {
        }

        public void HandleAgentRequestSit(NPCAvatar avatar, UUID agentID, UUID partID, Vector3 offset)
        {
        }

        public void StandUp()
        {
        }
    }

    /// <summary>
    /// The scene NPCModule.cs reads (78-95, 108-118, 121-148, 158-244,
    /// 246-292, 329-346, 364-381, 417-449): the members the module touches.
    /// The configuration recordings run Initialise, which touches none of them;
    /// the cap-gate recordings run `CreateNPC` far enough to reach its first
    /// statement, and a gate it admits past reaches `AddNewAgent`, whose stub
    /// records nothing, so `TryGetScenePresence` answers false and the create
    /// returns the agent id it drew. Source/
    /// OpenSim.Region.Framework/Scenes/Scene.cs.
    /// </summary>
    public class Scene
    {
        public RegionInfo RegionInfo { get; set; } = new();
        public IAttachmentsModule AttachmentsModule { get; set; }
        public AuthenticateHandler AuthenticateHandler { get; set; } = new();

        public ScenePresence GetScenePresence(UUID agentID) => null;

        public bool TryGetScenePresence(UUID agentID, out ScenePresence sp)
        {
            sp = null;
            return false;
        }

        public void AddNewAgent(NPCAvatar avatar, PresenceType type)
        {
        }

        public bool CloseAgent(UUID agentID, bool force) => false;

        /// <summary>
        /// The count the cap test at NPCModule.cs 164 compares, which the oracle
        /// sets per variant. At the pin `Scene.GetRootNPCCount` delegates to
        /// `SceneGraph.GetRootAgentCount` (Scene.cs 5708-5711, TB308), so the
        /// number a real scene answers is every root presence; the stub answers
        /// the number this recording supplies, and no verdict here depends on
        /// which of the two counters the pin meant.
        /// </summary>
        public int RootNPCCount { get; set; }

        public int GetRootNPCCount() => RootNPCCount;

        public void RegisterModuleInterface<T>(T instance) where T : class
        {
        }

        public void UnregisterModuleInterface<T>(T instance) where T : class
        {
        }

        public T RequestModuleInterface<T>() where T : class => null;
    }
}

// --- OpenSim.Region.OptionalModules.World.NPC -------------------------------

namespace OpenSim.Region.OptionalModules.World.NPC
{
    using OpenSim.Region.Framework.Interfaces;
    using OpenSim.Region.Framework.Scenes;

    /// <summary>
    /// The NPC avatar the module stores and calls (NPCModule.cs 178-243,
    /// 294-415, 482-486). The real NPCAvatar implements IClientAPI, a surface
    /// this recording never reaches; the stub carries the members NPCModule.cs
    /// calls on it and the six INPC members INPCModule.cs declares. Source/
    /// OpenSim.Region.OptionalModules/World/NPC/NPCAvatar.cs.
    /// </summary>
    public class NPCAvatar : INPC
    {
        public NPCAvatar(
            string firstname, string lastname, Vector3 position, UUID ownerID, bool senseAsAgent, Scene scene)
        {
            OwnerID = ownerID;
            SenseAsAgent = senseAsAgent;
        }

        public NPCAvatar(
            string firstname, string lastname, UUID agentID, Vector3 position, UUID ownerID, bool senseAsAgent, Scene scene)
        {
            AgentId = agentID;
            OwnerID = ownerID;
            SenseAsAgent = senseAsAgent;
        }

        public UUID AgentId { get; set; }
        public uint CircuitCode { get; set; }
        public UUID OwnerID { get; private set; }
        public string Name { get; set; } = "";

        // INPC (INPCModule.cs 50-70).
        public bool SenseAsAgent { get; private set; }
        public UUID ActiveGroupId { get; set; }
        public UUID Owner => OwnerID;
        public string profileAbout { get; set; } = "";
        public UUID profileImage { get; set; }
        public string Born { get; set; }

        public void Say(int channel, string message)
        {
        }

        public void Shout(int channel, string message)
        {
        }

        public void Whisper(int channel, string message)
        {
        }

        public bool Touch(UUID objectID) => false;
    }
}