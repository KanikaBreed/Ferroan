// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The script oracle (P4.19). A real Phlox engine on a Tranquillity test scene,
// through the pin's Tests/InWorldz.Phlox.Tests/SchedulerHarness.cs, with DoWork
// pumped by hand. It records four runs:
//
//   default.txt  Constants.DefaultScriptText rezzed in one prim: the events
//                the script ran, what it said, the chat each viewer got from
//                the pin's ChatModule, and the datagram the pin's
//                LLClientView.SendChatMessage makes of each of those calls.
//   flood.txt    A script asleep in state_entry, then 70 posts (touch_start
//                mixed with timer and on_rez): which posts were queued, which
//                were dropped, and the queue the script is left with.
//   link.txt     P4.19e's link message: a two-prim linkset whose sender, in
//                the root prim, messages the child prim when touched. Which
//                scripts of the targeted prim the engine posted the message
//                to and what each made of it, the params and the empty detect
//                array both posts carry, and that the untargeted prim's
//                sender, handler and all, heard nothing.
//   reset.txt    P4.19g's four runs on a hand-driven engine clock (Clock
//                .SetSourceForTesting): a state change posts state_exit then
//                state_entry and clears the queue and the listens, a timer is
//                re-armed only when the new state has timer(), a reset does not
//                keep globals, and the sixth reset in one clock second sleeps
//                5 s. reset.lsl holds the four scripts, each after a
//                "// == <name> ==" marker line. Every run's event list is the
//                completed events in order; a timer handler is captured as it
//                runs, inside the pass that woke it (EventTap's post hook).
//
// digest.txt is SHA-256 of default.txt, flood.txt, link.txt and reset.txt
// joined.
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
using Phlox.ScriptEngine;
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

    // The link-message run's linkset (P4.19e): the root at link 1 and the child
    // at link 2, the numbers the region's own link path gives them.
    private static readonly UUID RootId = new("00000000-0000-0000-0000-000000006666");
    private static readonly UUID ChildId = new("00000000-0000-0000-0000-000000007777");
    private static readonly Vector3 RootAt = new(12.5f, 40f, 23f);
    private static readonly Vector3 ChildAt = new(14.5f, 40f, 23f);

    private const string FloodScript =
        "default\n{\n    state_entry()\n    {\n        llSleep(600.0);\n    }\n"
        + "    touch_start(integer n)\n    {\n    }\n"
        + "    timer()\n    {\n    }\n"
        + "    on_rez(integer p)\n    {\n    }\n}\n";

    // P4.19e's three scripts. The sender lives in the root prim of the two-prim
    // linkset and messages the child prim (link 2) when touched; it carries a
    // link_message handler of its own, so the recording's silence from it is a
    // fact about targeting, not about handlers. The target and the plain script
    // live in the child, the targeted prim: the target's handler says what the
    // event carried, and the plain script has no handler, so the post the engine
    // makes to it is dropped for want of one.
    private const string SenderScript =
        "// P4.19e's sender: in the root prim, it messages the child prim (link 2).\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"sender entry\");\n    }\n"
        + "    touch_start(integer num_detected)\n    {\n"
        + "        llMessageLinked(2, 42, \"hello\", \"42424242-4242-4242-4242-424242424242\");\n"
        + "        llSay(0, \"sender sent\");\n    }\n"
        + "    link_message(integer sender_num, integer num, string str, key id)\n    {\n"
        + "        llSay(0, \"sender got \" + (string)sender_num + \" \" + (string)num + \" \" + str + \" \" + (string)id);\n    }\n"
        + "}\n";

    private const string TargetScript =
        "// P4.19e's target: in the child prim, the prim the sender messages.\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"target entry\");\n    }\n"
        + "    link_message(integer sender_num, integer num, string str, key id)\n    {\n"
        + "        llSay(0, \"target got \" + (string)sender_num + \" \" + (string)num + \" \" + str + \" \" + (string)id);\n    }\n"
        + "}\n";

    private const string PlainScript =
        "// P4.19e's plain script: in the same child prim, with no link_message handler.\n"
        + "default\n{\n"
        + "    state_entry()\n    {\n        llSay(0, \"plain entry\");\n    }\n"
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

    // ── Reset and state change (P4.19g) ───────────────────────────────────────

    // The four scripts the reset run drives, in order. Each is compiled on its own;
    // reset.lsl holds them one after another behind a "// == <name> ==" marker line.
    private static readonly (string Name, string Source)[] ResetScripts =
    {
        ("state-change",
            "default {\n"
            + "    state_entry() {\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "        llSay(0, \"entry\");\n"
            + "        llSleep(30.0);\n"
            + "    }\n"
            + "    touch_start(integer n) {\n"
            + "        llSay(0, \"touched\");\n"
            + "        state quiet;\n"
            + "    }\n"
            + "    state_exit() {\n"
            + "        llSay(0, \"exit\");\n"
            + "    }\n"
            + "}\n"
            + "state quiet {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"quiet\");\n"
            + "    }\n"
            + "}\n"),
        ("timer",
            "default {\n"
            + "    state_entry() {\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "        llSetTimerEvent(0.2);\n"
            + "        llSay(0, \"entry\");\n"
            + "    }\n"
            + "    timer() {\n"
            + "        llSay(0, \"tick\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:keep\") state withtimer;\n"
            + "        else if (m == \"d:drop\") state notimer;\n"
            + "    }\n"
            + "}\n"
            + "state withtimer {\n"
            + "    state_entry() {\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "        llSay(0, \"withtimer\");\n"
            + "    }\n"
            + "    timer() {\n"
            + "        llSay(0, \"tick\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:drop\") state notimer;\n"
            + "    }\n"
            + "}\n"
            + "state notimer {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"notimer\");\n"
            + "    }\n"
            + "}\n"),
        ("globals-reset",
            "integer gCount;\n"
            + "default {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"entry g \" + (string)gCount);\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:set\") {\n"
            + "            gCount = 42;\n"
            + "            llSay(0, \"set 42\");\n"
            + "        } else if (m == \"d:go\") {\n"
            + "            llSay(0, \"busy\");\n"
            + "            llSleep(1.0);\n"
            + "            llResetScript();\n"
            + "        }\n"
            + "    }\n"
            + "    touch_start(integer n) {\n"
            + "        llSay(0, \"touched\");\n"
            + "    }\n"
            + "}\n"),
        ("reset-storm",
            "default {\n"
            + "    state_entry() {\n"
            + "        llSay(0, \"entry\");\n"
            + "        llListen(7, \"\", NULL_KEY, \"\");\n"
            + "    }\n"
            + "    listen(integer c, string n, key k, string m) {\n"
            + "        if (m == \"d:reset\") llResetScript();\n"
            + "    }\n"
            + "}\n"),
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
        string link;
        string reset;
        try
        {
            defaults = RunDefault(revision, yengine);
            flood = RunFlood(revision, yengine);
            link = RunLink(revision, yengine);
            reset = RunReset(revision, yengine);
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("script oracle: " + e);
            return 1;
        }

        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        byte[] defaultBytes = utf8.GetBytes(defaults);
        byte[] floodBytes = utf8.GetBytes(flood);
        byte[] linkBytes = utf8.GetBytes(link);
        byte[] resetBytes = utf8.GetBytes(reset);
        string digest = Hex(SHA256.HashData(defaultBytes.Concat(floodBytes).Concat(linkBytes).Concat(resetBytes).ToArray())) + "\n";
        var files = new (string Name, byte[] Bytes)[]
        {
            ("default.txt", defaultBytes),
            ("flood.txt", floodBytes),
            ("flood.lsl", utf8.GetBytes(FloodScript)),
            ("link.txt", linkBytes),
            ("link-sender.lsl", utf8.GetBytes(SenderScript)),
            ("link-target.lsl", utf8.GetBytes(TargetScript)),
            ("link-plain.lsl", utf8.GetBytes(PlainScript)),
            ("reset.txt", resetBytes),
            ("reset.lsl", utf8.GetBytes(ResetLsl())),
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

    // ── The link message ─────────────────────────────────────────────────────

    // P4.19e: a two-prim linkset on Phlox. The sender in the root prim (link 1)
    // is touched through the scene's own grab path and messages the child prim
    // (link 2) with llMessageLinked (LSLSystemAPI.cs 3076-3089): the engine
    // posts the event to every script of the targeted prim on its pool lane
    // (PostObjectEvent and DrainPrimLane, PhloxEngine.cs 1968-2057), with the
    // sender's link number, num, str and id as its params and the empty detect
    // array the call builds (new DetectParams[0]). The scheduler runs the
    // target's handler and drops the plain script's post for want of a handler
    // (PhloxExecutionScheduler.FindEventHandler, ProcessEventQueue). The root is
    // not the target: its sender carries a handler of its own and hears nothing.
    // The 50 ms back-pressure (LSLSystemAPI.cs 305-323) is P4.19o's recording:
    // both receivers' queues are empty here, so the call does not sleep.
    private static string RunLink(string revision, bool yengine)
    {
        using var h = new SchedulerHarness(withYEngine: yengine);
        RequireEngines(h, yengine);

        var root = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = "Root",
            UUID = RootId,
            Scale = Vector3.One,
        };
        var rootGroup = new SceneObjectGroup(root);
        h.Scene.AddNewSceneObject(rootGroup, false);
        rootGroup.AbsolutePosition = RootAt;

        var child = new SceneObjectPart(Owner, PrimitiveBaseShape.Default, Vector3.Zero, Quaternion.Identity, Vector3.Zero)
        {
            Name = "Child",
            UUID = ChildId,
            Scale = Vector3.One,
        };
        var childGroup = new SceneObjectGroup(child);
        h.Scene.AddNewSceneObject(childGroup, false);
        childGroup.AbsolutePosition = ChildAt;

        // The link, as the region makes it when the two prims are linked: the
        // child's group leaves the scene and its part joins the root's, the root
        // taking link 1 and the child link 2 (SceneObjectGroup.LinkPartsToGroup).
        rootGroup.LinkToGroup(childGroup);
        if (rootGroup.PrimCount != 2 || rootGroup.RootPart != root
            || child.ParentGroup != rootGroup || root.LinkNum != 1 || child.LinkNum != 2)
            throw new InvalidOperationException(
                "the linkset is not two prims at links 1 and 2: " + rootGroup.PrimCount
                + " prims, root link " + root.LinkNum + ", child link " + child.LinkNum);

        // The three scripts, one at a time so their entries run in a fixed order:
        // the sender in the root; the target and the plain script in the child.
        var taps = new List<EventTap>();
        UUID senderItem = h.RezScriptInto(root, SenderScript);
        var senderTap = new EventTap(h, senderItem);
        taps.Add(senderTap);
        if (!senderTap.PumpGroupUntil(taps,
                () => senderTap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(senderItem) == "Waiting",
                Cap))
            throw new InvalidOperationException("the sender did not finish state_entry: " + h.RunStateOf(senderItem));
        UUID targetItem = h.RezScriptInto(child, TargetScript);
        var targetTap = new EventTap(h, targetItem);
        taps.Add(targetTap);
        if (!targetTap.PumpGroupUntil(taps,
                () => targetTap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(targetItem) == "Waiting",
                Cap))
            throw new InvalidOperationException("the target did not finish state_entry: " + h.RunStateOf(targetItem));
        UUID plainItem = h.RezScriptInto(child, PlainScript);
        var plainTap = new EventTap(h, plainItem);
        taps.Add(plainTap);
        if (!plainTap.PumpGroupUntil(taps,
                () => plainTap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.RunStateOf(plainItem) == "Waiting",
                Cap))
            throw new InvalidOperationException("the plain script did not finish state_entry: " + h.RunStateOf(plainItem));

        // The touch, through the scene's own grab path: EventManager.TriggerObjectGrab
        // into the engine's OnObjectGrab (PhloxEngine.cs 1115-1127). The touch and
        // the message it raises both go on the pool lane; every group pass waits for
        // the lane to empty before its execution pass, so each tap wraps an event
        // before the scheduler runs it (EventTap.GroupPassOnce).
        h.Scene.EventManager.TriggerObjectGrab(
            root.LocalId, root.LocalId, Vector3.Zero, NullClient.Create(), new SurfaceTouchEventArgs());
        if (!senderTap.PumpGroupUntil(taps,
                () => senderTap.Finished(SupportedEventList.Events.TOUCH_START)
                    && targetTap.Finished(SupportedEventList.Events.LINK_MESSAGE)
                    && plainTap.Finished(SupportedEventList.Events.LINK_MESSAGE),
                Cap))
            throw new InvalidOperationException(
                "the link message did not run its course: sender " + h.RunStateOf(senderItem)
                + ", target " + h.RunStateOf(targetItem) + ", plain " + h.RunStateOf(plainItem));

        // A fixed window after it, so an event that comes later is recorded too:
        // the untargeted prim's silence is a silence held inside a window, not one
        // taken before a late delivery could land.
        senderTap.PumpGroupFor(taps, TimeSpan.FromMilliseconds(500));
        if (h.RunStateOf(senderItem) != "Waiting" || h.RunStateOf(targetItem) != "Waiting"
            || h.RunStateOf(plainItem) != "Waiting")
            throw new InvalidOperationException(
                "a script is not Waiting after the window: sender " + h.RunStateOf(senderItem)
                + ", target " + h.RunStateOf(targetItem) + ", plain " + h.RunStateOf(plainItem));

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + h.Engine.Name);
        Line(sb, "script sender " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(SenderScript))));
        Line(sb, "script target " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(TargetScript))));
        Line(sb, "script plain " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(PlainScript))));
        Line(sb, "prim root " + RootId + " owner " + Owner + " at " + V(RootAt) + " link " + root.LinkNum);
        Line(sb, "prim child " + ChildId + " owner " + Owner + " at " + V(ChildAt) + " link " + child.LinkNum);
        foreach (var (tag, tap) in new[] { ("sender", senderTap), ("target", targetTap), ("plain", plainTap) })
            foreach (string e in tap.Log)
                Line(sb, "event " + tag + " " + e);
        foreach (var (tag, tap) in new[] { ("target", targetTap), ("plain", plainTap) })
            foreach (PostedEvent evt in tap.Seen())
            {
                if (evt.EventType != SupportedEventList.Events.LINK_MESSAGE) continue;
                // The row names the empty detect array as one of its observations, so the
                // recording tells an empty array from none at all: the engine's own post
                // path always carries one (llMessageLinked builds new DetectParams[0],
                // LSLSystemAPI.cs 3076-3089, and ConvertDetectParams, PhloxEngine.cs
                // 2477-2479, turns even a null into Array.Empty), so a null here would
                // mean the post did not come through that path. Record which of the two
                // it is; never write none as the empty array.
                string detect = evt.DetectVars == null
                    ? "null"
                    : evt.DetectVars.Length.ToString(CultureInfo.InvariantCulture);
                Line(sb, "detect " + tag + " " + evt.EventType + " " + detect);
                object[] args = evt.Args ?? Array.Empty<object>();
                if (args.Length != 4)
                    throw new InvalidOperationException("the link_message event carries " + args.Length + " params");
                Line(sb, "args " + tag + " " + evt.EventType + " " + (int)args[0] + " " + (int)args[1] + " "
                     + Hex(Encoding.UTF8.GetBytes((string)args[2])) + " " + (string)args[3]);
            }
        foreach (var (channel, message) in h.SaidOn)
            Line(sb, "said " + channel + " " + Hex(Encoding.UTF8.GetBytes(message)));
        Line(sb, "queue sender " + senderTap.Queue().Count);
        Line(sb, "queue target " + targetTap.Queue().Count);
        Line(sb, "queue plain " + plainTap.Queue().Count);
        return sb.ToString();
    }

    // ── Reset and state change (P4.19g) ───────────────────────────────────────

    /// <summary>One section of the reset run: the engine it ran on and its recorded lines.</summary>
    private sealed record Section(string Engine, string Body);

    /// <summary>
    /// P4.19g's recording. The engine clock is the pin's test seam (Clock.SetSourceForTesting), frozen and
    /// moved by hand, so a sleep, a timer wake and the reset throttle's one-second period are exact and the
    /// run is reproducible. Each section is its own harness, as the default and flood runs are, and the
    /// chat throttle is off so that only the reset throttle can put a script to sleep. Every section asserts
    /// the behavior the row names before it records what the engine did.
    /// </summary>
    private static string RunReset(string revision, bool yengine)
    {
        bool frozen = true;
        ulong now = (ulong)Environment.TickCount64;
        InWorldz.Phlox.Util.Clock.SetSourceForTesting(() => frozen ? now : (ulong)Environment.TickCount64);
        try
        {
            Section[] sections =
            {
                RunStateChange(yengine, ref now),
                RunTimer(yengine, ref now),
                RunGlobalsReset(yengine, ref now),
                RunResetStorm(yengine, ref now),
            };
            string engine = sections[0].Engine;
            foreach (Section section in sections)
                Require(section.Engine == engine, "the reset sections ran on different engines");
            Require(engine == "InWorldz.Phlox", "the reset run engine is " + engine);

            var sb = new StringBuilder();
            Line(sb, "pin " + revision);
            Line(sb, "engine " + engine);
            foreach (var (name, source) in ResetScripts)
                Line(sb, "script " + name + " " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(source))));
            foreach (Section section in sections) sb.Append(section.Body);
            return sb.ToString();
        }
        finally
        {
            InWorldz.Phlox.Util.Clock.SetSourceForTesting(null);
        }
    }

    /// <summary>reset.lsl: the four scripts, each behind a "// == &lt;name> ==" marker line.</summary>
    private static string ResetLsl()
    {
        var sb = new StringBuilder();
        foreach (var (name, source) in ResetScripts)
        {
            Line(sb, "// == " + name + " ==");
            sb.Append(source);
        }
        return sb.ToString();
    }

    /// <summary>
    /// The state change (PhloxExecutionScheduler.OnStateChange): state_exit then state_entry, the event
    /// queue cleared with the touches waiting on it, and the listens released. Three touch_start posts
    /// queue while the script sleeps in state_entry; the first one to wake changes the state, and the
    /// other two are cleared with the queue instead of running.
    /// </summary>
    private static Section RunStateChange(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[0].Source);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the state-change script never slept: " + h.Diagnose(item));
        int armed = h.Engine.ListenManager.ListenCount;
        Require(armed == 1, "the state-change script has " + armed + " listens after state_entry");
        for (int i = 0; i < 3; i++)
            exe.PostEvent(item, new PostedEvent
            {
                EventType = SupportedEventList.Events.TOUCH_START,
                Args = new object[] { 1 },
            });
        if (!tap.PumpUntil(() => tap.Queue().Count == 3, Cap))
            throw new InvalidOperationException("the three touches never queued: " + h.Diagnose(item));

        now += 30_000;   // the llSleep(30.0) wake
        if (!tap.PumpUntil(() => CountSaid(h, "quiet") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the state change never finished: " + h.Diagnose(item));

        Require(h.Engine.ListenManager.ListenCount == 0, "listens survived the state change");
        Require(tap.Queue().Count == 0, "the event queue survived the state change");
        string[] said = ScriptLines(h);
        Require(said.SequenceEqual(new[] { "entry", "touched", "exit", "quiet" }),
            "the state change said [" + string.Join(",", said) + "]");
        string[] log = tap.Log.ToArray();
        Require(log[0] == "STATE_ENTRY ran", "the first event was not state_entry: " + string.Join(",", log));
        int exit = Array.FindIndex(log, e => e == "STATE_EXIT ran");
        int entry = Array.FindLastIndex(log, e => e == "STATE_ENTRY ran");
        Require(exit >= 0 && entry > exit, "state_exit did not run before state_entry: " + string.Join(",", log));
        Require(log.Count(e => e == "TOUCH_START dropped") == 2 && log.Count(e => e == "TOUCH_START ran") == 1,
            "the cleared touches are not two dropped and one ran: " + string.Join(",", log));

        var sb = new StringBuilder();
        Line(sb, "section state-change");
        Line(sb, "listens armed " + armed);
        Line(sb, "queued 3");
        for (int i = 1; i <= 3; i++) Line(sb, "queue " + i + " TOUCH_START");
        foreach (string e in log) Line(sb, "event " + e);
        foreach (string s in said) Line(sb, "said " + s);
        Line(sb, "listens after 0");
        Line(sb, "queue after 0");
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The timer across a state change (PhloxExecutionScheduler.FindEventHandler and CheckAndResetTimer):
    /// an armed timer carries into a new state that has timer() and is not re-armed into one that has
    /// none. The engine clock is moved by hand, so one 250 ms step is exactly one 0.2 s tick. Each tick's
    /// handler is captured as it runs, inside the pass that woke it, and its place in the event trace on
    /// each side of the two state changes is required before the section is recorded.
    /// </summary>
    private static Section RunTimer(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[1].Source);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the timer script never started: " + h.Diagnose(item));
        int armed = TimerHandles(exe);
        Require(armed == 1, "the armed timer has " + armed + " handles");

        now += 250;
        if (!tap.PumpUntil(() => CountSaid(h, "tick") >= 1, Cap))
            throw new InvalidOperationException("the armed timer never ticked: " + h.Diagnose(item));
        Require(CountSaid(h, "tick") == 1, "one 250 ms step ticked " + CountSaid(h, "tick") + " times");

        Drive(h, "d:keep");
        if (!tap.PumpUntil(() => CountSaid(h, "withtimer") == 1, Cap))
            throw new InvalidOperationException("the state with timer() never ran: " + h.Diagnose(item));
        int kept = TimerHandles(exe);
        Require(kept == 1, "the timer was not re-armed into the state that has timer(): " + kept + " handles");
        now += 250;
        if (!tap.PumpUntil(() => CountSaid(h, "tick") >= 2, Cap))
            throw new InvalidOperationException("the carried timer never ticked in the state that has timer()");
        Require(CountSaid(h, "tick") == 2, "the carried timer ticked " + CountSaid(h, "tick") + " times in one step");

        Drive(h, "d:drop");
        if (!tap.PumpUntil(() => CountSaid(h, "notimer") == 1, Cap))
            throw new InvalidOperationException("the state without timer() never ran: " + h.Diagnose(item));
        int dropped = TimerHandles(exe);
        Require(dropped == 0, "the timer survived into the state without timer(): " + dropped + " handles");
        now += 1000;
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        Require(CountSaid(h, "tick") == 2, "the dropped timer ticked " + CountSaid(h, "tick") + " times in total");

        // The event trace carries each timer handler where it ran: the first tick before
        // the listen that changes to the state that keeps it, and the carried tick
        // between that state's state_entry and the listen that changes to the state
        // that drops it. A timer wake posts its event inside a DoWork pass and the
        // same pass delivers it (CheckSleepingScripts, ProcessEventQueue), so the tap
        // wraps the handler's Completed as it is posted (EventTap's post hook); the
        // position below is the completion order the scheduler really ran.
        string[] log = tap.Log.ToArray();
        var tickAt = new List<int>();
        for (int i = 0; i < log.Length; i++)
            if (log[i] == "TIMER ran") tickAt.Add(i);
        Require(tickAt.Count == 2 && !log.Contains("TIMER dropped"),
            "the timer trace is not two ran timer handlers: " + string.Join(",", log));
        int keepListen = Array.FindIndex(log, e => e == "LISTEN ran");
        Require(keepListen >= 0 && tickAt[0] < keepListen,
            "the first tick did not run before the state change that keeps the timer: " + string.Join(",", log));
        int withEntry = -1;
        for (int i = tickAt[0] + 1; i < log.Length; i++)
            if (log[i] == "STATE_ENTRY ran") { withEntry = i; break; }
        int dropListen = -1;
        for (int i = withEntry + 1; i < log.Length; i++)
            if (log[i] == "LISTEN ran") { dropListen = i; break; }
        Require(withEntry >= 0 && dropListen >= 0 && tickAt[1] > withEntry && tickAt[1] < dropListen,
            "the carried tick did not run between the state that has timer() and the next listen: "
            + string.Join(",", log));

        var sb = new StringBuilder();
        Line(sb, "section timer");
        Line(sb, "timers armed " + armed);
        Line(sb, "ticks after arm 1");
        Line(sb, "timers kept " + kept);
        Line(sb, "ticks after keep 2");
        Line(sb, "timers dropped " + dropped);
        Line(sb, "ticks after drop 2");
        foreach (string e in tap.Log) Line(sb, "event " + e);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The reset (LSLSystemAPI.OnScriptReset and PhloxExecutionScheduler.ResetNow): a global does not
    /// survive llResetScript, and the events waiting on the queue are cleared with it. The script sleeps
    /// in a handler, two touches queue behind the sleep, and the handler's llResetScript clears them and
    /// starts the state again with the global back at its default.
    /// </summary>
    private static Section RunGlobalsReset(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[2].Source);
        var tap = new EventTap(h, item);
        var exe = ExeScheduler(h);
        if (!tap.PumpUntil(() => CountSaid(h, "entry g 0") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the globals script never started: " + h.Diagnose(item));

        Drive(h, "d:set");
        if (!tap.PumpUntil(() => CountSaid(h, "set 42") == 1, Cap))
            throw new InvalidOperationException("the global was never set: " + h.Diagnose(item));

        Drive(h, "d:go");
        if (!tap.PumpUntil(() => CountSaid(h, "busy") == 1 && h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the busy handler never slept: " + h.Diagnose(item));
        var signalled = new bool[2];
        for (int i = 0; i < 2; i++)
        {
            int slot = i;
            exe.PostEvent(item, new PostedEvent
            {
                EventType = SupportedEventList.Events.TOUCH_START,
                Args = new object[] { 1 },
                Completed = () => Volatile.Write(ref signalled[slot], true),
            });
        }
        if (!tap.PumpUntil(() => tap.Queue().Count == 2, Cap))
            throw new InvalidOperationException("the two touches never queued: " + h.Diagnose(item));

        now += 1000;   // the llSleep(1.0) wake, into the llResetScript
        if (!tap.PumpUntil(() => CountSaid(h, "entry g 0") == 2
                && Volatile.Read(ref signalled[0]) && Volatile.Read(ref signalled[1]), Cap))
            throw new InvalidOperationException("the reset never finished: " + h.Diagnose(item));

        Require(CountSaid(h, "touched") == 0, "a queued touch ran after the reset");
        Require(ResetSleeps(h, item) == 0, "one reset was throttled");
        string[] said = ScriptLines(h);
        Require(said.SequenceEqual(new[] { "entry g 0", "set 42", "busy", "entry g 0" }),
            "the reset said [" + string.Join(",", said) + "]");

        var sb = new StringBuilder();
        Line(sb, "section globals-reset");
        Line(sb, "said entry g 0");
        Line(sb, "said set 42");
        Line(sb, "said busy");
        Line(sb, "queued 2");
        Line(sb, "queue 1 TOUCH_START");
        Line(sb, "queue 2 TOUCH_START");
        Line(sb, "cleared 2");
        Line(sb, "said entry g 0");
        Line(sb, "touched 0");
        Line(sb, "reset-sleeps 0");
        foreach (string e in tap.Log) Line(sb, "event " + e);
        return new Section(h.Engine.Name, sb.ToString());
    }

    /// <summary>
    /// The reset throttle (LSLSystemAPI.ThrottleScriptResets): more than 5 resets in one second of the
    /// engine clock and the sixth sleeps 5 s before its fresh state_entry, with one warning on the debug
    /// channel. The clock is frozen for the whole storm, so all six resets fall in one second, and is then
    /// moved by hand to show the sleep lasts the full 5 s.
    /// </summary>
    private static Section RunResetStorm(bool yengine, ref ulong now)
    {
        using var h = ResetHarness(yengine);
        UUID item = h.RezScript(ResetScripts[3].Source);
        var tap = new EventTap(h, item);
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 1 && h.RunStateOf(item) == "Waiting", Cap))
            throw new InvalidOperationException("the storm script never started: " + h.Diagnose(item));
        Require(ResetSleeps(h, item) == 0, "the storm script slept before the storm");

        for (int i = 1; i <= 5; i++)
        {
            Drive(h, "d:reset");
            if (!tap.PumpUntil(() => CountSaid(h, "entry") == i + 1, Cap))
                throw new InvalidOperationException(
                    "reset " + i + " never ran a fresh state_entry: " + h.Diagnose(item));
        }

        Drive(h, "d:reset");   // the sixth in the same frozen second
        if (!tap.PumpUntil(() => ResetSleeps(h, item) > 0 || h.RunStateOf(item) == "Sleeping", Cap))
            throw new InvalidOperationException("the sixth reset was not throttled: " + h.Diagnose(item));
        var state = (RuntimeState)h.StateOf(item);
        ulong wake = state.NextWakeup - InWorldz.Phlox.Util.Clock.Now;
        Require(ResetSleeps(h, item) == 1, "reset sleeps: " + ResetSleeps(h, item));
        Require(wake == 5000, "the throttle wake is " + wake + " ms, not 5000");
        Require(h.RunStateOf(item) == "Sleeping", "the throttled script is " + h.RunStateOf(item));
        int warnings = h.SaidOn.Count(s => s.Channel == 0x7FFFFFFF && s.Message.Contains("too frequently"));
        Require(warnings == 1, "the storm warned " + warnings + " times, not once");
        int entries = CountSaid(h, "entry");
        Require(entries == 6, "the sixth reset ran state_entry before its sleep: " + entries + " entries");

        now += 4999;
        tap.PumpFor(TimeSpan.FromMilliseconds(300));
        Require(h.RunStateOf(item) == "Sleeping", "the script woke before the 5 s were up");
        Require(CountSaid(h, "entry") == 6, "state_entry ran before the 5 s were up");
        now += 1;
        if (!tap.PumpUntil(() => CountSaid(h, "entry") == 7, Cap))
            throw new InvalidOperationException("the script never woke from the throttle: " + h.Diagnose(item));

        var sb = new StringBuilder();
        Line(sb, "section reset-storm");
        Line(sb, "reset-sleeps before 0");
        Line(sb, "resets 6");
        Line(sb, "throttled-at 6");
        Line(sb, "reset-sleeps 1");
        Line(sb, "runstate Sleeping");
        Line(sb, "wake 5000");
        Line(sb, "warned " + (warnings == 1 ? "yes" : "no"));
        Line(sb, "warned-count " + warnings);
        Line(sb, "entries 6");
        Line(sb, "entries after wake 7");
        return new Section(h.Engine.Name, sb.ToString());
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// <summary>
    /// A harness for the reset run: the chat throttle off, so that only the reset throttle can put a
    /// script to sleep, and no per-script listen-event cap, so the few driving lines are never refused
    /// whatever the frozen clock does to a rate window.
    /// </summary>
    private static SchedulerHarness ResetHarness(bool yengine)
    {
        var h = new SchedulerHarness(
            cfg => cfg.Configs["InWorldz.Phlox"].Set("ChatThrottle", "false"), withYEngine: yengine);
        RequireEngines(h, yengine);
        h.Engine.ListenManager.MaxListenEventsPerSecond = 0;
        return h;
    }

    /// <summary>One line of chat on the driving channel, as a resident would say it.</summary>
    private static void Drive(SchedulerHarness h, string message)
        => h.Scene.SimChat(message, ChatTypeEnum.Region, 7, h.Prim.AbsolutePosition, "tester", UUID.Random(), false);

    /// <summary>The lines the script said on channel 0, in order. The driving lines are on channel 7.</summary>
    private static string[] ScriptLines(SchedulerHarness h)
        => h.SaidOn.Where(s => s.Channel == 0).Select(s => s.Message).ToArray();

    private static int CountSaid(SchedulerHarness h, string line)
        => h.SaidOn.Count(s => s.Channel == 0 && s.Message == line);

    private static PhloxExecutionScheduler ExeScheduler(SchedulerHarness h)
        => (PhloxExecutionScheduler)h.Engine.GetType()
            .GetField("m_ExeScheduler", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(h.Engine)!;

    private static int TimerHandles(PhloxExecutionScheduler exe)
    {
        var handles = exe.GetType().GetField("m_TimerHandles", BindingFlags.NonPublic | BindingFlags.Instance)!
            .GetValue(exe);
        return ((System.Collections.ICollection)handles).Count;
    }

    private static int ResetSleeps(SchedulerHarness h, UUID item) => h.ApiFor(item).ResetSleepCount;

    private static void Require(bool ok, string problem)
    {
        if (!ok) throw new InvalidOperationException("script oracle reset run: " + problem);
    }

    private static void RequireEngines(SchedulerHarness h, bool yengine)
    {
        if (yengine != (h.YEngine != null))
            throw new InvalidOperationException("YEngine is " + (h.YEngine != null ? "up" : "not up") + " on the scene");
        if (yengine) Console.WriteLine("script oracle: YEngine is on the scene, registered before Phlox");
    }

    private static void Line(StringBuilder sb, string line) => sb.Append(line).Append('\n');

    private static string V(Vector3 v) => F(v.X) + " " + F(v.Y) + " " + F(v.Z);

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
/// <para>
/// Reading the pending list between passes is not enough on its own: a timer wake posts its event inside an
/// execution-scheduler pass (CheckSleepingScripts) and ProcessEventQueue delivers it in that same pass, so the
/// handler would run unseen. The tap therefore also wraps the scheduler's work-arrived callback, which PostEvent
/// calls once the post is in the pending list, and taps there too. An event is wrapped the moment it is posted,
/// whether the post came from between passes or from inside one; the passes themselves are untouched.
/// </para>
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

    /// <summary>How long a group pass waits for the engine's object posts to reach the scheduler.</summary>
    private static readonly TimeSpan SettleCap = TimeSpan.FromSeconds(30);

    public EventTap(SchedulerHarness h, UUID item)
    {
        m_h = h;
        m_item = item;
        m_loader = Field(h.Engine, "m_ScriptLoader");
        m_exe = Field(h.Engine, "m_ExeScheduler");
        m_loaderWork = m_loader.GetType().GetMethod("DoWork")!;
        m_exeWork = m_exe.GetType().GetMethod("DoWork")!;
        m_pending = m_exe.GetType().GetField("m_PendingEvents", BindingFlags.NonPublic | BindingFlags.Instance)!;
        HookPostedEvents();
    }

    /// <summary>
    /// Wraps the execution scheduler's work-arrived callback so <see cref="Tap" /> also runs the moment
    /// <c>PostEvent</c> has put a post in the pending list. A timer wake posts its event inside a pass
    /// (CheckSleepingScripts) and the same pass delivers it, so between-pass sampling would never see it;
    /// with the hook the timer's Completed is wrapped as it is posted, and the scheduler calls it when
    /// the handler finished or the event was dropped. The hook only observes: the original callback runs
    /// first and the passes are untouched.
    /// </summary>
    private void HookPostedEvents()
    {
        FieldInfo field = m_exe.GetType().GetField("m_WorkArrived", BindingFlags.NonPublic | BindingFlags.Instance)!;
        WorkArrivedDelegate original = (WorkArrivedDelegate)field.GetValue(m_exe) ?? (() => { });
        WorkArrivedDelegate hooked = () =>
        {
            original();
            Tap();
        };
        field.SetValue(m_exe, hooked);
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

    /// <summary><see cref="PumpUntil"/> over a group of taps on one engine; false on the cap.</summary>
    public bool PumpGroupUntil(IReadOnlyList<EventTap> group, Func<bool> done, TimeSpan cap)
    {
        var until = DateTime.UtcNow + cap;
        while (!done())
        {
            if (DateTime.UtcNow >= until) return false;
            if (!GroupPassOnce(group)) Thread.Sleep(1);
        }
        return true;
    }

    /// <summary><see cref="PumpFor"/> over a group of taps on one engine.</summary>
    public void PumpGroupFor(IReadOnlyList<EventTap> group, TimeSpan how)
    {
        var until = DateTime.UtcNow + how;
        while (DateTime.UtcNow < until)
            if (!GroupPassOnce(group)) Thread.Sleep(1);
    }

    /// <summary>One DoWork of the execution scheduler alone.</summary>
    public void ExePass()
    {
        m_exeWork.Invoke(m_exe, null);
        CheckRunning();
    }

    /// <summary>
    /// One pass of a group of taps on one engine: the loader's DoWork once, every tap in the
    /// group wraps the pending events of its own item, the engine's object posts are waited
    /// for and every tap wraps again, then the execution scheduler's DoWork once and every tap
    /// checks its item's running event. A tap that pumped alone would let the other items'
    /// events run unwrapped: the scheduler would run an event the tap never saw, and the tap
    /// would miss it. The wait is what makes the second wrap enough: an object post reaches
    /// the scheduler's queue from the thread pool (PhloxEngine.PostObjectEvent and
    /// DrainPrimLane), and ObjectPostsInFlight counts the posts not yet delivered, so at zero
    /// every posted event is on the queue and no post can land between the wrap and the pass
    /// that runs it. Bounded: a post that never lands stops the run.
    /// </summary>
    private bool GroupPassOnce(IReadOnlyList<EventTap> group)
    {
        object l = m_loaderWork.Invoke(m_loader, null);
        foreach (EventTap tap in group) tap.Tap();
        SettleObjectPosts();
        foreach (EventTap tap in group) tap.Tap();
        object e = m_exeWork.Invoke(m_exe, null);
        foreach (EventTap tap in group) tap.CheckRunning();
        return Pending(l) || Pending(e);
    }

    private void SettleObjectPosts()
    {
        var until = DateTime.UtcNow + SettleCap;
        while (m_h.Engine.ObjectPostsInFlight > 0)
        {
            if (DateTime.UtcNow >= until)
                throw new InvalidOperationException("an object event never reached the scheduler");
            Thread.Sleep(1);
        }
    }

    private bool PumpOnce()
    {
        object l = m_loaderWork.Invoke(m_loader, null);
        Tap();
        object e = m_exeWork.Invoke(m_exe, null);
        CheckRunning();
        return Pending(l) || Pending(e);
    }

    internal void Tap()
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

    internal void CheckRunning()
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
