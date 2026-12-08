// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The script oracle (P4.19). A real Phlox engine on a Tranquillity test scene,
// through the pin's Tests/InWorldz.Phlox.Tests/SchedulerHarness.cs, with DoWork
// pumped by hand. It records three runs:
//
//   default.txt  Constants.DefaultScriptText rezzed in one prim: the events
//                the script ran, what it said, the chat each viewer got from
//                the pin's ChatModule, and the datagram the pin's
//                LLClientView.SendChatMessage makes of each of those calls.
//   flood.txt    A script asleep in state_entry, then 70 posts (touch_start
//                mixed with timer and on_rez): which posts were queued, which
//                were dropped, and the queue the script is left with.
//   detect.txt   P4.5's detect script (P4.19a): a touch through the scene's own
//                grab path and the script's own link message, and the detect
//                record each posted event carries, beside what the script's
//                llDetected* getters read of it.
//
// digest.txt is SHA-256 of default.txt, flood.txt and detect.txt joined.
// --yengine stands YEngine up first, as a region running both engines does; the
// files must not change.

using System.Collections;
using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text;
using InWorldz.Phlox.Tests;
using InWorldz.Phlox.Types;
using InWorldz.Phlox.VM;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.Avatar.Chat;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;
using TokenBucket = OpenSim.Region.ClientStack.LindenUDP.TokenBucket;

namespace Ferroan.ScriptOracle;

internal static class Program
{
    // The fields the Rust compare places its prim and viewers with.
    private static readonly UUID Source = new("00000000-0000-0000-0000-000000001111");
    private static readonly UUID Owner = new("00000000-0000-0000-0000-000000002222");
    private static readonly UUID NearId = new("00000000-0000-0000-0000-000000003333");
    private static readonly UUID FarId = new("00000000-0000-0000-0000-000000004444");
    private const string PrimName = "Prim";
    private static readonly Vector3 PrimAt = new(12.5f, 40f, 23f);
    private static readonly Vector3 NearAt = new(12.5f, 50f, 23f);
    private static readonly Vector3 FarAt = new(100f, 200f, 23f);

    // The detect run's toucher (P4.19a): a presence the scene knows, so the touch
    // record's key and owner are its agent id and its name and group are the
    // presence's (Helpers.cs Populate, PhloxEngine.cs BuildTouchDetectParams).
    private static readonly UUID ToucherId = new("00000000-0000-0000-0000-000000005555");
    private static readonly Vector3 ToucherAt = new(12.5f, 45f, 23f);

    private const string FloodScript =
        "default\n{\n    state_entry()\n    {\n        llSleep(600.0);\n    }\n"
        + "    touch_start(integer n)\n    {\n    }\n"
        + "    timer()\n    {\n    }\n"
        + "    on_rez(integer p)\n    {\n    }\n}\n";

    // P4.5's detect script (P4.19a): what a touch carries and what a link message
    // carries. touch_start reads index 0 of the one record the touch posted; the
    // script then messages itself, and link_message reads index 0 of the empty
    // array the message posted, which is out of range (GetDetect, LSLSystemAPI.cs
    // 5196-5211, answers TOUCH_INVALID_FACE and TOUCH_INVALID_TEXCOORD there).
    private const string DetectScript =
        "// P4.5's detect script: what a touch carries and what a link message carries.\n"
        + "default\n{\n"
        + "    touch_start(integer num_detected)\n    {\n"
        + "        llSay(0, \"touch key \" + llDetectedKey(0));\n"
        + "        llSay(0, \"touch owner \" + llDetectedOwner(0));\n"
        + "        llSay(0, \"touch linknum \" + (string)llDetectedLinkNumber(0));\n"
        + "        llSay(0, \"touch face \" + (string)llDetectedTouchFace(0));\n"
        + "        llSay(0, \"touch st \" + (string)llDetectedTouchST(0));\n"
        + "        llSay(0, \"touch uv \" + (string)llDetectedTouchUV(0));\n"
        + "        llMessageLinked(LINK_SET, 257, \"detect\", NULL_KEY);\n"
        + "    }\n"
        + "    link_message(integer sender_num, integer num, string str, key id)\n    {\n"
        + "        llSay(0, \"link face \" + (string)llDetectedTouchFace(0));\n"
        + "        llSay(0, \"link st \" + (string)llDetectedTouchST(0));\n"
        + "        llSay(0, \"link uv \" + (string)llDetectedTouchUV(0));\n"
        + "        llSay(0, \"link key \" + llDetectedKey(0));\n"
        + "        llSay(0, \"link owner \" + llDetectedOwner(0));\n"
        + "        llSay(0, \"link linknum \" + (string)llDetectedLinkNumber(0));\n"
        + "    }\n"
        + "}\n";

