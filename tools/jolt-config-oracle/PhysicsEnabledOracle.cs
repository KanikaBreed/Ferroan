// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls the pinned region constructor, JoltScene.RegionLoaded, the estate debug
// handler and the console physics key, then one Scene.Update frame with physics
// off and one frame on a separate scene that was never disabled. A later pair
// turns physics back on through that same estate request and that same key.
// The next Update is the simulate that drains the held ray and advances the pose.
// Scene.cs 98-117, 961, 1783-1784, 1820-1823 and 1837-1849.
// EstateManagementModule.cs 1633-1657. SceneCommandsModule.cs 195-199.
// JoltScene.cs 568-586. Initialise is not called. Re-enable is a later row.
using System.Collections;
using System.Globalization;
using RegionInfo = OpenSim.Framework.RegionInfo;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.World.Estate;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.OptionalModules.Avatar.Attachments;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.SharedBase;
using OpenSim.Services.Interfaces;

namespace Ferroan.JoltConfigOracle;

static class PhysicsEnabledOracle
{
    const string Host = "http://127.0.0.1:9000/";
    const int PoseBefore = 3;
    const int RaysBefore = 1;

    internal static string Capture()
    {
        string first = Build();
        string second = Build();
        if (first != second)
            throw new InvalidOperationException("physics-enabled text differed between two reads");
        return first;
    }

