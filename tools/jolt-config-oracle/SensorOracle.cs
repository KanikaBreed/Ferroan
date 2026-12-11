// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Calls the pinned SensorTest (JoltScene.cs 963-994) through
// HandleJoltConsole (665-687, 768-772) and records the console text and
// the backend calls: FirstRootAvatar (911-917), the two OverlapSphere
// queries with the Avatar filter (973, 978), the TryGetBodyState identity
// loop (976, 981) and the 32-slot window (972). The presence and the
// backend answers are scripted; the decision code is the pin's. One case
// walks a child agent ahead of the root, so the recorded subject is the
// pin's own selection over the order Scene.GetScenePresences answers
// (Scene.cs 5659, SceneGraph.cs 963-985). The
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
    const string ChildName = "SensorChild";
    static readonly Vector3 AvatarPos = new(128.5f, 256.25f, 30f);

    /// <summary>
    /// The child agent's own identity and position, different from the root's
    /// on every field the handler reads, so a run that addressed the child
    /// would record a different name, a different LocalId and different query
    /// centres.
    /// </summary>
    const uint ChildLocalId = 9;
    static readonly Vector3 ChildPos = new(64.25f, 32.5f, 12f);

    /// <summary>
    /// The <c>m_scenePresenceMap</c> keys, in the order the runs add their
    /// presences. <c>GetScenePresences</c> builds the walked list from
    /// <c>m_scenePresenceMap.Values</c> (SceneGraph.cs 975), so the key order
    /// is the order <c>FirstRootAvatar</c> (911-917) walks; <c>Walked</c>
    /// reads that order back and stops if the scene walked it differently.
    /// </summary>
    static readonly string[] PresenceKeys =
    {
        "00000000-0000-0000-0000-000000000000",
        "00000000-0000-0000-0000-0000000000d1",
        "00000000-0000-0000-0000-0000000000d2",
    };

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
        // The child agent is walked first and is still not the subject. The
        // only near hit resolves to the child's LocalId, so a selection that
        // took the first walked presence would name the child, cast from the
        // child's position and find the marker, where the pin addresses the
        // root and finds nothing.
        {
            var run = new Run("child-first", "SensorChildFirst");
            run.AddPresence(new Presence(ChildName, ChildLocalId, ChildPos, 0, true));
            run.AddPresence();
            run.ScriptNear(Hits((101, ChildLocalId)));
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
        internal readonly List<Presence> Presences = new();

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

        internal void AddPresence() =>
            AddPresence(new Presence(AvatarName, 7, AvatarPos, ParentId, Child));

        /// <summary>
        /// Adds one presence to the scene, in the order given. The scene walks
        /// them in that order (<see cref="PresenceKeys"/>), so a run that adds
        /// a child agent first records a scene whose first walked presence is
        /// not a root.
        /// </summary>
        internal void AddPresence(Presence presence)
        {
            int index = Presences.Count;
            if (index >= PresenceKeys.Length)
                throw new InvalidOperationException(
                    "this run adds more presences than PresenceKeys names");
            AddPresenceTo(
                OpenSim,
                NewPresence(
                    OpenSim,
                    presence.Name,
                    presence.LocalId,
                    presence.Position,
                    presence.ParentId,
                    presence.Child),
                new UUID(PresenceKeys[index]));
            Presences.Add(presence);
            PresenceAdded = true;
        }

        /// <summary>
        /// The presences in the order the pin walks them:
        /// <c>Scene.GetScenePresences</c> (Scene.cs 5659) answers the list
        /// <c>SceneGraph</c> builds from <c>m_scenePresenceMap.Values</c>
        /// (SceneGraph.cs 963-985), and <c>FirstRootAvatar</c> (911-917) takes
        /// the first that is not a child agent. The recording names that order
        /// rather than the order this file inserted, and a scene that walked
        /// them differently would record a case that proves nothing about the
        /// selection, so it stops here.
        /// </summary>
        internal List<Presence> Walked()
        {
            var walked = new List<Presence>();
            if (OpenSim is not null)
            {
                var byId = new Dictionary<uint, Presence>();
                foreach (Presence presence in Presences)
                    byId[presence.LocalId] = presence;
                foreach (ScenePresence presence in OpenSim.GetScenePresences())
                {
                    if (!byId.TryGetValue(presence.LocalId, out Presence match))
                        throw new InvalidOperationException(
                            $"the scene walked presence {presence.LocalId}, which this run did not add");
                    walked.Add(match);
                }
            }
            if (walked.Count != Presences.Count)
                throw new InvalidOperationException(
                    $"the scene walked {walked.Count} presence(s); this run added {Presences.Count}");
            for (int index = 0; index < walked.Count; index++)
            {
                if (walked[index].LocalId != Presences[index].LocalId)
                    throw new InvalidOperationException(
                        $"the scene walked {walked[index].Name} before {Presences[index].Name}; "
                        + "the recording names the order the pin walks, so the run adds them in that order");
            }
            return walked;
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

    /// <summary>
    /// One scripted presence: the fields <c>FirstRootAvatar</c> (911-917)
    /// selects on and the handler speaks of the presence it selected
    /// (ScenePresence.cs 1001, 1006; JoltScene.cs 967, 969).
    /// </summary>
    internal sealed record Presence(
        string Name,
        uint LocalId,
        Vector3 Position,
        uint ParentId,
        bool Child);

    static void AppendRun(StringBuilder calls, Run run)
    {
        calls.Append("case ").Append(run.Name).Append('\n');
        calls.Append("console ").Append(run.RegionScoped ? "region" : "root").Append('\n');
        calls.Append("scene ").Append(run.SceneNull ? "null" : run.PresenceAdded ? "present" : "empty").Append('\n');
        // One line per presence, in the order the pin walked them, so the
        // replay hands the same selection the same presences.
        List<Presence> walked = run.Walked();
        if (walked.Count == 0)
            calls.Append("avatar none\n");
        else
            foreach (Presence presence in walked)
                calls.Append("avatar ").Append(presence.Name).Append(' ')
                    .Append(presence.LocalId.ToString(CultureInfo.InvariantCulture)).Append(' ')
                    .Append(Hex(presence.Position.X)).Append(' ')
                    .Append(Hex(presence.Position.Y)).Append(' ')
                    .Append(Hex(presence.Position.Z)).Append(" child ")
                    .Append(presence.Child ? "1" : "0").Append(" parent ")
                    .Append(presence.ParentId.ToString(CultureInfo.InvariantCulture)).Append('\n');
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

    static void AddPresenceTo(Scene scene, ScenePresence presence, UUID key)
    {
        Dictionary<UUID, ScenePresence> map =
            (Dictionary<UUID, ScenePresence>)typeof(SceneGraph)
                .GetField("m_scenePresenceMap", BindingFlags.Instance | BindingFlags.NonPublic)!
                .GetValue(scene.SceneGraph)!;
        map[key] = presence;
        // GetScenePresences builds the list lazily from the map (SceneGraph.cs
        // 963-975); a list built before this injection would stay stale.
        typeof(SceneGraph).GetField("m_scenePresenceList", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(scene.SceneGraph, null);
    }

    static string Hex(float value) =>
        BitConverter.ToInt32(BitConverter.GetBytes(value), 0).ToString("X8", CultureInfo.InvariantCulture);
}