    // The flood: 70 posts while the script sleeps. 63 touch_start and one
    // timer fill the queue to 64. The next touch_start meets a queue of
    // exactly 64; then on_rez, touch_start and timer go on past it.
    private static readonly (SupportedEventList.Events Type, int Count)[] FloodPosts =
    {
        (SupportedEventList.Events.TOUCH_START, 30),
        (SupportedEventList.Events.TIMER, 1),
        (SupportedEventList.Events.TOUCH_START, 33),
        (SupportedEventList.Events.TOUCH_START, 1),
        (SupportedEventList.Events.ON_REZ, 1),
        (SupportedEventList.Events.TOUCH_START, 2),
        (SupportedEventList.Events.TIMER, 1),
        (SupportedEventList.Events.TOUCH_START, 1),
    };

    private static readonly TimeSpan Cap = TimeSpan.FromSeconds(120);

    private static int Main(string[] args)
    {
        bool yengine = args.Contains("--yengine");
        string[] rest = args.Where(a => a != "--yengine").ToArray();
        if (rest.Length != 4 || (rest[0] != "generate" && rest[0] != "verify") || rest[2] != "--revision")
        {
            Console.Error.WriteLine("usage: ScriptOracle generate|verify <directory> --revision <sha> [--yengine]");
            return 2;
        }
        string action = rest[0];
        string directory = Path.GetFullPath(rest[1]);
        string revision = rest[3];
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        // SceneHelpers loads the simulator service assemblies relative to the working directory.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);

        string defaults;
        string flood;
        string detect;
        try
        {
            defaults = RunDefault(revision, yengine);
            flood = RunFlood(revision, yengine);
            detect = RunDetect(revision, yengine);
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("script oracle: " + e);
            return 1;
        }

        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        byte[] defaultBytes = utf8.GetBytes(defaults);
        byte[] floodBytes = utf8.GetBytes(flood);
        byte[] detectBytes = utf8.GetBytes(detect);
        string digest = Hex(SHA256.HashData(defaultBytes.Concat(floodBytes).Concat(detectBytes).ToArray())) + "\n";
        var files = new (string Name, byte[] Bytes)[]
        {
            ("default.txt", defaultBytes),
            ("flood.txt", floodBytes),
            ("flood.lsl", utf8.GetBytes(FloodScript)),
            ("detect.txt", detectBytes),
            ("detect.lsl", utf8.GetBytes(DetectScript)),
            ("digest.txt", utf8.GetBytes(digest)),
        };

        if (action == "generate")
        {
            Directory.CreateDirectory(directory);
            foreach (var (name, bytes) in files) File.WriteAllBytes(Path.Combine(directory, name), bytes);
            Console.WriteLine($"script oracle: wrote {directory} ({digest.Trim()})");
            return 0;
        }
        int failures = 0;
        foreach (var (name, bytes) in files)
        {
            string path = Path.Combine(directory, name);
            if (!SameBytes(path, bytes))
            {
                Console.Error.WriteLine($"script oracle: {name} differs from this run");
                failures++;
            }
        }
        if (failures != 0) return 1;
        Console.WriteLine($"script oracle: {directory} matches ({digest.Trim()})");
        return 0;
    }

    /// <summary>
    /// Whether the file at <paramref name="path"/> holds exactly <paramref name="want"/>. It reads at most one byte
    /// more than <paramref name="want"/>, so an oversized file is a mismatch and is never read whole.
    /// </summary>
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
                if (n == 0) break;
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

    // ── The default script ────────────────────────────────────────────────────

