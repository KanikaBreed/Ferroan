// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Buffers.Binary;
using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.Framework.Scenes;
using RegionInfo = OpenSim.Framework.RegionInfo;
using TokenBucket = OpenSim.Region.ClientStack.LindenUDP.TokenBucket;

if (args.Length != 3)
{
    Console.Error.WriteLine("usage: ScriptStatsOracle cases.json digest.json literals.json");
    return 1;
}

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}

if (CultureInfo.CurrentCulture.Name != "en-US")
{
    Console.Error.WriteLine("culture " + CultureInfo.CurrentCulture.Name);
    return 1;
}

if (!BitConverter.IsLittleEndian)
{
    Console.Error.WriteLine("little-endian");
    return 1;
}

const string WantPin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";
string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}
string checkout = Path.Combine(root, "OpenSim-Tranquillity");
if (Git(checkout, "rev-parse", "HEAD") != WantPin)
{
    Console.Error.WriteLine("pin mismatch");
    return 1;
}
if (Git(checkout, "status", "--porcelain").Length != 0)
{
    Console.Error.WriteLine("checkout is dirty");
    return 1;
}

JsonDocument document;
try
{
    document = JsonDocument.Parse(File.ReadAllText(args[0]));
}
catch (Exception ex)
{
    Console.Error.WriteLine(ex.Message);
    return 1;
}

if (document.RootElement.ValueKind != JsonValueKind.Array || document.RootElement.GetArrayLength() == 0)
{
    Console.Error.WriteLine("no cases");
    return 1;
}

long frequency = Stopwatch.Frequency;
var scene = new Scene(new RegionInfo());
SetField(scene, "m_active", true);
var reporter = new SimStatsReporter(scene);
reporter.Close();
// The region words and agent counts a case may set. Without them a case keeps
// the short scene's own values: `new RegionInfo()` and an empty scene graph.
uint defaultRegionX = scene.RegionInfo.RegionLocX;
uint defaultRegionY = scene.RegionInfo.RegionLocY;
int defaultCapacity = (int)GetField(reporter, "m_objectCapacity");
var sender = PacketSender.Open();

var canonical = new StringBuilder();
canonical.Append("ids active=15 eps=31 ms=10 slots active=19 eps=28 ms=37\n");
var literals = new List<object>();

