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
//   random.txt   The P4.F1.6 random numbers and keys (Q340): a verdict
//                script (random.lsl, with random.slua its SLua twin, which the
//                Rust consumer runs) that says one verdict line per case, and
//                a throw script whose iwIntRandRange(0, 2147483647) stops it:
//                the say before, the shout on DEBUG_CHANNEL, the killed state,
//                and the say that never comes. The random values behind the
//                verdicts are not recorded; the row compares their range,
//                type and equal-bound results, not bits.
//
// digest.txt is SHA-256 of default.txt and flood.txt joined; random.txt is
// checked on its own lines. --yengine stands YEngine up first, as a region
// running both engines does; the files must not change.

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

    private const string FloodScript =
        "default\n{\n    state_entry()\n    {\n        llSleep(600.0);\n    }\n"
        + "    touch_start(integer n)\n    {\n    }\n"
        + "    timer()\n    {\n    }\n"
        + "    on_rez(integer p)\n    {\n    }\n}\n";

    // The random run (P4.F1.6, Q340). The verdict script and its SLua twin say
    // one line per case: the case name, the engine's type word for the result
    // (llGetListEntryType and the SLua engine's own answer share the numbering
    // 1 int, 2 float, 4 key), and the range or equal-bound verdict. Every line
    // is deterministic even though the values behind it are not: llFrand(0) is
    // zero, the equal-bound forms return the bound, iwIntRandRange with
    // int.MinValue below and int.MaxValue above returns int.MinValue (Random.Next
    // takes equal bounds), and every range check is inclusive, so a float that
    // rounds up to its upper bound still says "in". The LSL form follows the
    // pin's grammar in two places where it differs from the SL dialect: a user
    // function is a top-level funcDef (a state block takes eventDefs only, and
    // an untyped in-block name compiles to nothing), and a for loop's init is
    // an expression, so the counter is declared before it. Neither grammar has
    // a ternary, so the lines are built with if/else.
    private const string RandomScript =
        """
        string typeName(integer t)
        {
            if (t == 1) return "int";
            if (t == 2) return "float";
            if (t == 4) return "key";
            return "type" + (string)t;
        }

        integer keyShape(string s)
        {
            if (llStringLength(s) != 36) return 0;
            list hex = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f"];
            integer i = 0;
            for (; i < 36; i = i + 1)
            {
                string c = llGetSubString(s, i, i);
                if (i == 8 || i == 13 || i == 18 || i == 23)
                {
                    if (c != "-") return 0;
                }
                else if (llListFindList(hex, [c]) < 0)
                {
                    return 0;
                }
            }
            return 1;
        }

        default
        {
            state_entry()
            {
                string verdicts = "";
                float f0 = llFrand(0.0);
                string v0 = "nonzero";
                if (f0 == 0.0) v0 = "zero";
                verdicts = verdicts + "frand0 " + typeName(llGetListEntryType([f0], 0)) + " " + v0 + "\n";
                float f1 = llFrand(5.0);
                string v1 = "out";
                if (f1 >= 0.0 && f1 <= 5.0) v1 = "in";
                verdicts = verdicts + "frandpos " + typeName(llGetListEntryType([f1], 0)) + " " + v1 + "\n";
                float f2 = llFrand(-5.0);
                string v2 = "out";
                if (f2 <= 0.0 && f2 >= -5.0) v2 = "in";
                verdicts = verdicts + "frandneg " + typeName(llGetListEntryType([f2], 0)) + " " + v2 + "\n";
                key k = llGenerateKey();
                string v3 = "bad";
                if (keyShape((string)k)) v3 = "ok";
                verdicts = verdicts + "key " + typeName(llGetListEntryType([k], 0)) + " " + v3 + "\n";
                integer i0 = iwIntRand(0);
                string v4 = "nonzero";
                if (i0 == 0) v4 = "zero";
                verdicts = verdicts + "intrand0 " + typeName(llGetListEntryType([i0], 0)) + " " + v4 + "\n";
                integer i1 = iwIntRand(100);
                string v5 = "out";
                if (i1 >= 0 && i1 <= 100) v5 = "in";
                verdicts = verdicts + "intrandpos " + typeName(llGetListEntryType([i1], 0)) + " " + v5 + "\n";
                integer i2 = iwIntRand(-100);
                string v6 = "out";
                if (i2 <= 0 && i2 >= -100) v6 = "in";
                verdicts = verdicts + "intrandneg " + typeName(llGetListEntryType([i2], 0)) + " " + v6 + "\n";
                integer e1 = iwIntRandRange(7, 7);
                string v7 = "ne";
                if (e1 == 7) v7 = "eq";
                verdicts = verdicts + "intrandequal " + typeName(llGetListEntryType([e1], 0)) + " " + v7 + "\n";
                integer r1 = iwIntRandRange(9, 3);
                string v8 = "out";
                if (r1 >= 3 && r1 <= 9) v8 = "in";
                verdicts = verdicts + "intrandrev " + typeName(llGetListEntryType([r1], 0)) + " " + v8 + "\n";
                integer n1 = iwIntRandRange(-5, 5);
                string v9 = "out";
                if (n1 >= -5 && n1 <= 5) v9 = "in";
                verdicts = verdicts + "intrandnorm " + typeName(llGetListEntryType([n1], 0)) + " " + v9 + "\n";
                integer w = iwIntRandRange(-2147483648, 2147483647);
                string v10 = "ne";
                if (w == -2147483648) v10 = "eq";
                verdicts = verdicts + "intrandwrap " + typeName(llGetListEntryType([w], 0)) + " " + v10 + "\n";
                float e2 = iwFrandRange(2.5, 2.5);
                string v11 = "ne";
                if (e2 == 2.5) v11 = "eq";
                verdicts = verdicts + "frangequal " + typeName(llGetListEntryType([e2], 0)) + " " + v11 + "\n";
                float r2 = iwFrandRange(4.5, 1.5);
                string v12 = "out";
                if (r2 >= 1.5 && r2 <= 4.5) v12 = "in";
                verdicts = verdicts + "frangerev " + typeName(llGetListEntryType([r2], 0)) + " " + v12 + "\n";
                float n2 = iwFrandRange(-1.5, 2.5);
                string v13 = "out";
                if (n2 >= -1.5 && n2 <= 2.5) v13 = "in";
                // The last line carries no "\n", so the message is the fourteen
                // lines joined exactly as the SLua twin's table.concat makes it.
                verdicts = verdicts + "franorm " + typeName(llGetListEntryType([n2], 0)) + " " + v13;
                llSay(0, verdicts);
            }
        }
        """;

    // The SLua twin of the verdict script, which the Rust consumer runs on the
    // Ferroan engine: an LSL script cannot call an `iw*` name (the engine's
    // builtins table declares only the `ll` family), so the Ferroan side of
    // this row runs as SLua. The engine's VM keeps integer and double values
    // apart and refuses to compare or mix them, so each integer result is read
    // through tonumber() before its range check; the type word comes from the
    // raw value. The key is checked as the lowercase 8-4-4-4-12 hex the
    // recording's UUID form is.
    private const string RandomSluaScript =
        """
        local function typeName(t)
            if t == 1 then return "int" end
            if t == 2 then return "float" end
            if t == 4 then return "key" end
            return "type" .. tostring(t)
        end

        local function entryType(v)
            return llcompat.GetListEntryType({ v }, 0)
        end

        local lines = {}

        local f0 = ll.Frand(0)
        lines[#lines + 1] = "frand0 " .. typeName(entryType(f0)) .. " " .. (f0 == 0 and "zero" or "nonzero")

        local f1 = ll.Frand(5)
        lines[#lines + 1] = "frandpos " .. typeName(entryType(f1)) .. " " .. (f1 >= 0 and f1 <= 5 and "in" or "out")

        local f2 = ll.Frand(-5)
        lines[#lines + 1] = "frandneg " .. typeName(entryType(f2)) .. " " .. (f2 <= 0 and f2 >= -5 and "in" or "out")

        local k = ll.GenerateKey()
        local s = tostring(k)
        local hex = "0123456789abcdef-"
        local shape = #s == 36
        for i = 1, 36 do
            local c = string.sub(s, i, i)
            if i == 9 or i == 14 or i == 19 or i == 24 then
                if c ~= "-" then shape = false end
            elseif string.find(hex, c, 1, true) == nil then
                shape = false
            end
        end
        lines[#lines + 1] = "key " .. typeName(entryType(k)) .. " " .. (shape and "ok" or "bad")

        local i0 = iw.IntRand(0)
        local t0 = tonumber(i0)
        lines[#lines + 1] = "intrand0 " .. typeName(entryType(i0)) .. " " .. (t0 == 0 and "zero" or "nonzero")

        local i1 = iw.IntRand(100)
        local t1 = tonumber(i1)
        lines[#lines + 1] = "intrandpos " .. typeName(entryType(i1)) .. " " .. (t1 >= 0 and t1 <= 100 and "in" or "out")

        local i2 = iw.IntRand(-100)
        local t2 = tonumber(i2)
        lines[#lines + 1] = "intrandneg " .. typeName(entryType(i2)) .. " " .. (t2 <= 0 and t2 >= -100 and "in" or "out")

        local e1 = iw.IntRandRange(7, 7)
        local te1 = tonumber(e1)
        lines[#lines + 1] = "intrandequal " .. typeName(entryType(e1)) .. " " .. (te1 == 7 and "eq" or "ne")

        local r1 = iw.IntRandRange(9, 3)
        local tr1 = tonumber(r1)
        lines[#lines + 1] = "intrandrev " .. typeName(entryType(r1)) .. " " .. (tr1 >= 3 and tr1 <= 9 and "in" or "out")

        local n1 = iw.IntRandRange(-5, 5)
        local tn1 = tonumber(n1)
        lines[#lines + 1] = "intrandnorm " .. typeName(entryType(n1)) .. " " .. (tn1 >= -5 and tn1 <= 5 and "in" or "out")

        local w = iw.IntRandRange(-2147483648, 2147483647)
        local tw = tonumber(w)
        lines[#lines + 1] = "intrandwrap " .. typeName(entryType(w)) .. " " .. (tw == -2147483648 and "eq" or "ne")

        local e2 = iw.FrandRange(2.5, 2.5)
        lines[#lines + 1] = "frangequal " .. typeName(entryType(e2)) .. " " .. (e2 == 2.5 and "eq" or "ne")

        local r2 = iw.FrandRange(4.5, 1.5)
        lines[#lines + 1] = "frangerev " .. typeName(entryType(r2)) .. " " .. (r2 >= 1.5 and r2 <= 4.5 and "in" or "out")

        local n2 = iw.FrandRange(-1.5, 2.5)
        lines[#lines + 1] = "franorm " .. typeName(entryType(n2)) .. " " .. (n2 >= -1.5 and n2 <= 2.5 and "in" or "out")

        ll.Say(0, table.concat(lines, "\n"))
        """;

    // The throw script: iwIntRandRange(0, 2147483647) reaches Random.Next with
    // max + 1 wrapped to int.MinValue, which throws ArgumentOutOfRangeException
    // and stops the script. Both ids are pinned, so the shout's asset id and
    // the whole text are fixed.
    private const string RandomThrowScript =
        """
        default
        {
            state_entry()
            {
                llSay(0, "before");
                integer w = iwIntRandRange(0, 2147483647);
                llSay(0, "after");
            }
        }
        """;

    private static readonly UUID ThrowAsset = new("00000000-0000-0000-0000-000000005555");
    private static readonly UUID ThrowItem = new("00000000-0000-0000-0000-000000006666");

    // The fourteen deterministic verdict lines the verdict script must say, in
    // order. A run that disagrees is a finding, not a recording.
    private static readonly string[] ExpectedVerdicts =
    {
        "frand0 float zero",
        "frandpos float in",
        "frandneg float in",
        "key key ok",
        "intrand0 int zero",
        "intrandpos int in",
        "intrandneg int in",
        "intrandequal int eq",
        "intrandrev int in",
        "intrandnorm int in",
        "intrandwrap int eq",
        "frangequal float eq",
        "frangerev float in",
        "franorm float in",
    };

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
        string random;
        try
        {
            defaults = RunDefault(revision, yengine);
            flood = RunFlood(revision, yengine);
            random = RunRandom(revision, yengine);
        }
        catch (Exception e)
        {
            Console.Error.WriteLine("script oracle: " + e);
            return 1;
        }

        var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
        byte[] defaultBytes = utf8.GetBytes(defaults);
        byte[] floodBytes = utf8.GetBytes(flood);
        byte[] randomBytes = utf8.GetBytes(random);
        string digest = Hex(SHA256.HashData(defaultBytes.Concat(floodBytes).ToArray())) + "\n";
        var files = new (string Name, byte[] Bytes)[]
        {
            ("default.txt", defaultBytes),
            ("flood.txt", floodBytes),
            ("flood.lsl", utf8.GetBytes(FloodScript)),
            ("random.txt", randomBytes),
            ("random.lsl", utf8.GetBytes(RandomScript)),
            ("random.slua", utf8.GetBytes(RandomSluaScript)),
            ("random-throw.lsl", utf8.GetBytes(RandomThrowScript)),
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

    // ── Random numbers and keys (P4.F1.6) ────────────────────────────────────

    /// <summary>
    /// The two random runs. The verdict run says the fourteen deterministic
    /// lines, each checked against <see cref="ExpectedVerdicts"/>; the throw run
    /// stops on iwIntRandRange(0, 2147483647) and is recorded as its say, shout,
    /// channel and killed state. The harness captures every chat a script says
    /// through Scene.EventManager.OnChatFromWorld, so the shout on DEBUG_CHANNEL
    /// and the say before it are both observed on the real path.
    /// </summary>
    private static string RunRandom(string revision, bool yengine)
    {
        // A source that does not compile is a finding about this row's scripts
        // themselves, and the probe answers it in a second instead of a harness
        // run: the loader's bookkeeping shows a failed compile only as "nothing
        // loaded" until its own log is read.
        string verdictCompile = CompileProbe(RandomScript);
        if (verdictCompile != "compiled")
            throw new InvalidOperationException("the random verdict script does not compile: " + verdictCompile);
        string throwCompile = CompileProbe(RandomThrowScript);
        if (throwCompile != "compiled")
            throw new InvalidOperationException("the throw script does not compile: " + throwCompile);

        string verdictMessage;
        string engine;
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            engine = h.Engine.Name;
            UUID item = h.RezScript(RandomScript);
            var tap = new EventTap(h, item);
            // A compile that fails answers here at once, in the editor's form,
            // instead of a pump that never sees the script start.
            tap.PumpFor(TimeSpan.FromMilliseconds(300));
            string compileErrors = CompileErrors(h, item);
            if (compileErrors.Length > 0)
                throw new InvalidOperationException("the random verdict script did not compile: " + compileErrors);
            if (!tap.PumpUntil(() => tap.Finished(SupportedEventList.Events.STATE_ENTRY) && h.Said.Count > 0, Cap))
                throw new InvalidOperationException(
                    "the random verdict script did not finish state_entry: " + h.Diagnose(item)
                    + ", compile: " + CompileErrors(h, item));
            // A fixed window after it, so a line that comes later is seen too.
            tap.PumpFor(TimeSpan.FromMilliseconds(500));
            if (h.RunStateOf(item) != "Waiting")
                throw new InvalidOperationException("the random verdict script is " + h.RunStateOf(item) + ": " + h.Diagnose(item));
            var said = h.SaidOn;
            if (said.Count != 1 || said[0].Channel != 0)
                throw new InvalidOperationException(
                    "the random verdict script said " + said.Count + " chat(s), first on channel "
                    + (said.Count > 0 ? said[0].Channel.ToString() : "none"));
            verdictMessage = said[0].Message;
        }

        string[] lines = verdictMessage.Split('\n');
        if (lines.Length != ExpectedVerdicts.Length)
            throw new InvalidOperationException(
                "the verdict script said " + lines.Length + " lines, expected " + ExpectedVerdicts.Length);
        for (int i = 0; i < lines.Length; i++)
        {
            if (lines[i] != ExpectedVerdicts[i])
                throw new InvalidOperationException(
                    "verdict line " + (i + 1) + " is \"" + lines[i] + "\", expected \"" + ExpectedVerdicts[i] + "\"");
        }

        string shout;
        using (var h = new SchedulerHarness(withYEngine: yengine))
        {
            RequireEngines(h, yengine);
            UUID item = h.RezScript(RandomThrowScript, ThrowAsset, ThrowItem);
            var tap = new EventTap(h, item);
            tap.PumpFor(TimeSpan.FromMilliseconds(300));
            string compileErrors = CompileErrors(h, item);
            if (compileErrors.Length > 0)
                throw new InvalidOperationException("the throw script did not compile: " + compileErrors);
            if (!tap.PumpUntil(() => h.RunStateOf(item) == "Killed", Cap))
                throw new InvalidOperationException(
                    "the throw script was not killed: " + h.RunStateOf(item) + ": " + h.Diagnose(item)
                    + ", compile: " + CompileErrors(h, item));
            tap.PumpFor(TimeSpan.FromMilliseconds(200));
            var said = h.SaidOn;
            if (said.Count != 2)
                throw new InvalidOperationException(
                    "the throw script scene said " + said.Count + " chats, expected the say before the throw and the shout");
            if (said[0].Channel != 0 || said[0].Message != "before")
                throw new InvalidOperationException(
                    "the throw script's first chat is channel " + said[0].Channel + " \"" + said[0].Message
                    + "\", expected channel 0 \"before\"");
            if (said[1].Channel != 2147483647)
                throw new InvalidOperationException(
                    "the throw shout is on channel " + said[1].Channel + ", not DEBUG_CHANNEL 2147483647");
            string head = "Script error: Script " + ThrowAsset + " encountered a problem and was stopped: ";
            if (!said[1].Message.StartsWith(head, StringComparison.Ordinal))
                throw new InvalidOperationException(
                    "the throw shout is \"" + said[1].Message + "\", expected it to start \"" + head + "\"");
            if (!said[1].Message.Contains("cannot be greater than maxValue", StringComparison.Ordinal))
                throw new InvalidOperationException(
                    "the throw shout does not carry Random.Next's message: \"" + said[1].Message + "\"");
            shout = said[1].Message;
        }

        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "engine " + engine);
        Line(sb, "script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(RandomScript))));
        Line(sb, "slua " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(RandomSluaScript))));
        foreach (string line in ExpectedVerdicts) Line(sb, "verdict " + line);
        Line(sb, "throw script " + Hex(SHA256.HashData(Encoding.UTF8.GetBytes(RandomThrowScript))));
        Line(sb, "throw asset " + ThrowAsset);
        Line(sb, "throw said 0 " + Hex(Encoding.UTF8.GetBytes("before")));
        Line(sb, "throw state Killed");
        Line(sb, "throw shout 2147483647 " + Hex(Encoding.UTF8.GetBytes(shout)));
        return sb.ToString();
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// <summary>
    /// The compile errors of one rezzed item, in the engine's "(line,col) Error:"
    /// form, joined. Empty when the compile succeeded. The query blocks until the
    /// item's compile has posted its errors, bounded by the region's own wait.
    /// </summary>
    private static string CompileErrors(SchedulerHarness h, UUID item)
    {
        var texts = new List<string>();
        foreach (var e in h.Engine.GetScriptErrors(item)) texts.Add((string)e);
        return string.Join(" | ", texts);
    }

    /// <summary>
    /// Compiles one LSL source through the same ANTLR front end the loader's
    /// compile thread uses — no Phlox header, and the source is not an `--`
    /// script, so the loader takes its LSL branch. "compiled" when the front end
    /// returned a script and the listener heard no error; otherwise the
    /// compiler's own lines, or what it threw.
    /// </summary>
    private static string CompileProbe(string source)
    {
        var listener = new ErrorCollector();
        try
        {
            var frontend = new InWorldz.Phlox.Glue.CompilerFrontend(listener, ".");
            InWorldz.Phlox.VM.CompiledScript compiled = frontend.Compile(source);
            if (compiled != null && !listener.HasErrors()) return "compiled";
        }
        catch (Exception e)
        {
            return "the compiler threw: " + e;
        }
        return listener.Errors.Count > 0
            ? string.Join(" | ", listener.Errors)
            : "the compiler returned no script and reported no error";
    }

    /// <summary>The compiler listener of <see cref="CompileProbe"/>: keeps the errors, drops the info.</summary>
    private sealed class ErrorCollector : InWorldz.Phlox.Types.ILSLListener
    {
        private readonly List<string> m_errors = new();

        public IReadOnlyList<string> Errors => m_errors;

        public void Info(string message) { }

        public void Error(string message) => m_errors.Add(message);

        public bool HasErrors() => m_errors.Count > 0;

        public void CompilationFinished() { }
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