    private static string RunDefault(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(cfg => cfg.AddConfig("Chat"), withYEngine: yengine);
        RequireEngines(h, yengine);
        SceneHelpers.SetupSceneModules(h.Scene, h.Config, new ChatModule());

        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        var near = Viewer(h, NearId, NearAt);
        var far = Viewer(h, FarId, FarAt);
        var nearChat = new List<ChatCall>();
        var farChat = new List<ChatCall>();
        near.OnReceivedChatMessage += (m, t, p, n, f, o, s, a) => { lock (nearChat) nearChat.Add(new ChatCall(m, t, p, n, f, o, s, a)); };
        far.OnReceivedChatMessage += (m, t, p, n, f, o, s, a) => { lock (farChat) farChat.Add(new ChatCall(m, t, p, n, f, o, s, a)); };

        string source = Constants.DefaultScriptText;
        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.Said.Count > 0, Cap))
            throw new InvalidOperationException("the default script did not finish state_entry: " + h.Diagnose(item));
        // A fixed window after it, so an event or a line that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the default script is " + h.RunStateOf(item));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "prim " + PrimName + " " + Source + " owner " + Owner + " at " + V(PrimAt));
        Line(sb, "viewer near " + NearId + " at " + V(NearAt));
        Line(sb, "viewer far " + FarId + " at " + V(FarAt));
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        ChatCall[] nearCalls;
        ChatCall[] farCalls;
        lock (nearChat) nearCalls = nearChat.ToArray();
        lock (farChat) farCalls = farChat.ToArray();
        foreach (ChatCall c in nearCalls) Line(sb, "chat near " + c.Fields());
        foreach (ChatCall c in farCalls) Line(sb, "chat far " + c.Fields());
        // TestClient takes SendChatMessage's arguments before any bytes are made. Each call is handed to the pin's
        // own LLClientView.SendChatMessage on a fresh circuit, and the datagram it puts on the socket is recorded.
        foreach (ChatCall c in nearCalls) Line(sb, "packet near " + Hex(c.Datagram()));
        foreach (ChatCall c in farCalls) Line(sb, "packet far " + Hex(c.Datagram()));
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    private static TestClient Viewer(SchedulerHarness h, UUID id, Vector3 at)
    {
        var sp = SceneHelpers.AddScenePresence(h.Scene, id);
        sp.AbsolutePosition = at;
        if (Vector3.Distance(sp.AbsolutePosition, at) > 0.01f)
            throw new InvalidOperationException("viewer " + id + " is at " + sp.AbsolutePosition + ", not " + at);
        return (TestClient)sp.ControllingClient;
    }

    /// <summary>One SendChatMessage call a viewer's TestClient received, with the arguments as passed.</summary>
    private sealed record ChatCall(
        string Message, byte Type, Vector3 From, string Name, UUID Source, UUID Owner, byte SourceType, byte Audible)
    {
        public string Fields()
            => "type " + Type + " source " + SourceType + " audible " + Audible
               + " from " + Source + " owner " + Owner + " at " + V(From)
               + " name " + Hex(Encoding.UTF8.GetBytes(Name ?? string.Empty))
               + " message " + Hex(Encoding.UTF8.GetBytes(Message ?? string.Empty));

        /// <summary>
        /// The datagram the pin's LLClientView.SendChatMessage sends for this call: the first reliable packet of a
        /// fresh LLUDPClient, sent through LLUDPServer to a loopback socket and read back from it.
        /// </summary>
        public byte[] Datagram()
        {
            using var listener = new UdpClient(new IPEndPoint(IPAddress.Loopback, 0));
            var remote = (IPEndPoint)listener.Client.LocalEndPoint!;
            using var serverSocket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            serverSocket.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            var server = (LLUDPServer)RuntimeHelpers.GetUninitializedObject(typeof(LLUDPServer));
            SetMember(server, "m_udpSocket", serverSocket);
            var rates = new ThrottleRates(new IniConfigSource(new StringReader("")));
            var parent = new TokenBucket(null, rates.Total, rates.Total);
            var client = new LLUDPClient(server, rates, parent, 1, UUID.Zero, remote, 0, 0);
            if (!client.IsConnected)
                throw new InvalidOperationException("the capture circuit is not connected");
            var view = (LLClientView)RuntimeHelpers.GetUninitializedObject(typeof(LLClientView));
            SetMember(view, "m_udpServer", server);
            SetMember(view, "m_udpClient", client);
            view.SendChatMessage(Message, Type, From, Name, Source, Owner, SourceType, Audible);
            listener.Client.ReceiveTimeout = 2000;
            IPEndPoint from = new(IPAddress.Any, 0);
            byte[] got = listener.Receive(ref from);
            if (got.Length < 10 || got[0] != 0x40 || got[1] != 0 || got[2] != 0 || got[3] != 0 || got[4] != 1
                || got[6] != 0xff || got[7] != 0xff || got[8] != 0 || got[9] != 139)
                throw new InvalidOperationException(
                    "the chat datagram is not the first reliable ChatFromSimulator "
                    + Convert.ToHexString(got.AsSpan(0, Math.Min(10, got.Length))));
            if (client.CurrentSequence != 1)
                throw new InvalidOperationException("the capture circuit is at sequence " + client.CurrentSequence);
            listener.Client.ReceiveTimeout = 200;
            try
            {
                listener.Receive(ref from);
                throw new InvalidOperationException("SendChatMessage sent more than one datagram");
            }
            catch (SocketException e) when (e.SocketErrorCode == SocketError.TimedOut)
            {
            }
            return got;
        }
    }

    private static void SetMember(object target, string name, object value)
    {
        for (Type cursor = target.GetType(); cursor != null; cursor = cursor.BaseType)
        {
            FieldInfo field = cursor.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
            if (field != null)
            {
                field.SetValue(target, value);
                return;
            }
        }
        throw new InvalidOperationException(name + " was not found");
    }

    // ── The flood ─────────────────────────────────────────────────────────────

    private static string RunFlood(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);
        UUID item = h.RezScript(FloodScript);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the flood script did not reach llSleep: " + h.Diagnose(item));
        if (tap.Queue().Count != 0)
            throw new InvalidOperationException("the flood script's queue is not empty before the flood");

        var exe = h.Engine.GetType().GetField("m_ExeScheduler", BindingFlags.NonPublic | BindingFlags.Instance)!.GetValue(h.Engine)!;
        var post = exe.GetType().GetMethod("PostEvent")!;
        var posts = new List<(SupportedEventList.Events Type, PostedEvent Evt, Ref<bool> Completed)>();
        foreach (var (type, count) in FloodPosts)
        {
            for (int i = 0; i < count; i++)
            {
                var done = new Ref<bool>();
                var evt = new PostedEvent
                {
                    EventType = type,
                    Args = type switch
                    {
                        SupportedEventList.Events.TOUCH_START => new object[] { 1 },
                        SupportedEventList.Events.ON_REZ => new object[] { 0 },
                        _ => Array.Empty<object>(),
                    },
                    Completed = () => done.Value = true,
                };
                posts.Add((type, evt, done));
                post.Invoke(exe, new object[] { item, evt });
            }
        }
        // One pass of the execution scheduler takes the posts in; the script sleeps through it.
        tap.ExePass();
        if (h.RunStateOf(item) != "Sleeping")
            throw new InvalidOperationException("the flood script woke: " + h.RunStateOf(item));
        var exePending = exe.GetType().GetProperty("PendingEventCount", BindingFlags.NonPublic | BindingFlags.Instance)!;
        if ((int)exePending.GetValue(exe)! != 0)
            throw new InvalidOperationException("posts are still pending after the pass");

        List<PostedEvent> queue = tap.Queue();
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(FloodScript))));
        Line(sb, "busy " + h.RunStateOf(item));
        int dropped = 0;
        for (int i = 0; i < posts.Count; i++)
        {
            var (type, evt, completed) = posts[i];
            bool queued = queue.Any(q => ReferenceEquals(q, evt));
            if (queued == completed.Value)
                throw new InvalidOperationException($"post {i + 1} is {(queued ? "queued and completed" : "neither queued nor completed")}");
            if (!queued) dropped++;
            Line(sb, $"post {i + 1} {type} {(queued ? "queued" : "dropped")}");
        }
        Line(sb, "posted " + posts.Count);
        Line(sb, "dropped " + dropped);
        Line(sb, "queued " + queue.Count);
        foreach (var evt in queue)
        {
            int index = posts.FindIndex(p => ReferenceEquals(p.Evt, evt));
            if (index < 0) throw new InvalidOperationException("the queue holds an event the flood did not post: " + evt.EventType);
            Line(sb, $"queue {index + 1} {evt.EventType}");
        }
        return sb.ToString();
    }

    // ── The detect record ─────────────────────────────────────────────────────

    // P4.19a: the P4.5 detect script on Phlox. A touch goes through the scene's own
    // grab path, so the engine builds the detect record itself (BuildTouchDetectParams
    // and ConvertDetectParams, PhloxEngine.cs 1168-1189 and 2477-2510); the script's
    // llMessageLinked posts the link_message with the empty detect array the engine
    // gives it (LSLSystemAPI.cs 3076-3089). The file carries both layers: what each
    // posted event holds, and what the script's getters read of it.
    private static string RunDetect(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        var part = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = PrimName,
            UUID = Source,
            Scale = Vector3.One,
        };
        var group = new SceneObjectGroup(part);
        h.Scene.AddNewSceneObject(group, false);
        group.AbsolutePosition = PrimAt;

        // A presence the scene knows, so BuildTouchDetectParams takes the Populate path:
        // the record's key and owner are the toucher's agent id, and its name, group and
        // position come from the presence (Helpers.cs Populate).
        var presence = SceneHelpers.AddScenePresence(h.Scene, ToucherId);
        presence.AbsolutePosition = ToucherAt;
        if (Vector3.Distance(presence.AbsolutePosition, ToucherAt) > 0.01f)
            throw new InvalidOperationException("toucher " + ToucherId + " is at " + presence.AbsolutePosition + ", not " + ToucherAt);
        var toucher = (TestClient)presence.ControllingClient;

        // The surface data a viewer's touch carries: the region reads it from the grab's
        // SurfaceTouchEventArgs, and DetectParams' write-only setter copies it into the
        // record (Helpers.cs). Null would leave the TOUCH_INVALID defaults; the run gives
        // real values so the record shows the copy, and the out-of-range link_message reads
        // show the defaults the row names.
        var surface = new SurfaceTouchEventArgs
        {
            FaceIndex = 2,
            STCoord = new Vector3(0.25f, 0.75f, 0f),
            UVCoord = new Vector3(0.5f, 0.25f, 0f),
        };

        string source = DetectScript;
        UUID item = h.RezScriptInto(part, source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the detect script did not finish state_entry: " + h.Diagnose(item));

        // The scene's own touch path: EventManager.TriggerObjectGrab into the engine's
        // OnObjectGrab (PhloxEngine.cs 1115-1127). PostObjectEvent delivers on a pool
        // lane, so the run waits for the post to land before any DoWork: the tap then
        // wraps the event before the scheduler runs it.
        h.Scene.EventManager.TriggerObjectGrab(part.LocalId, part.LocalId, Vector3.Zero, toucher, surface);
        if (!tap.PumpUntilPosted(SupportedEventList.Events.TOUCH_START, Cap))
            throw new InvalidOperationException("the touch was not posted to the script");
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.TOUCH_START) && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the touch did not finish: " + h.Diagnose(item));

        // The script's own llMessageLinked posts link_message with an empty detect array;
        // it arrives on the same pool lane while the touch is still running or just after.
        if (!tap.PumpUntilPosted(SupportedEventList.Events.LINK_MESSAGE, Cap))
            throw new InvalidOperationException("the link message was not posted to the script");
        if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.LINK_MESSAGE) && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the link message did not finish: " + h.Diagnose(item));
        // A fixed window after it, so an event that comes later is recorded too.
        tap.PumpFor(TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(item) != "Waiting")
            throw new InvalidOperationException("the detect script is " + h.RunStateOf(item));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
        Line(sb, "prim " + PrimName + " " + Source + " owner " + Owner + " at " + V(PrimAt));
        Line(sb, "toucher " + ToucherId + " at " + V(ToucherAt));
        foreach (string e in tap.Log) Line(sb, "event " + e);
        foreach (PostedEvent evt in tap.Seen())
        {
            if (evt.EventType != SupportedEventList.Events.TOUCH_START
                && evt.EventType != SupportedEventList.Events.LINK_MESSAGE) continue;
            DetectVariables[] vars = evt.DetectVars ?? Array.Empty<DetectVariables>();
            Line(sb, "detect " + evt.EventType + " " + vars.Length);
            for (int i = 0; i < vars.Length; i++)
            {
                DetectVariables d = vars[i];
                Line(sb, "detect " + evt.EventType + " " + i
                     + " key " + (d.Key ?? "(null)")
                     + " owner " + (d.Owner ?? "(null)")
                     + " group " + (d.Group ?? "(null)")
                     + " linknum " + d.LinkNumber
                     + " face " + d.TouchFace
                     + " st " + V3(d.TouchST)
                     + " uv " + V3(d.TouchUV));
            }
        }
        foreach (var (channel, message) in h.SaidOn) Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "queue " + tap.Queue().Count);
        return sb.ToString();
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    private static void RequireEngines(SchedulerHarness h, bool yengine)
    {
        if (yengine != (h.YEngine != null))
            throw new InvalidOperationException("YEngine is " + (h.YEngine != null ? "up" : "not up") + " on the scene");
        if (yengine) Console.WriteLine("script oracle: YEngine is on the scene, registered before Phlox");
    }

    private static void Line(StringBuilder sb, string line) => sb.Append(line).Append('\n');

    private static string V(Vector3 v) => F(v.X) + " " + F(v.Y) + " " + F(v.Z);

    /// <summary>A vector as one comma-separated token, so a detect line's fields stay unambiguous.</summary>
    private static string V3(Vector3 v) => F(v.X) + "," + F(v.Y) + "," + F(v.Z);

    private static string F(float f) => f.ToString("R", CultureInfo.InvariantCulture);

    private static string Hex(byte[] bytes) => Convert.ToHexString(bytes).ToLowerInvariant();

    private sealed class Ref<T> { public T Value; }
}

