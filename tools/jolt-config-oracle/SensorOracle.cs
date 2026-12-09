// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Calls the pinned SensorTest (JoltScene.cs 963-994) through
// HandleJoltConsole (665-687, 768-772) and records the console text and
// the backend calls: FirstRootAvatar (911-917), the two OverlapSphere
// queries with the Avatar filter (973, 978), the TryGetBodyState identity
// loop (976, 981) and the 32-slot window (972). The presence and the
// backend answers are scripted; the decision code is the pin's. The
// seated avatar is the ParentID of ScenePresence.cs 1006 and 1019. No
// wall-clock field is in the text, so none is masked. Jolt stays
// unloaded: the recording backend scripts the two reads and every other
// method stays unexpected.
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

static class SensorOracle
{
    const string Region = "North";
    const string AvatarName = "SensorWalk";
    static readonly Vector3 AvatarPos = new(128.5f, 256.25f, 30f);

    internal readonly record struct Texts(string Calls, string Result);

    internal static Texts Capture()
    {
        CultureInfo culture = CultureInfo.CurrentCulture;
        CultureInfo ui = CultureInfo.CurrentUICulture;
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentUICulture = CultureInfo.InvariantCulture;
        ICommandConsole previous = MainConsole.Instance;
        try
        {
            Texts first = Build();
            Texts second = Build();
            if (first != second)
                throw new InvalidOperationException("sensor text differed between two reads");
            return first;
        }
        finally
        {
            CultureInfo.CurrentCulture = culture;
            CultureInfo.CurrentUICulture = ui;
            MainConsole.Instance = previous;
        }
    }

    static Texts Build()
    {
        var calls = new StringBuilder();
        calls.Append("format 1\n");
        calls.Append("source JoltScene.cs 963-994\n");
        calls.Append("marker JoltScene.cs 911-917\n");
        calls.Append("dispatch JoltScene.cs 665-687\n");
        calls.Append("window 32\n");
        calls.Append("filter Avatar\n");
        var cases = new List<(string Name, string Body)>();

        // The dispatch reads _backend once (674-675) and answers before the
        // stamp (686-687), so a region-scoped run has no stamp either.
        {
            var run = new Run("no-backend", "SensorNoBackend", backendNull: true);
            run.AddPresence();
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }

        // FirstRootAvatar (911-917): a scene with no presence, a null scene
        // and a child-agent-only scene all answer the missing subject.
        {
            var run = new Run("no-avatar", "SensorNoAvatar");
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }
        {
            var run = new Run("no-scene", "SensorNoScene", sceneNull: true);
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }
        {
            var run = new Run("child-only", "SensorChildOnly");
            run.Child = true;
            run.AddPresence();
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }

        // The identity loop: an early marker, an unrelated hit, a hit whose
        // body state is gone and the marker, in that order. The loop does
        // not break, so every hit resolves and the last match stores its
        // user data.
        {
            var run = new Run("pass-walking", "SensorPass");
            run.AddPresence();
            run.ScriptNear(Hits((104, 7u), (101, 9u), (102, null), (103, 7u)));
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }
        {
            var run = new Run("fail-walking", "SensorFail");
            run.AddPresence();
            run.ScriptNear(Hits((101, 9u)));
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }

        // The verdict order: seated with no marker is the note, and a
        // marker found near but not far is the PASS even when seated.
        {
            var run = new Run("seated-note", "SensorSeated");
            run.ParentId = 42;
            run.AddPresence();
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }
        {
            var run = new Run("seated-marker", "SensorSeatedMarker");
            run.ParentId = 42;
            run.AddPresence();
            run.ScriptNear(Hits((101, 7u)));
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }
        {
            var run = new Run("far-also", "SensorFarAlso");
            run.AddPresence();
            run.ScriptNear(Hits((101, 7u)));
            // The far loop does not break either: the marker is first and a
            // second hit still resolves.
            run.ScriptFar(Hits((201, 7u), (202, 9u)));
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }

        // The window (972): forty unique bodies, the marker thirty-fifth.
        // CollectUniqueBodies writes the first thirty-two and truncates
        // silently, so the console says 32 and the marker is not found.
        {
            var run = new Run("over-window", "SensorOverWindow");
            run.AddPresence();
            var near = new List<RecordingBackend.SensorHit>();
            for (uint handle = 200; handle < 240; handle++)
                near.Add(new RecordingBackend.SensorHit(handle, handle == 234 ? 7u : 9u));
            run.ScriptNear(near.ToArray());
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }

        // The stamp belongs to the root prompt (686-687). A console scoped
        // to this region gets the same handler text without it.
        {
            var run = new Run("region-scoped", "SensorRegionScoped");
            run.AddPresence();
            run.ScriptNear(Hits((101, 9u), (102, null), (103, 7u)));
            run.RegionScoped = true;
            cases.Add((run.Name, run.Handle()));
            AppendRun(calls, run);
        }

        return new Texts(calls.ToString(), Format(cases));
    }

