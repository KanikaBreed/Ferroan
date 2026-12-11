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
//
// Q628 extends the doubles past the cap gate: the create recordings run the
// whole of `CreateNPC`, `SetNPCAppearance` and `DeleteNPC`, so the world they
// reach through is doubled too. `Scene` mirrors `AddNewAgent` (Scene.cs
// 3382-3479), `CloseAgent` (5286-5355) and `RemoveClient` (4009-4129) in the
// parts the recording reads back — the circuit lookup, the seat, the root
// branch's kill and the cleanup; `ScenePresence` mirrors the constructor's
// identity members (1180-1254), the `PresenceType`/`IsNPC` setter (131-137),
// `Grouptitle` (704-709) and the two things `CompleteMovement` (2325) does the
// recording reads: `MakeRootAgent`'s promotion (2375) and the NPC attachments
// rez (2531-2546); `AuthenticateHandler` mirrors `AgentCircuitManager` (85-157);
// and `NPCAvatar` mirrors the two constructors (74-99), `Name` (597-600) and
// `Close` (1025-1033). What the doubles leave out is noted at each member and
// carries no recording.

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
        /// constructor throws (NPCModule.cs 190-194), the collision refusal logs
        /// one (173-174) and `DeleteNPC` logs the removal (440-441); the recording
        /// needs them to tell a refusal at the cap test (165) from a create that
        /// failed after passing it (193), and to read the refusal and the removal
        /// back. `Initialise` logs nothing, so a configuration recording that
        /// reaches the logger is still a bug.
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
    /// The region info NPCModule.cs reads (174): RegionName, and the
    /// scope id NPCAvatar's constructor stores (NPCAvatar.cs 82).
    /// Source/OpenSim.Framework/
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
    /// called with the NPC's ScenePresence, and RemoveClient's
    /// DeRezAttachments (Scene.cs 4083). Source/OpenSim.Region.Framework/
    /// Interfaces/IAttachmentsModule.cs. The pin's three members take an
    /// `IScenePresence`; the stub takes the `ScenePresence` the module actually
    /// passes, because the doubled scene presence does not implement the pin's
    /// interface, and the recording reads the calls, not the parameter type.
    /// The second parameter is the pin's `silent` (IAttachmentsModule.cs 79).
    /// </summary>
    public interface IAttachmentsModule
    {
        void RezAttachments(ScenePresence npc);

        void DeleteAttachmentsFromScene(ScenePresence npc, bool silent);

        void DeRezAttachments(ScenePresence avatar);
    }

    /// <summary>
    /// The avatar factory NPCModule.cs requests (145-146): SendAppearance.
    /// Source/OpenSim.Region.Framework/Interfaces/IAvatarFactoryModule.cs,
    /// whose declaration at line 45 answers `bool`.
    /// </summary>
    public interface IAvatarFactoryModule
    {
        bool SendAppearance(UUID agentID);
    }

    /// <summary>
    /// One ordered log of the module-interface calls a scenario records, so the
    /// order `SetNPCAppearance` runs them in (delete, rez, send — 132-146) is
    /// itself a recorded verdict. An entry is what the pinned code behind a
    /// call runs, not only the call itself: the avatar-factory double logs the
    /// pair `AvatarFactoryModule.SendAppearance` (274-282) runs, so the order
    /// reads `send-appearance,send-anim-pack` for the one call the module makes.
    /// </summary>
    public sealed class CallLog
    {
        public List<string> Calls { get; } = new();

        public void Add(string call) => Calls.Add(call);

        public string Order => string.Join(",", Calls);

        public int CountOf(string call) => Calls.Count(entry => entry == call);

        public void Reset() => Calls.Clear();
    }

    /// <summary>An attachments double that records every call in a <see cref="CallLog"/>.</summary>
    public sealed class RecordingAttachmentsModule : IAttachmentsModule
    {
        private readonly CallLog log;

        public RecordingAttachmentsModule(CallLog log) => this.log = log;

        public void RezAttachments(ScenePresence npc) => log.Add("rez");

        public void DeleteAttachmentsFromScene(ScenePresence npc, bool silent)
            => log.Add(silent ? "delete-silent-true" : "delete-silent-false");

        public void DeRezAttachments(ScenePresence avatar) => log.Add("derez");
    }

    /// <summary>
    /// An avatar-factory double that records every id it is told to send, and
    /// the pair the pinned implementation runs behind that call:
    /// `AvatarFactoryModule.SendAppearance(ScenePresence)` (274-282) sends the
    /// appearance and then `sp.Animator.SendAnimPack()` (854-868, reaching
    /// `ScenePresence.SendAnimPack` 4652-4665). The double has no scene to fan
    /// either one out to, so the two log entries record that the pin's chain
    /// runs both — an implementation that sent the appearance alone would not
    /// match. `SendAppearance(UUID)` (284-292) answers whether it found the
    /// presence; this double was handed the id, so it answers `true`, and
    /// `NPCModule` ignores the answer either way (145-146).
    /// </summary>
    public sealed class RecordingAvatarFactoryModule : IAvatarFactoryModule
    {
        private readonly CallLog log;

        public List<UUID> Sent { get; } = new();

        public RecordingAvatarFactoryModule(CallLog log) => this.log = log;

        public bool SendAppearance(UUID agentID)
        {
            Sent.Add(agentID);
            log.Add("send-appearance");
            log.Add("send-anim-pack");
            return true;
        }
    }
}