    static string Build()
    {
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("simulated false\n");
        text.Append("native unloaded\n");
        text.Append("initialise not_called\n");
        text.Append("reenable called\n");
        Startup(text);
        EstateWithoutCommands(text);
        EstateWithCommands(text);
        ConsoleKey(text, "console-false", "false");
        ConsoleKey(text, "console-bad", "nope");
        // bool.TryParse trims NUL. The scene starts with physics enabled.
        ConsoleKey(text, "console-nul-false", "\0false\0");
        FrameOn(text);
        EstateReenable(text);
        ConsoleReenable(text);
        string payload = text.ToString();
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(payload)));
        return payload + "digest " + digest + "\n";
    }

    static void Startup(StringBuilder text)
    {
        Scene scene = null;
        try
        {
            scene = OpenScene("Startup", true);
            bool afterConstructor = scene.PhysicsEnabled;
            bool stored = scene.RegionInfo.RegionSettings.DisablePhysics;
            ICommandConsole previous = MainConsole.Instance;
            MainConsole.Instance = null;
            try
            {
                var jolt = new JoltScene();
                FieldInfo enabled = typeof(JoltScene).GetField("m_Enabled", BindingFlags.Instance | BindingFlags.NonPublic);
                if (enabled == null)
                    throw new InvalidOperationException("m_Enabled is missing");
                enabled.SetValue(jolt, true);
                jolt.RegionLoaded(scene);
            }
            finally
            {
                MainConsole.Instance = previous;
            }
            text.Append("case startup-stored-off\n");
            Line(text, "stored_disable", Bool(stored));
            Line(text, "after_constructor", Bool(afterConstructor));
            Line(text, "after_region_loaded", Bool(scene.PhysicsEnabled));
            Line(text, "stored_disable_after", Bool(scene.RegionInfo.RegionSettings.DisablePhysics));
            text.Append("initialise not_called\n");
        }
        finally
        {
            Quiet(scene);
        }
    }

    static void EstateWithoutCommands(StringBuilder text)
    {
        Scene scene = null;
        try
        {
            scene = OpenScene("EstateStored", false);
            bool before = scene.PhysicsEnabled;
            bool scriptsBefore = scene.ScriptsEnabled;
            InvokeEstate(scene, true);
            text.Append("case estate-without-commands\n");
            Line(text, "physics_before", Bool(before));
            text.Append("commands absent\n");
            text.Append("disable_physics true\n");
            Line(text, "physics_after", Bool(scene.PhysicsEnabled));
            Line(text, "stored_disable", Bool(scene.RegionInfo.RegionSettings.DisablePhysics));
            Line(text, "scripts_enabled", Bool(scene.ScriptsEnabled));
            Line(text, "scripts_before", Bool(scriptsBefore));
        }
        finally
        {
            Quiet(scene);
        }
    }

    static void EstateWithCommands(StringBuilder text)
    {
        Scene scene = null;
        try
        {
            scene = OpenScene("EstateOff", false);
            var commands = new SceneCommandsModule();
            commands.AddRegion(scene);
            bool before = scene.PhysicsEnabled;
            var physics = new RecordingPhysics();
            physics.PendingRays = RaysBefore;
            physics.Pose = PoseBefore;
            scene.PhysicsScene = physics;
            CountingGroup group = ScheduleGroup(scene);
            CountingPresence presence = SchedulePresence(scene);
            InvokeEstate(scene, true);
            int raysBeforeFrame = physics.PendingRays;
            int poseBeforeFrame = physics.Pose;
            scene.Update(1);
            text.Append("case estate-with-commands\n");
            Line(text, "physics_before", Bool(before));
            text.Append("commands present\n");
            text.Append("disable_physics true\n");
            Line(text, "physics_after", Bool(scene.PhysicsEnabled));
            Line(text, "stored_disable", Bool(scene.RegionInfo.RegionSettings.DisablePhysics));
            Line(text, "scripts_enabled", Bool(scene.ScriptsEnabled));
            text.Append("case frame-off\n");
            text.Append("trigger estate-with-commands\n");
            Line(text, "physics_enabled", Bool(scene.PhysicsEnabled));
            Line(text, "scene_frame", scene.Frame.ToString(CultureInfo.InvariantCulture));
            Line(text, "simulate_calls", physics.SimulateCalls.ToString(CultureInfo.InvariantCulture));
            Line(text, "physics_steps", physics.Steps.ToString(CultureInfo.InvariantCulture));
            Line(text, "object_updates", group.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "presence_updates", presence.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "pending_rays", physics.PendingRays.ToString(CultureInfo.InvariantCulture));
            Line(text, "pose", physics.Pose.ToString(CultureInfo.InvariantCulture));
            Line(text, "rays_before", raysBeforeFrame.ToString(CultureInfo.InvariantCulture));
            Line(text, "pose_before", poseBeforeFrame.ToString(CultureInfo.InvariantCulture));
        }
        finally
        {
            Quiet(scene);
        }
    }

    static void ConsoleKey(StringBuilder text, string name, string token)
    {
        Scene scene = null;
        try
        {
            scene = OpenScene(name, false);
            var commands = new SceneCommandsModule();
            commands.AddRegion(scene);
            bool before = scene.PhysicsEnabled;
            bool parsed = bool.TryParse(token, out bool enable);
            commands.SetSceneDebugOptions(new Dictionary<string, string> { { "physics", token } });
            text.Append("case ").Append(name).Append('\n');
            Line(text, "physics_before", Bool(before));
            Line(text, "token", token);
            Line(text, "parsed", Bool(parsed));
            if (parsed)
                Line(text, "parsed_value", Bool(enable));
            Line(text, "physics_after", Bool(scene.PhysicsEnabled));
        }
        finally
        {
            Quiet(scene);
        }
    }

    static void FrameOn(StringBuilder text)
    {
        Scene scene = null;
        try
        {
            scene = OpenScene("FrameOn", false);
            var physics = new RecordingPhysics();
            physics.PendingRays = RaysBefore;
            physics.Pose = PoseBefore;
            scene.PhysicsScene = physics;
            CountingGroup group = ScheduleGroup(scene);
            CountingPresence presence = SchedulePresence(scene);
            scene.Update(1);
            text.Append("case frame-on\n");
            text.Append("trigger none\n");
            Line(text, "physics_enabled", Bool(scene.PhysicsEnabled));
            Line(text, "scene_frame", scene.Frame.ToString(CultureInfo.InvariantCulture));
            Line(text, "simulate_calls", physics.SimulateCalls.ToString(CultureInfo.InvariantCulture));
            Line(text, "physics_steps", physics.Steps.ToString(CultureInfo.InvariantCulture));
            Line(text, "object_updates", group.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "presence_updates", presence.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "pending_rays", physics.PendingRays.ToString(CultureInfo.InvariantCulture));
            Line(text, "pose", physics.Pose.ToString(CultureInfo.InvariantCulture));
        }
        finally
        {
            Quiet(scene);
        }
    }

    /// <summary>
    /// Disable through the estate request, hold the ray and the pose across that
    /// frame, then enable through the same request. The next Update simulates.
    /// </summary>
    static void EstateReenable(StringBuilder text)
    {
        Scene scene = null;
        try
        {
            scene = OpenScene("EstateOn", false);
            var commands = new SceneCommandsModule();
            commands.AddRegion(scene);
            var physics = new RecordingPhysics();
            physics.PendingRays = RaysBefore;
            physics.Pose = PoseBefore;
            scene.PhysicsScene = physics;
            CountingGroup group = ScheduleGroup(scene);
            CountingPresence presence = SchedulePresence(scene);
            InvokeEstate(scene, true);
            scene.Update(1);
            InvokeEstate(scene, false);
            int raysHeld = physics.PendingRays;
            int poseHeld = physics.Pose;
            bool enabled = scene.PhysicsEnabled;
            scene.Update(1);
            text.Append("case estate-reenable\n");
            text.Append("trigger estate\n");
            text.Append("commands present\n");
            Line(text, "physics_enabled", Bool(enabled));
            Line(text, "rays_held", raysHeld.ToString(CultureInfo.InvariantCulture));
            Line(text, "pose_held", poseHeld.ToString(CultureInfo.InvariantCulture));
            Line(text, "scene_frame", scene.Frame.ToString(CultureInfo.InvariantCulture));
            Line(text, "simulate_calls", physics.SimulateCalls.ToString(CultureInfo.InvariantCulture));
            Line(text, "physics_steps", physics.Steps.ToString(CultureInfo.InvariantCulture));
            Line(text, "object_updates", group.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "presence_updates", presence.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "pending_rays", physics.PendingRays.ToString(CultureInfo.InvariantCulture));
            Line(text, "pose", physics.Pose.ToString(CultureInfo.InvariantCulture));
        }
        finally
        {
            Quiet(scene);
        }
    }

    /// <summary>
    /// The console physics key turns the flag off and then on. The Update after
    /// the on token is the simulate.
    /// </summary>
    static void ConsoleReenable(StringBuilder text)
    {
        Scene scene = null;
        try
        {
            scene = OpenScene("ConsoleOn", false);
            var commands = new SceneCommandsModule();
            commands.AddRegion(scene);
            var physics = new RecordingPhysics();
            physics.PendingRays = RaysBefore;
            physics.Pose = PoseBefore;
            scene.PhysicsScene = physics;
            CountingGroup group = ScheduleGroup(scene);
            CountingPresence presence = SchedulePresence(scene);
            commands.SetSceneDebugOptions(new Dictionary<string, string> { { "physics", "false" } });
            scene.Update(1);
            commands.SetSceneDebugOptions(new Dictionary<string, string> { { "physics", "True" } });
            int raysHeld = physics.PendingRays;
            int poseHeld = physics.Pose;
            bool enabled = scene.PhysicsEnabled;
            scene.Update(1);
            text.Append("case console-reenable\n");
            text.Append("trigger console\n");
            text.Append("token True\n");
            Line(text, "physics_enabled", Bool(enabled));
            Line(text, "rays_held", raysHeld.ToString(CultureInfo.InvariantCulture));
            Line(text, "pose_held", poseHeld.ToString(CultureInfo.InvariantCulture));
            Line(text, "scene_frame", scene.Frame.ToString(CultureInfo.InvariantCulture));
            Line(text, "simulate_calls", physics.SimulateCalls.ToString(CultureInfo.InvariantCulture));
            Line(text, "physics_steps", physics.Steps.ToString(CultureInfo.InvariantCulture));
            Line(text, "object_updates", group.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "presence_updates", presence.Updates.ToString(CultureInfo.InvariantCulture));
            Line(text, "pending_rays", physics.PendingRays.ToString(CultureInfo.InvariantCulture));
            Line(text, "pose", physics.Pose.ToString(CultureInfo.InvariantCulture));
        }
        finally
        {
            Quiet(scene);
        }
    }

    internal static Scene OpenScene(string name, bool disablePhysics)
    {
        var info = new RegionInfo();
        info.RegionName = name;
        info.RegionID = new UUID("00000000-0000-0000-0000-0000000000a1");
        info.ServerURI = Host;
        var settings = new RegionSettings
        {
            DisablePhysics = disablePhysics,
            DisableScripts = false,
            TerrainTexture1 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_1,
            TerrainTexture2 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_2,
            TerrainTexture3 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_3,
            TerrainTexture4 = RegionSettings.DEFAULT_TERRAIN_TEXTURE_4,
            TerrainPBR1 = RegionSettings.DEFAULT_TERRAIN_PBR_1,
            TerrainPBR2 = RegionSettings.DEFAULT_TERRAIN_PBR_2,
            TerrainPBR3 = RegionSettings.DEFAULT_TERRAIN_PBR_3,
            TerrainPBR4 = RegionSettings.DEFAULT_TERRAIN_PBR_4
        };
        ISimulationDataService store = StoreFor(settings);
        IConfigSource config = new IniConfigSource(new StringReader("[Oracle]\nQuiet = true\n"));
        var scene = new Scene(info, new AgentCircuitManager(), store, null, config, "oracle");
        Quiet(scene);
        PropertyInfo frameTime = typeof(Scene).GetProperty("FrameTime");
        MethodInfo setFrame = frameTime == null ? null : frameTime.GetSetMethod(true);
        if (setFrame == null)
            throw new InvalidOperationException("FrameTime has no setter");
        // The enable gate reads m_physicsEnabled. Zero frame time skips the sleep.
        setFrame.Invoke(scene, new object[] { 0f });
        return scene;
    }

    static ISimulationDataService StoreFor(RegionSettings settings)
    {
        object created = DispatchProxy.Create<ISimulationDataService, RegionSettingsStore>();
        var store = (RegionSettingsStore)created;
        store.Settings = settings;
        return (ISimulationDataService)created;
    }

    static void InvokeEstate(Scene scene, bool disablePhysics)
    {
        var module = new EstateManagementModule();
        PropertyInfo sceneProp = typeof(EstateManagementModule).GetProperty("Scene");
        MethodInfo setScene = sceneProp == null ? null : sceneProp.GetSetMethod(true);
        if (setScene == null)
            throw new InvalidOperationException("Estate Scene has no setter");
        setScene.Invoke(module, new object[] { scene });
        MethodInfo handler = typeof(EstateManagementModule).GetMethod(
            "HandleEstateDebugRegionRequest", BindingFlags.Instance | BindingFlags.NonPublic);
        if (handler == null)
            throw new InvalidOperationException("HandleEstateDebugRegionRequest is missing");
        try
        {
            handler.Invoke(module, new object[] { null, UUID.Zero, UUID.Zero, false, false, disablePhysics });
        }
        finally
        {
            FieldInfo timerField = typeof(EstateManagementModule).GetField(
                "m_regionChangeTimer", BindingFlags.Instance | BindingFlags.NonPublic);
            if (timerField != null && timerField.GetValue(module) is System.Timers.Timer timer)
            {
                timer.Stop();
                timer.Dispose();
            }
        }
    }

    static CountingGroup ScheduleGroup(Scene scene)
    {
        var group = new CountingGroup();
        FieldInfo listField = typeof(SceneGraph).GetField("m_updateList", BindingFlags.Instance | BindingFlags.NonPublic);
        if (listField == null)
            throw new InvalidOperationException("m_updateList is missing");
        object list = listField.GetValue(scene.SceneGraph);
        if (list is not IDictionary updates)
            throw new InvalidOperationException("m_updateList is not a dictionary");
        // The parameterless group has no root part. The update list keys the slot; Update does not read it.
        updates[new UUID("00000000-0000-0000-0000-0000000000b1")] = group;
        return group;
    }

    static CountingPresence SchedulePresence(Scene scene)
    {
        object created = RuntimeHelpers.GetUninitializedObject(typeof(CountingPresence));
        if (created is not CountingPresence presence)
            throw new InvalidOperationException("presence was not constructed");
        GC.SuppressFinalize(presence);
        FieldInfo mapField = typeof(SceneGraph).GetField("m_scenePresenceMap", BindingFlags.Instance | BindingFlags.NonPublic);
        FieldInfo cacheField = typeof(SceneGraph).GetField("m_scenePresenceList", BindingFlags.Instance | BindingFlags.NonPublic);
        if (mapField == null)
            throw new InvalidOperationException("m_scenePresenceMap is missing");
        object map = mapField.GetValue(scene.SceneGraph);
        if (map is not IDictionary presences)
            throw new InvalidOperationException("m_scenePresenceMap is not a dictionary");
        presences[new UUID("00000000-0000-0000-0000-0000000000c1")] = presence;
        if (cacheField != null)
            cacheField.SetValue(scene.SceneGraph, null);
        return presence;
    }

    static void Quiet(Scene scene)
    {
        if (scene == null)
            return;
        if (scene.StatsReporter != null)
            scene.StatsReporter.Close();
        FieldInfo watch = typeof(Scene).GetField("m_timerWatchdog", BindingFlags.Instance | BindingFlags.NonPublic);
        if (watch != null && watch.GetValue(scene) is System.Timers.Timer timer)
        {
            timer.Stop();
            timer.Dispose();
        }
    }

    static void Line(StringBuilder text, string key, string value)
    {
        text.Append(key).Append(' ').Append(value).Append('\n');
    }

    static string Bool(bool value)
    {
        return value ? "true" : "false";
    }

    sealed class CountingGroup : SceneObjectGroup
    {
        internal int Updates;

        public override void Update()
        {
            Updates++;
        }
    }

    sealed class CountingPresence : ScenePresence
    {
        internal int Updates;

        // GetUninitializedObject does not run this. The base has no parameterless constructor.
        public CountingPresence() : base(null, null, null, PresenceType.User)
        {
        }

        public override void Update()
        {
            Updates++;
        }
    }
}