/// <summary>
/// Pumps the harness's two schedulers by hand and sees every event posted to one script. After the loader's DoWork
/// (which posts a fresh script's state_entry, PhloxExecutionScheduler.FinishedLoading) and before the execution
/// scheduler's, the pending posts are read and each one's Completed is wrapped. The scheduler calls Completed once,
/// when the handler finished (the event is then the script's RunningEvent, TransitionToWait) or when the event was
/// dropped. After every pass the running event is checked against what was seen, so an event that bypassed the tap
/// stops the run.
/// </summary>
internal sealed class EventTap
{
    private readonly SchedulerHarness m_h;
    private readonly UUID m_item;
    private readonly object m_loader;
    private readonly object m_exe;
    private readonly MethodInfo m_loaderWork;
    private readonly MethodInfo m_exeWork;
    private readonly FieldInfo m_pending;
    private readonly HashSet<PostedEvent> m_seen = new(ReferenceEqualityComparer.Instance);
    private readonly List<PostedEvent> m_order = new();
    private readonly List<(SupportedEventList.Events Type, bool Ran)> m_done = new();

    public EventTap(SchedulerHarness h, UUID item)
    {
        m_h = h;
        m_item = item;
        m_loader = Field(h.Engine, "m_ScriptLoader");
        m_exe = Field(h.Engine, "m_ExeScheduler");
        m_loaderWork = m_loader.GetType().GetMethod("DoWork")!;
        m_exeWork = m_exe.GetType().GetMethod("DoWork")!;
        m_pending = m_exe.GetType().GetField("m_PendingEvents", BindingFlags.NonPublic | BindingFlags.Instance)!;
    }