// --- OpenSim.Region.Framework.Scenes ----------------------------------------

namespace OpenSim.Region.Framework.Scenes
{
    using OpenSim.Region.Framework.Interfaces;
    using OpenSim.Region.OptionalModules.World.NPC;

    /// <summary>
    /// A doubled client that records the kills the scene sends it. The pin's
    /// `ForEachClient` (Scene.cs 4085-4091) reaches every client in the scene,
    /// the removed NPC's own included, and the NPC's own `SendKillObject` is a
    /// no-op (NPCAvatar.cs 690-692); the stub's observers stand in for the
    /// scene's other clients, and the recorded id is the one the pin sends.
    /// </summary>
    public sealed class KillObserver
    {
        public List<List<uint>> Killed { get; } = new();

        public void SendKillObject(List<uint> localID) => Killed.Add(localID);
    }

    /// <summary>
    /// The appearance NPCModule.cs copies (137-139, 211): the two-argument
    /// copy constructor. The stub records what the copy was made from and the
    /// flag the pin passes, which is what tells a copy from an identity
    /// assignment in the recording. Source/OpenSim.Framework/AvatarAppearance.cs.
    /// </summary>
    public class AvatarAppearance
    {
        public AvatarAppearance()
        {
        }

        public AvatarAppearance(AvatarAppearance copy, bool copyVisualParams)
        {
            Source = copy;
            CopiedVisualParams = copyVisualParams;
        }

        /// <summary>The appearance the copy constructor was given, or null.</summary>
        public AvatarAppearance Source { get; }

        /// <summary>The `copyVisualParams` argument the pin passed.</summary>
        public bool CopiedVisualParams { get; }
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
    /// (227) and RemoveClient's cleanup removes it from (4110). Source/
    /// OpenSim.Framework/AgentCircuitManager.cs: the circuits indexed by code
    /// and by agent id (85-108), the three removals (111-140) and the two
    /// lookups (142-157). The pin's `child` flag write (87) and its reindexing
    /// of a code another agent already holds (90-91) carry no recording: no
    /// scenario registers a code twice, and nothing reads the flag back.
    /// </summary>
    public class AuthenticateHandler
    {
        private readonly Dictionary<uint, AgentCircuitData> m_agentCircuits = new();
        private readonly Dictionary<UUID, AgentCircuitData> m_agentCircuitsByUUID = new();