foreach (var item in document.RootElement.EnumerateArray())
{
    if (!item.TryGetProperty("name", out var nameProp) || nameProp.ValueKind != JsonValueKind.String)
    {
        Console.Error.WriteLine("name");
        return 1;
    }
    var name = nameProp.GetString();
    if (!TryInt(item, "active", out var active) || !TryInt(item, "events", out var events))
    {
        Console.Error.WriteLine(name + " count");
        return 1;
    }
    if (!TryBits(item, "per_frame_bits", out var perFrame) || !TryBits(item, "update_bits", out var update))
    {
        Console.Error.WriteLine(name + " bits");
        return 1;
    }
    if (!item.TryGetProperty("frames", out var frames) || frames.ValueKind != JsonValueKind.Array || frames.GetArrayLength() == 0)
    {
        Console.Error.WriteLine(name + " frames");
        return 1;
    }
    if (update <= 0)
    {
        Console.Error.WriteLine(name + " update");
        return 1;
    }

    // statsHeartBeat reads RegionLocX and RegionLocY at report time, the
    // constructor's copy of ObjectCapacity, and GetRootAgentCount and
    // GetChildAgentCount (SimStatsReporter.cs 185, 372-373, 405-409). This
    // reporter is not wired to RecalculateStats, so the counts stay as set.
    int rootAgents = TryInt(item, "root_agents", out var roots) ? roots : 0;
    int childAgents = TryInt(item, "child_agents", out var children) ? children : 0;
    // GetActiveObjectsCount returns m_physicalPrim (SceneGraph.cs 893-896),
    // which AddPhysicalPrim and RemovePhysicalPrim keep; the report reads it
    // apart from the part count.
    int physicalPrims = TryInt(item, "physical_prims", out var physical) ? physical : 0;
    uint regionX = TryInt(item, "region_x", out var x) ? (uint)x : defaultRegionX;
    uint regionY = TryInt(item, "region_y", out var y) ? (uint)y : defaultRegionY;
    int capacity = TryInt(item, "object_capacity", out var cap) ? cap : defaultCapacity;

    var frameInputs = new List<(long Ticks, long Frequency)>();
    foreach (var frame in frames.EnumerateArray())
    {
        if (!TryLong(frame, "ticks", out var ticks) || !TryLong(frame, "frequency", out var frameFrequency) || frameFrequency <= 0)
        {
            Console.Error.WriteLine(name + " frame");
            return 1;
        }
        if (frameFrequency != frequency)
        {
            Console.Error.WriteLine(name + " frequency " + frameFrequency.ToString(CultureInfo.InvariantCulture) + " runtime " + frequency.ToString(CultureInfo.InvariantCulture));
            return 1;
        }
        frameInputs.Add((ticks, frameFrequency));
    }

    float updateSeconds = 1.0f / update;
    byte[] first = null;
    float[] values = null;
    // The reporter reads the live stopwatch. Land updateElapsed on the exact
    // float bin the case names (1s or 2s) so tie-to-even event counts and the
    // rest of the datagram stay fixed. A few dozen nanoseconds of call overhead
    // is estimated and corrected; the attempt count is bounded.
    double overheadMs = 0.05;
    const int MaxAttempts = 4000;
    for (int attempt = 0; attempt < MaxAttempts; attempt++)
    {
        SetField(scene.SceneGraph, "m_activeScripts", active);
        SetField(scene.SceneGraph, "m_numRootAgents", rootAgents);
        SetField(scene.SceneGraph, "m_numChildAgents", childAgents);
        SetField(scene.SceneGraph, "m_physicalPrim", physicalPrims);
        scene.RegionInfo.RegionLocX = regionX;
        scene.RegionInfo.RegionLocY = regionY;
        SetField(reporter, "m_objectCapacity", capacity);
        SetField(reporter, "m_scriptEventsPerSecond", 0);
        reporter.addScriptEvents(events);
        if (item.TryGetProperty("agent_updates", out var agentUpdates))
            reporter.AddAgentUpdates(agentUpdates.GetInt32());
        foreach (var frame in frameInputs)
        {
            SetField(scene, "m_scriptExecutionTime", frame.Ticks);
            long frameMs = scene.GetAndResetScriptExecutionTime();
            reporter.AddFrameStats(1f, 1f, 0f, 0f, 0f, 0f, 0f, frameMs);
        }
        SetField(reporter, "m_prevFrameStatsTS", 0.0d);
        SetField(reporter, "m_FrameStatsTS", item.TryGetProperty("frame_ms", out var ms) ? ms.GetDouble() : 1000.0d);
        double now = Util.GetTimeStampMS();
        double centerMs = FloatBinCenterSeconds(updateSeconds) * 1000.0;
        double timeTmp = now + overheadMs - centerMs;
        SetField(reporter, "m_lastUpdateTS", timeTmp);
        InvokeHeartbeat(reporter);
        double after = (double)GetField(reporter, "m_lastUpdateTS");
        overheadMs = after - now;
        float actualUpdate = (float)((after - timeTmp) / 1000.0);
        if (!FloatBitsEqual(actualUpdate, updateSeconds))
            continue;
        values = (float[])GetField(reporter, "lastReportedSimStats");
        var stats = new SimStats(
            scene.RegionInfo.RegionLocX,
            scene.RegionInfo.RegionLocY,
            scene.RegionInfo.RegionSizeX,
            scene.RegionInfo.RegionSizeY,
            0,
            (uint)(int)GetField(reporter, "m_objectCapacity"),
            values,
            scene.RegionInfo.originRegionID,
            scene.RegionInfo.RegionName ?? "");
        first = sender.Capture(stats);
        break;
    }
    if (first == null || values == null)
    {
        Console.Error.WriteLine(name + " heartbeat");
        return 1;
    }

    float activeScripts = values[(int)StatsIndex.ActiveScripts];
    float scriptMs = values[(int)StatsIndex.ScriptMS];
    float scriptEps = values[(int)StatsIndex.ScriptEps];
    float step = values[(int)StatsIndex.SimPhysicsStepMs];
    if (step != 20f)
    {
        Console.Error.WriteLine(name + " step");
        return 1;
    }
    if (!PacketCarries(first, 15, activeScripts) || !PacketCarries(first, 31, scriptEps) || !PacketCarries(first, 10, scriptMs))
    {
        Console.Error.WriteLine(name + " packet");
        return 1;
    }
    if (!FloatBitsEqual(activeScripts, active) || !FloatBitsEqual(scriptMs, ExpectedMs(frameInputs, perFrame)) || !FloatBitsEqual(scriptEps, (float)Math.Round(events * update)))
    {
        Console.Error.WriteLine(name + " reporter " + Hex(scriptMs) + " " + Hex(scriptEps) + " " + Hex(activeScripts));
        return 1;
    }

    var block = new byte[24];
    WritePair(block, 0, 15, activeScripts);
    WritePair(block, 8, 31, scriptEps);
    WritePair(block, 16, 10, scriptMs);
    var blockHex = Convert.ToHexString(block).ToLowerInvariant();
    var packetHex = Convert.ToHexString(first).ToLowerInvariant();
    var activeHex = Hex(activeScripts);
    var msHex = Hex(scriptMs);
    var epsHex = Hex(scriptEps);
    canonical.Append(name).Append(" active=").Append(activeHex)
        .Append(" ms=").Append(msHex)
        .Append(" eps=").Append(epsHex)
        .Append(" block=").Append(blockHex)
        .Append(" packet=").Append(packetHex)
        .Append('\n');
    literals.Add(new
    {
        name,
        last_reported_sim_fps = Hex(reporter.LastReportedSimFPS),
        active = activeHex,
        script_ms = msHex,
        script_eps = epsHex,
        block = blockHex,
        packet = packetHex,
    });
}