    /// <summary>Completed events in order: the type, and "ran" or "dropped".</summary>
    public IEnumerable<string> Log
    {
        get { lock (m_done) return m_done.Select(d => d.Type + (d.Ran ? " ran" : " dropped")).ToArray(); }
    }

    public bool Finished(SupportedEventList.Events type)
    {
        lock (m_done) return m_done.Any(d => d.Type == type);
    }

    /// <summary>The events the tap saw, in the order they arrived.</summary>
    public IReadOnlyList<PostedEvent> Seen()
    {
        lock (m_order) return m_order.ToArray();
    }

    /// <summary>
    /// Waits until an event of <paramref name="type"/> for the tapped script has landed on the
    /// scheduler's pending queue, or the tap has already seen it, without running any DoWork.
    /// A post that arrives while the pump is idle must be waited for before the next pass: the
    /// tap wraps every pending event just before the scheduler's DoWork, and an event the
    /// scheduler ran without the tap would never be logged as finished.
    /// </summary>
    public bool PumpUntilPosted(SupportedEventList.Events type, TimeSpan cap)
    {
        var until = DateTime.UtcNow + cap;
        while (!Posted(type))
        {
            if (DateTime.UtcNow >= until) return false;
            Thread.Sleep(1);
        }
        return true;
    }