        /// <summary>
        /// How many circuits are registered. Q627's cap-gate recordings read it
        /// as the discriminator between a refusal at the cap test (165), which
        /// returns before <c>AddNewCircuit</c> (227), and a create the gate
        /// admitted.
        /// </summary>
        public int Circuits => m_agentCircuits.Count;

        public void AddNewCircuit(AgentCircuitData agentData)
        {
            m_agentCircuits[agentData.circuitcode] = agentData;
            m_agentCircuitsByUUID[agentData.AgentID] = agentData;
        }

        public void RemoveCircuit(uint circuitCode)
        {
            if (m_agentCircuits.Remove(circuitCode, out AgentCircuitData ac))
                m_agentCircuitsByUUID.Remove(ac.AgentID);
        }

        public void RemoveCircuit(UUID agentID)
        {
            if (m_agentCircuitsByUUID.Remove(agentID, out AgentCircuitData ac))
                m_agentCircuits.Remove(ac.circuitcode);
        }

        public void RemoveCircuit(AgentCircuitData ac)
        {
            if (m_agentCircuitsByUUID.Remove(ac.AgentID, out AgentCircuitData byuuid))
            {
                if (byuuid.circuitcode != ac.circuitcode)
                    m_agentCircuits.Remove(byuuid.circuitcode);
            }
            m_agentCircuits.Remove(ac.circuitcode);
        }

        public AgentCircuitData GetAgentCircuitData(uint circuitCode)
            => m_agentCircuits.TryGetValue(circuitCode, out AgentCircuitData ac) ? ac : null;

        public AgentCircuitData GetAgentCircuitData(UUID agentID)
            => m_agentCircuitsByUUID.TryGetValue(agentID, out AgentCircuitData ac) ? ac : null;
    }

    /// <summary>
    /// The presence NPCModule.cs reads and writes (123-146, 230-238, 253-284,
    /// 335-341, 371-373). Q627's cap-gate recordings never reach one, because
    /// the doubled scene then answered no presence; the Q628 recordings run
    /// `AddNewAgent`'s seat and read the identity members, the stored group
    /// title and appearance and the two `CompleteMovement` facts back off it.
    /// Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs.
    /// </summary>
    public class ScenePresence
    {
        public ScenePresence()
        {
        }

        /// <summary>
        /// The constructor `CreateAndAddChildScenePresence` runs (Scene.cs
        /// 3436): the presence is seated a child (1185), carries the client's
        /// id and name (1200-1203), takes the circuit data's appearance (the
        /// parameter) and allocates its local id from the scene (1204). The
        /// `PresenceType` setter (130-137) sets `IsNPC`. `Grouptitle` stays
        /// null (the `m_groupTitle` field, 704-709) until CreateNPC's 235
        /// stores it. The draw distance (1190-1197), the user-account lookup
        /// (1208+) and the animator carry no recording.
        /// </summary>
        public ScenePresence(NPCAvatar client, Scene scene, AvatarAppearance appearance, PresenceType type)
        {
            World = scene;
            ControllingClient = client;
            UUID = client.AgentId;
            FirstName = client.FirstName;
            LastName = client.LastName;
            Name = client.FirstName + " " + client.LastName;
            IsChildAgent = true;
            PresenceType = type;
            Appearance = appearance;
            LocalId = scene.AllocateLocalId();
        }

        public UUID UUID { get; set; }
        public string Name { get; set; } = "";
        public string FirstName { get; set; } = "";
        public string LastName { get; set; } = "";
        public bool IsChildAgent { get; set; }
        public bool IsSatOnObject { get; set; }
        public bool SitGround { get; set; }
        public string Grouptitle { get; set; }
        public Vector3 Velocity { get; set; }
        public AvatarAppearance Appearance { get; set; }

        /// <summary>The doubled scene this presence sits in (the pin's `m_scene`).</summary>
        public Scene World { get; private set; }