    /// <summary>
    /// One recorded run: a scene, an optional presence, an optional scripted
    /// backend, and the console text the pinned handler spoke.
    /// </summary>
    sealed class Run
    {
        internal string Name;
        internal string SceneName;
        internal bool SceneNull;
        internal bool BackendNull;
        internal bool RegionScoped;
        internal bool Child;
        internal uint ParentId;
        internal Scene OpenSim;
        internal JoltScene Jolt;
        internal CapturingConsole Console = new();
        internal RecordingBackend Backend;
        internal bool PresenceAdded;

        internal Run(string name, string sceneName, bool sceneNull = false, bool backendNull = false)
        {
            Name = name;
            SceneName = sceneName;
            SceneNull = sceneNull;
            BackendNull = backendNull;
            Jolt = NewScene();
            OpenSim = OpenQuiet(sceneName);
            if (!SceneNull)
                SetScene(Jolt, OpenSim);
            Backend = new RecordingBackend { RecordSensor = true };
            if (!BackendNull)
                SetBackend(Jolt, Backend);
        }

        internal void AddPresence()
        {
            AddPresenceTo(OpenSim, NewPresence(OpenSim, AvatarName, 7, AvatarPos, ParentId, Child));
            PresenceAdded = true;
        }

        internal void ScriptNear(RecordingBackend.SensorHit[] hits) => Backend.SensorScripts.Add(hits);

        internal void ScriptFar(RecordingBackend.SensorHit[] hits) => Backend.SensorScripts.Add(hits);

        /// <summary>
        /// Speaks `jolt sensortest` and returns the console text. The
        /// presence must be added and the scripts set before this runs.
        /// </summary>
        internal string Handle()
        {
            if (RegionScoped)
                Console.Scene = OpenSim;
            MainConsole.Instance = Console;
            Console.Clear();
            MethodInfo method = typeof(JoltScene).GetMethod(
                "HandleJoltConsole", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("HandleJoltConsole was not found");
            method.Invoke(Jolt, new object[] { "Physics", new[] { "jolt", "sensortest" } });
            return string.Join("\n", Console.Lines);
        }
    }

    static void AppendRun(StringBuilder calls, Run run)
    {
        calls.Append("case ").Append(run.Name).Append('\n');
        calls.Append("console ").Append(run.RegionScoped ? "region" : "root").Append('\n');
        calls.Append("scene ").Append(run.SceneNull ? "null" : run.PresenceAdded ? "present" : "empty").Append('\n');
        if (run.PresenceAdded)
            calls.Append("avatar ").Append(AvatarName).Append(' ')
                .Append(7.ToString(CultureInfo.InvariantCulture)).Append(' ')
                .Append(Hex(AvatarPos.X)).Append(' ')
                .Append(Hex(AvatarPos.Y)).Append(' ')
                .Append(Hex(AvatarPos.Z)).Append(" child ")
                .Append(run.Child ? "1" : "0").Append(" parent ")
                .Append(run.ParentId.ToString(CultureInfo.InvariantCulture)).Append('\n');
        else
            calls.Append("avatar none\n");
        if (run.BackendNull)
        {
            calls.Append("backend none\n");
            return;
        }
        calls.Append("backend scripted\n");
        RecordingBackend backend = run.Backend;
        calls.Append("script near").Append(Script(0)).Append('\n');
        calls.Append("script far").Append(Script(1)).Append('\n');
        foreach (string call in backend.SensorLog)
            calls.Append("call ").Append(call).Append('\n');

        string Script(int index)
        {
            if (index >= backend.SensorScripts.Count)
                return string.Empty;
            var text = new StringBuilder();
            foreach (RecordingBackend.SensorHit hit in backend.SensorScripts[index])
            {
                text.Append(' ').Append(hit.Handle.ToString(CultureInfo.InvariantCulture)).Append(':');
                text.Append(hit.UserData.HasValue
                    ? hit.UserData.Value.ToString("X8", CultureInfo.InvariantCulture)
                    : "gone");
            }
            return text.ToString();
        }
    }