var digest = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
var options = new JsonSerializerOptions { WriteIndented = true };
File.WriteAllText(args[1], JsonSerializer.Serialize(new
{
    runtime = "10.0.14",
    pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
    cases = document.RootElement.GetArrayLength(),
    digest,
}, options) + "\n");
File.WriteAllText(args[2], JsonSerializer.Serialize(new
{
    runtime = "10.0.14",
    pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
    order = "active,eps,ms",
    cases = literals,
}, options) + "\n");
Console.WriteLine(document.RootElement.GetArrayLength().ToString(CultureInfo.InvariantCulture) + " cases " + digest);
return 0;

static float ExpectedMs(List<(long Ticks, long Frequency)> frames, float perFrame)
{
    float sum = 0;
    foreach (var frame in frames)
    {
        long frameMs = (frame.Ticks * 1000L) / frame.Frequency;
        sum += frameMs;
    }
    return sum * perFrame;
}

static bool PacketCarries(byte[] packet, uint id, float value)
{
    if (packet.Length < 27)
        return false;
    int count = packet[26];
    int pos = 27;
    for (int i = 0; i < count; i++)
    {
        if (pos + 8 > packet.Length)
            return false;
        uint found = BinaryPrimitives.ReadUInt32LittleEndian(packet.AsSpan(pos, 4));
        float foundValue = BinaryPrimitives.ReadSingleLittleEndian(packet.AsSpan(pos + 4, 4));
        if (found == id)
            return FloatBitsEqual(foundValue, value);
        pos += 8;
    }
    return false;
}

static bool FloatBitsEqual(float left, float right)
{
    return BitConverter.SingleToInt32Bits(left) == BitConverter.SingleToInt32Bits(right);
}

static double FloatBinCenterSeconds(float target)
{
    float down = MathF.BitDecrement(target);
    float up = MathF.BitIncrement(target);
    double low = ((double)down + target) * 0.5;
    double high = ((double)target + up) * 0.5;
    return (low + high) * 0.5;
}

static void InvokeHeartbeat(SimStatsReporter reporter)
{
    MethodInfo method = typeof(SimStatsReporter).GetMethod("statsHeartBeat", BindingFlags.Instance | BindingFlags.NonPublic)
        ?? throw new InvalidOperationException("statsHeartBeat was not found");
    try
    {
        method.Invoke(reporter, new object[] { null, EventArgs.Empty });
    }
    catch (TargetInvocationException exception)
    {
        throw exception.InnerException ?? exception;
    }
}

static object GetField(object target, string name)
{
    FieldInfo field = Field(target.GetType(), name);
    return field.GetValue(target);
}