        /// <summary>The client the seat was created from (the pin's `ControllingClient`).</summary>
        public NPCAvatar ControllingClient { get; set; }

        /// <summary>
        /// The deleted flag `CloseAgent` reads first (5292). A doubled presence
        /// is never deleted, so the flag stays false and the dead-client branch
        /// stays unreachable in a recorded scenario.
        /// </summary>
        public bool IsDeleted { get; set; }

        private PresenceType m_presenceType;

        /// <summary>The pin's property (130-137): the setter sets `IsNPC`.</summary>
        public PresenceType PresenceType
        {
            get { return m_presenceType; }
            private set
            {
                m_presenceType = value;
                IsNPC = m_presenceType == PresenceType.Npc;
            }
        }

        /// <summary>`sp.IsNPC` — read by `CloseAgent` (5346) and `RemoveClient` (4111).</summary>
        public bool IsNPC { get; private set; }

        /// <summary>The id `AllocateLocalId` gave (1204); the kill carries it (4088).</summary>
        public uint LocalId { get; private set; }

        /// <summary>How many times `CompleteMovement` ran.</summary>
        public int MovementCalls { get; private set; }

        /// <summary>The `ground` argument the last `CompleteMovement` was given.</summary>
        public bool LastMovementGround { get; private set; }

        /// <summary>The avatar the last `CompleteMovement` was given.</summary>
        public NPCAvatar LastMovementAvatar { get; private set; }