    private bool Posted(SupportedEventList.Events type)
    {
        lock (m_order)
        {
            foreach (PostedEvent evt in m_order)
                if (evt.EventType == type) return true;
        }
        object queue = m_pending.GetValue(m_exe)!;
        lock (queue)
        {
            foreach (object pe in (IEnumerable)queue)
            {
                var item = (UUID)pe.GetType().GetField("ItemId")!.GetValue(pe)!;
                if (item != m_item) continue;
                var evt = (PostedEvent)pe.GetType().GetField("Evt")!.GetValue(pe)!;
                if (evt.EventType == type) return true;
            }
        }
        return false;
    }

    public bool PumpUntil(Func<bool> done, TimeSpan cap)
    {
        var until = DateTime.UtcNow + cap;
        while (!done())
        {
            if (DateTime.UtcNow >= until) return false;
            if (!PumpOnce()) Thread.Sleep(1);
        }
        return true;
    }

    public void PumpFor(TimeSpan how)
    {
        var until = DateTime.UtcNow + how;
        while (DateTime.UtcNow < until)
            if (!PumpOnce()) Thread.Sleep(1);
    }

    /// <summary>One DoWork of the execution scheduler alone.</summary>
    public void ExePass()
    {
        m_exeWork.Invoke(m_exe, null);
        CheckRunning();
    }