/// <summary>Returns the stored region settings. Other storage calls are not used.</summary>
public class RegionSettingsStore : DispatchProxy
{
    internal RegionSettings Settings;

    protected override object Invoke(MethodInfo targetMethod, object[] args)
    {
        if (targetMethod == null)
            return null;
        if (targetMethod.Name == "LoadRegionSettings")
            return Settings;
        if (targetMethod.Name == "GetExtra")
            return new Dictionary<string, string>();
        if (targetMethod.ReturnType == typeof(void))
            return null;
        if (targetMethod.ReturnType.IsValueType)
            return Activator.CreateInstance(targetMethod.ReturnType);
        return null;
    }
}

/// <summary>
/// Counts Simulate. A call drains the pending ray and publishes the next pose.
/// The scene's enable flag decides whether Update reaches this method.
/// </summary>
sealed class RecordingPhysics : PhysicsScene
{
    internal int PendingRays;
    internal int Pose;
    internal int SimulateCalls;
    internal int Steps;

    public override PhysicsActor AddAvatar(string avName, Vector3 position, Vector3 velocity, Vector3 size, bool isFlying)
    {
        return null;
    }

    public override void RemoveAvatar(PhysicsActor actor)
    {
    }

    public override void RemovePrim(PhysicsActor prim)
    {
    }

    public override PhysicsActor AddPrimShape(string primName, PrimitiveBaseShape pbs, Vector3 position, Vector3 size, Quaternion rotation, bool isPhysical, uint localid)
    {
        return null;
    }

    public override float Simulate(float timeStep)
    {
        SimulateCalls++;
        Steps++;
        PendingRays = 0;
        Pose++;
        return 1f;
    }

    public override void SetTerrain(float[] heightMap)
    {
    }

    public override void SetWaterLevel(float baseheight)
    {
    }

    public override void DeleteTerrain()
    {
    }

    public override void Dispose()
    {
    }

    public override Dictionary<uint, float> GetTopColliders()
    {
        return new Dictionary<uint, float>();
    }
}