        /// <summary>
        /// The two things the recording reads back from
        /// `ScenePresence.CompleteMovement` (2325): the root promotion
        /// `MakeRootAgent` performs (2375) — an NPC is root from here, which
        /// is what `SetNPCAppearance`'s child test (123-125) and
        /// `RemoveClient`'s root branch (4080-4091) read — and the attachments
        /// rez (2531-2546), gated on the module's presence and, for an NPC,
        /// run on a thread-pool thread by `Util.FireAndForget`; the stub calls
        /// inline and the recording reads the call, not the thread. The look
        /// computation (2354-2372), the landing-point check (2377-2380), the
        /// parcel stamp, the viewer sends (2497-2527) and the child-agent
        /// blocks are the arrival layer's; none is a recording reads back.
        /// </summary>
        public void CompleteMovement(NPCAvatar avatar, bool ground)
        {
            MovementCalls++;
            LastMovementGround = ground;
            LastMovementAvatar = avatar;
            IsChildAgent = false;
            if (IsNPC && World != null && World.AttachmentsModule != null)
                World.AttachmentsModule.RezAttachments(this);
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
    /// Q627's cap-gate recordings stop at the gate or its first statement. The
    /// Q628 recordings run the whole create, appearance change and delete, so
    /// `AddNewAgent`, `CloseAgent` and `RemoveClient` mirror the pin in the
    /// parts the recording reads back. Source/OpenSim.Region.Framework/Scenes/
    /// Scene.cs.
    /// </summary>
    public class Scene
    {
        public RegionInfo RegionInfo { get; set; } = new();
        public IAttachmentsModule AttachmentsModule { get; set; }
        public AuthenticateHandler AuthenticateHandler { get; set; } = new();

        /// <summary>The seated presences, keyed by agent id (the pin's scene graph).</summary>
        public Dictionary<UUID, ScenePresence> Presences { get; } = new();

        /// <summary>
        /// The clients the scene holds, keyed by agent id — the stand-in for
        /// the pin's `m_clientManager` (added at 3423, removed at 4113), which
        /// `CloseAgent`'s dead-client branch looks up (5299).
        /// </summary>
        public Dictionary<UUID, NPCAvatar> Clients { get; } = new();

        /// <summary>The doubled clients a kill is recorded on (the pin's `ForEachClient`).</summary>
        public List<KillObserver> KillObservers { get; } = new();

        private readonly Dictionary<Type, object> m_modules = new();
        private uint m_lastAllocatedLocalId;

        /// <summary>
        /// The user-management module `CloseAgent` checks before `RemoveUser`
        /// (5346-5349). The doubled scene holds none, so the branch never runs;
        /// Ferroan holds no user table either.
        /// </summary>
        public object UserManagementModule => null;

        public ScenePresence GetScenePresence(UUID agentID)
            => Presences.TryGetValue(agentID, out ScenePresence sp) ? sp : null;

        public bool TryGetScenePresence(UUID agentID, out ScenePresence sp)
            => Presences.TryGetValue(agentID, out sp);

        /// <summary>
        /// `SceneBase.AllocateLocalId` (290-292): the counter incremented and
        /// handed out. The pin's field starts at 0, so the first seat takes 1;
        /// the recording reads the id as nonzero and consistent, not as a value.
        /// </summary>
        public uint AllocateLocalId() => ++m_lastAllocatedLocalId;

        /// <summary>
        /// `Scene.AddNewAgent` (3382-3479): the circuit the create registered
        /// is looked up by the client's circuit code, and a missing one seats
        /// nothing (3395-3405). The presence is created from the circuit data's
        /// appearance (3436), which the circuit then drops (3437), and the
        /// client is added to the client manager (3433). The pin returns an
        /// `ISceneAgent` and updates the stats, the subscriptions and the event
        /// manager; none of that is a recording reads back. The
        /// existing-presence branch (3443+) is unreachable in a recorded
        /// scenario: CreateNPC's collision test (171-176) refuses the second
        /// add.
        /// </summary>
        public void AddNewAgent(NPCAvatar client, PresenceType type)
        {
            AgentCircuitData aCircuit = AuthenticateHandler.GetAgentCircuitData(client.CircuitCode);
            if (aCircuit is null)
                return;
            if (GetScenePresence(client.AgentId) is null)
            {
                ScenePresence sp = new ScenePresence(client, this, aCircuit.Appearance, type);
                aCircuit.Appearance = null;
                Presences[client.AgentId] = sp;
                Clients[client.AgentId] = client;
            }
        }

        /// <summary>
        /// `Scene.CloseAgent` (5286-5355): a missing or deleted presence takes
        /// the dead-client cleanup (5292-5312), which the doubled scene runs
        /// against its client stand-in; a live presence passes the lifecycle
        /// checks (5314-5337 — the doubled presence is always Running and never
        /// carries `DoNotCloseAfterTeleport`), then `ControllingClient.Close`
        /// (5344), which for an NPC is `Scene.RemoveClient(AgentId, false)`
        /// (NPCAvatar.cs 1030-1033), and the `RemoveUser` the user-management
        /// module would run (5346-5349), which the doubled scene holds none of.
        /// </summary>
        public bool CloseAgent(UUID agentID, bool force)
        {
            ScenePresence sp = GetScenePresence(agentID);
            if (sp is null || sp.IsDeleted)
            {
                bool ret = false;
                if (Clients.TryGetValue(agentID, out NPCAvatar client))
                {
                    client.Close(force, force);
                    ret = true;
                }
                AuthenticateHandler.RemoveCircuit(agentID);
                Clients.Remove(agentID);
                return ret;
            }
            sp.ControllingClient.Close(force, force);
            return true;
        }

        /// <summary>
        /// `Scene.RemoveClient` (4009-4129) in the parts the recording reads
        /// back: the circuit lookup first, and a missing circuit aborts with
        /// nothing removed (4011-4022); a missing presence removes the circuit
        /// and stops (4030-4043); the root branch derezzes the attachments —
        /// gated on the module's presence (4083) — and kills the local id on
        /// every client (4085-4091), the NPC's own client a no-op
        /// (NPCAvatar.cs 690-692), so the doubled scene's observers are the
        /// recipients; and the cleanup removes the circuit, the presence and
        /// the client record (4104-4113), the caps staying for an NPC
        /// (4110-4113). The child-only branches (4052-4056, 4068-4077), the
        /// stand-up (4059-4062 — an NPC's presence has no parent), the event
        /// triggers, the `Dispose` (4116) and the scene's own log lines carry
        /// no recording.
        /// </summary>
        public void RemoveClient(UUID agentID, bool closeChildAgents)
        {
            AgentCircuitData acd = AuthenticateHandler.GetAgentCircuitData(agentID);
            if (acd is null)
                return;
            ScenePresence avatar = GetScenePresence(agentID);
            if (avatar is null)
            {
                AuthenticateHandler.RemoveCircuit(agentID);
                return;
            }
            try
            {
                if (!avatar.IsChildAgent)
                {
                    AttachmentsModule?.DeRezAttachments(avatar);
                    foreach (KillObserver observer in KillObservers)
                        observer.SendKillObject(new List<uint> { avatar.LocalId });
                }
            }
            finally
            {
                AuthenticateHandler.RemoveCircuit(acd);
                Presences.Remove(agentID);
                Clients.Remove(agentID);
            }
        }

        /// <summary>
        /// The count the cap test at NPCModule.cs 164 compares, which the oracle
        /// sets per variant. At the pin `Scene.GetRootNPCCount` delegates to
        /// `SceneGraph.GetRootAgentCount` (Scene.cs 5708-5711, TB308), so the
        /// number a real scene answers is every root presence; the Q627 gate
        /// variants supply that number, and the Q628 scenarios, which leave it
        /// unset, get the doubled scene's own count of its seated roots.
        /// </summary>
        public int? RootNPCCount { get; set; }

        public int GetRootNPCCount()
            => RootNPCCount ?? Presences.Values.Count(sp => !sp.IsChildAgent);

        public void RegisterModuleInterface<T>(T instance) where T : class
        {
            m_modules[typeof(T)] = instance;
        }

        public void UnregisterModuleInterface<T>(T instance) where T : class
        {
            m_modules.Remove(typeof(T));
        }

        public T RequestModuleInterface<T>() where T : class
            => m_modules.TryGetValue(typeof(T), out object module) ? module as T : null;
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
            // NPCAvatar.cs 74-86: the zero-id constructor draws a random agent
            // id (80) and stores the start position, the scene, the scope id,
            // the owner and the sense flag.
            FirstName = firstname;
            LastName = lastname;
            StartPos = position;
            AgentId = UUID.Random();
            World = scene;
            OwnerID = ownerID;
            SenseAsAgent = senseAsAgent;
            HostGroupID = UUID.Zero;
        }

        public NPCAvatar(
            string firstname, string lastname, UUID agentID, Vector3 position, UUID ownerID, bool senseAsAgent, Scene scene)
        {
            // NPCAvatar.cs 88-96: the chosen-id constructor.
            FirstName = firstname;
            LastName = lastname;
            StartPos = position;
            AgentId = agentID;
            World = scene;
            OwnerID = ownerID;
            SenseAsAgent = senseAsAgent;
            HostGroupID = UUID.Zero;
        }

        public UUID AgentId { get; set; }
        public uint CircuitCode { get; set; }
        public UUID OwnerID { get; private set; }
        public string FirstName { get; private set; } = "";
        public string LastName { get; private set; } = "";

        /// <summary>`FirstName + " " + LastName` (NPCAvatar.cs 596-600).</summary>
        public string Name => FirstName + " " + LastName;

        public Vector3 StartPos { get; set; }

        /// <summary>The scene the client was constructed with (the pin's `m_scene`).</summary>
        public Scene World { get; private set; }

        public UUID HostGroupID { get; set; }

        /// <summary>
        /// `NPCAvatar.Close` (1030-1033): the client's close removes it from
        /// the scene, and the argument the pin passes to `RemoveClient` is the
        /// fixed false, whatever `CloseAgent` handed `Close`.
        /// </summary>
        public void Close(bool sendStop, bool force)
        {
            World.RemoveClient(AgentId, false);
        }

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