    static string Format(List<(string Name, string Body)> cases)
    {
        var body = new StringBuilder();
        body.Append("format 1\n");
        body.Append("source JoltScene.cs 963-994\n");
        body.Append("dispatch JoltScene.cs 665-687\n");
        body.Append("marker JoltScene.cs 911-917\n");
        body.Append("window 32\n");
        body.Append("filter Avatar\n");
        body.Append("radius 5\n");
        body.Append("native not_called\n");
        body.Append("clock none\n");
        foreach (var item in cases)
        {
            byte[] raw = Encoding.UTF8.GetBytes(item.Body);
            body.Append("case ").Append(item.Name).Append(' ')
                .Append(raw.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
            body.Append(item.Body);
            body.Append('\n');
        }
        string payload = body.ToString();
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(payload)));
        return payload + "digest " + digest + "\n";
    }

    static RecordingBackend.SensorHit[] Hits(params (uint Handle, uint? UserData)[] hits)
    {
        var scripted = new RecordingBackend.SensorHit[hits.Length];
        for (int i = 0; i < hits.Length; i++)
            scripted[i] = new RecordingBackend.SensorHit(hits[i].Handle, hits[i].UserData);
        return scripted;
    }

    static JoltScene NewScene()
    {
        var scene = new JoltScene();
        typeof(JoltScene).GetProperty("RegionName")!.GetSetMethod(true)!
            .Invoke(scene, new object[] { Region });
        return scene;
    }

    static Scene OpenQuiet(string name)
    {
        Scene scene = PhysicsEnabledOracle.OpenScene(name, false);
        PhysicsEnabledOracle.Quiet(scene);
        return scene;
    }

    static void SetScene(JoltScene jolt, Scene scene)
    {
        typeof(JoltScene).GetField("_scene", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(jolt, scene);
    }

    static void SetBackend(JoltScene jolt, IPhysicsBackend backend)
    {
        typeof(JoltScene).GetField("_backend", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(jolt, backend);
    }

    /// <summary>
    /// A presence the constructor does not build: the fields
    /// <c>AbsolutePosition</c>, <c>Name</c>, <c>LocalId</c>,
    /// <c>IsChildAgent</c> and <c>ParentID</c> read are the ones set here
    /// (ScenePresence.cs 784-822, 1001, 1006, 1019; EntityBase.cs 43-101).
    /// </summary>
    static ScenePresence NewPresence(Scene scene, string name, uint localId, Vector3 pos, uint parentId, bool child)
    {
        var presence = (ScenePresence)RuntimeHelpers.GetUninitializedObject(typeof(ScenePresence));
        GC.SuppressFinalize(presence);
        typeof(EntityBase).GetField("m_scene", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(presence, scene);
        typeof(EntityBase).GetField("m_localId", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(presence, localId);
        typeof(EntityBase).GetField("m_pos", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(presence, pos);
        presence.IsChildAgent = child;
        presence.ParentID = parentId;
        presence.Name = name;
        return presence;
    }

    static void AddPresenceTo(Scene scene, ScenePresence presence)
    {
        Dictionary<UUID, ScenePresence> map =
            (Dictionary<UUID, ScenePresence>)typeof(SceneGraph)
                .GetField("m_scenePresenceMap", BindingFlags.Instance | BindingFlags.NonPublic)!
                .GetValue(scene.SceneGraph)!;
        map[UUID.Zero] = presence;
        // GetScenePresences builds the list lazily from the map (SceneGraph.cs
        // 963-975); a list built before this injection would stay stale.
        typeof(SceneGraph).GetField("m_scenePresenceList", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(scene.SceneGraph, null);
    }

    static string Hex(float value) =>
        BitConverter.ToInt32(BitConverter.GetBytes(value), 0).ToString("X8", CultureInfo.InvariantCulture);
}