static void SetField(object target, string name, object value)
{
    Field(target.GetType(), name).SetValue(target, value);
}

static FieldInfo Field(Type type, string name)
{
    for (Type cursor = type; cursor != null; cursor = cursor.BaseType)
    {
        FieldInfo field = cursor.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
        if (field != null)
            return field;
    }
    throw new InvalidOperationException(name + " was not found");
}

static bool TryInt(JsonElement item, string name, out int value)
{
    value = 0;
    return item.TryGetProperty(name, out var prop) && prop.TryGetInt32(out value);
}

static bool TryLong(JsonElement item, string name, out long value)
{
    value = 0;
    return item.TryGetProperty(name, out var prop) && prop.TryGetInt64(out value);
}

static bool TryBits(JsonElement item, string name, out float value)
{
    value = 0;
    if (!item.TryGetProperty(name, out var prop) || prop.ValueKind != JsonValueKind.String)
        return false;
    var text = prop.GetString();
    if (text == null || text.Length != 8 || !uint.TryParse(text, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var bits))
        return false;
    value = BitConverter.UInt32BitsToSingle(bits);
    return true;
}

static string Hex(float value) => BitConverter.SingleToUInt32Bits(value).ToString("x8", CultureInfo.InvariantCulture);

static void WritePair(byte[] block, int at, uint id, float value)
{
    BinaryPrimitives.WriteUInt32LittleEndian(block.AsSpan(at, 4), id);
    BinaryPrimitives.WriteSingleLittleEndian(block.AsSpan(at + 4, 4), value);
}

static string Git(string checkout, string command, string arg)
{
    var run = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo
    {
        FileName = "git",
        ArgumentList = { "-C", checkout, command, arg },
        RedirectStandardOutput = true,
        UseShellExecute = false,
    });
    if (run == null)
        return "";
    string text = run.StandardOutput.ReadToEnd().Trim();
    run.WaitForExit();
    return run.ExitCode == 0 ? text : "";
}

sealed class PacketSender
{
    readonly LLClientView _view;
    readonly LLUDPClient _client;

    PacketSender(LLClientView view, LLUDPClient client)
    {
        _view = view;
        _client = client;
    }

    public static PacketSender Open()
    {
        var server = (LLUDPServer)RuntimeHelpers.GetUninitializedObject(typeof(LLUDPServer));
        var rates = new ThrottleRates(new IniConfigSource(new StringReader("")));
        var parent = new TokenBucket(null, rates.Total, rates.Total);
        var client = new LLUDPClient(server, rates, parent, 1, UUID.Zero, new IPEndPoint(IPAddress.Loopback, 9), 0, 0);
        var view = (LLClientView)RuntimeHelpers.GetUninitializedObject(typeof(LLClientView));
        SetMember(view, "m_udpServer", server);
        SetMember(view, "m_udpClient", client);
        return new PacketSender(view, client);
    }

    public byte[] Capture(SimStats stats)
    {
        _view.SendSimStats(stats);
        var boxes = (Array)GetMember(_client, "m_packetOutboxes");
        var queue = boxes.GetValue((int)ThrottleOutPacketType.Task);
        var dequeue = queue.GetType().GetMethod("Dequeue");
        object[] args = { null };
        if (dequeue == null || dequeue.Invoke(queue, args) is not true || args[0] is not OutgoingPacket packet)
            throw new InvalidOperationException("SimStats was not queued");
        int length = packet.Buffer.DataLength;
        if (length <= 0 || length > packet.Buffer.Data.Length)
            throw new InvalidOperationException("SimStats length");
        var copy = new byte[length];
        Buffer.BlockCopy(packet.Buffer.Data, 0, copy, 0, length);
        return copy;
    }

    static object GetMember(object target, string name)
    {
        return Member(target.GetType(), name).GetValue(target);
    }

    static void SetMember(object target, string name, object value)
    {
        Member(target.GetType(), name).SetValue(target, value);
    }

    static FieldInfo Member(Type type, string name)
    {
        for (Type cursor = type; cursor != null; cursor = cursor.BaseType)
        {
            FieldInfo field = cursor.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
            if (field != null)
                return field;
        }
        throw new InvalidOperationException(name + " was not found");
    }
}