    private bool PumpOnce()
    {
        object l = m_loaderWork.Invoke(m_loader, null);
        Tap();
        object e = m_exeWork.Invoke(m_exe, null);
        CheckRunning();
        return Pending(l) || Pending(e);
    }

    private void Tap()
    {
        object queue = m_pending.GetValue(m_exe)!;
        lock (queue)
        {
            foreach (object pe in (IEnumerable)queue)
            {
                var item = (UUID)pe.GetType().GetField("ItemId")!.GetValue(pe)!;
                var evt = (PostedEvent)pe.GetType().GetField("Evt")!.GetValue(pe)!;
                if (item != m_item || !m_seen.Add(evt)) continue;
                lock (m_order) m_order.Add(evt);
                Action earlier = evt.Completed;
                evt.Completed = () =>
                {
                    bool ran = ReferenceEquals(RunningEvent(), evt);
                    lock (m_done) m_done.Add((evt.EventType, ran));
                    earlier?.Invoke();
                };
            }
        }
    }

    private void CheckRunning()
    {
        PostedEvent running = RunningEvent();
        if (running != null && !m_seen.Contains(running))
            throw new InvalidOperationException("an event ran that the tap did not see: " + running.EventType);
    }

    private object State()
    {
        object interp = m_h.InterpreterFor(m_item);
        return interp?.GetType().GetProperty("ScriptState")?.GetValue(interp);
    }

    private PostedEvent RunningEvent()
    {
        object state = State();
        return state == null ? null : (PostedEvent)state.GetType().GetField("RunningEvent")!.GetValue(state);
    }

    /// <summary>The script's own queue (RuntimeState.EventQueue), front first.</summary>
    public List<PostedEvent> Queue()
    {
        object state = State() ?? throw new InvalidOperationException("no interpreter");
        object lockObj = state.GetType().GetField("EventQueueLock")!.GetValue(state)!;
        var queue = (IEnumerable)state.GetType().GetField("EventQueue")!.GetValue(state)!;
        lock (lockObj) return queue.Cast<PostedEvent>().ToList();
    }

    private static object Field(object o, string name)
        => o.GetType().GetField(name, BindingFlags.NonPublic | BindingFlags.Instance)!.GetValue(o)!;

    private static bool Pending(object status)
        => (bool)(status.GetType().GetField("WorkIsPending")?.GetValue(status)
                  ?? status.GetType().GetProperty("WorkIsPending")?.GetValue(status)
                  ?? false);
}
