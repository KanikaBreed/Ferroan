// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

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
using OpenSim.Region.CoreModules.World.Estate;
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

// One root for the build and the check. The project binds the root it compiled
// against into the assembly as metadata, and the pin is the one
// docs/REFERENCES.md records for the `OpenSim-Tranquillity` row, which is the
// revision P5.78 cites. A run therefore cannot record a fixture from a tree it
// was not built at, and the two cannot disagree.
string builtRoot = Assembly.GetEntryAssembly()?
    .GetCustomAttributes<AssemblyMetadataAttribute>()
    .FirstOrDefault(attribute => attribute.Key == "FerroanRef")?.Value;
if (string.IsNullOrEmpty(builtRoot))
{
    Console.Error.WriteLine("script-stats: the assembly carries no FerroanRef metadata; build it from the project, not a copied output");
    return 1;
}
if (!Path.IsPathFullyQualified(builtRoot))
{
    Console.Error.WriteLine("script-stats: the reference root " + builtRoot + " is not an absolute path");
    return 1;
}
string envRoot = Environment.GetEnvironmentVariable("FERROAN_REF");
if (!string.IsNullOrEmpty(envRoot) && !string.Equals(Path.GetFullPath(envRoot), Path.GetFullPath(builtRoot), StringComparison.Ordinal))
{
    Console.Error.WriteLine("script-stats: built from " + builtRoot + " but FERROAN_REF names " + envRoot);
    return 1;
}
string WantPin = ReferencePins.Revision("OpenSim-Tranquillity");
string root = builtRoot;
string checkout = Path.Combine(root, "OpenSim-Tranquillity");
if (Git(checkout, "rev-parse", "HEAD") != WantPin)
{
    Console.Error.WriteLine("pin mismatch: built against " + checkout + " at " + Git(checkout, "rev-parse", "HEAD") + ", REFERENCES.md records " + WantPin);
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
// The report's own `SimStats`, which carries the regionFlags the heartbeat
// read from the estate module (`SimStatsReporter.cs` 260-266 and 405-412).
// The datagram is captured from it, so the recorded packet carries the word
// the pinned module computed. A case that names no settings object leaves the
// module null, and the heartbeat answers 0 as the short scene always did.
SimStats reported = null;
reporter.OnSendStatsResult += stats => reported = stats;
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
    // `m_unAckedBytes`, the byte total `statsHeartBeat` copies into slot 15
    // (SimStatsReporter.cs 383) and `SendSimStats` divides by 1024 on the wire
    // (LLClientView.cs 6144-6152). Absent keeps the default every case without
    // the field records, 0.
    int unackedBytes = TryInt(item, "unacked_bytes", out var unacked) ? unacked : 0;
    // `m_agentMS`, the frame's agent milliseconds: `AddFrameStats` takes it as
    // its third argument (SimStatsReporter.cs 459-468) and `statsHeartBeat`
    // scales the sum by `perframefactor` into slot 16, `StatsIndex.AgentMS`
    // (300, 349, 384). It is the stat immediately after the unacked-byte slot,
    // so a case that sets it tells the recording apart from a division applied
    // to a window of slots. Absent keeps 0, which is what every other case
    // passes and what the field initialises to.
    int agentMs = TryInt(item, "agent_ms", out var agent) ? agent : 0;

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
    // The estate module's settings pair. A case that names either settings
    // object runs the pinned `EstateManagementModule.GetRegionFlags`
    // (`EstateManagementModule.cs` 134-191) through the reporter's own
    // `estateModule` field, which `statsHeartBeat` calls at 262-266; one that
    // names neither keeps the short scene's null module, which the heartbeat
    // answers with 0. An absent flag keeps the C# fresh default, which is what
    // `RegionInfo`'s getters create when no row loaded.
    reported = null;
    SetField(reporter, "estateModule", null);
    scene.RegionInfo.RegionSettings = null;
    scene.RegionInfo.EstateSettings = null;
    bool hasRegionSettings = item.TryGetProperty("region_settings", out var regionSettings);
    bool hasEstateSettings = item.TryGetProperty("estate_settings", out var estateSettings);
    if (hasRegionSettings || hasEstateSettings)
    {
        var region = new RegionSettings();
        if (regionSettings.ValueKind == JsonValueKind.Object)
            ApplyBoolFlags(regionSettings, region);
        var estate = new EstateSettings();
        if (estateSettings.ValueKind == JsonValueKind.Object)
            ApplyBoolFlags(estateSettings, estate);
        scene.RegionInfo.RegionSettings = region;
        scene.RegionInfo.EstateSettings = estate;
        var module = new EstateManagementModule();
        // `Scene` has a private setter; `AddRegion` would also build the
        // telehub manager, the command set and the timer, which this report
        // never reads.
        typeof(EstateManagementModule).GetProperty("Scene").GetSetMethod(true)
            .Invoke(module, new object[] { scene });
        SetField(reporter, "estateModule", module);
    }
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
        // The production feed. `Scene.SubscribeToClientNetworkEvents`
        // (Scene.cs 3719) subscribes `StatsReporter.AddPacketsStats` to every
        // client's `OnNetworkStatsUpdate`, and `LLUDPClient.SendPacketStats`
        // (LLUDPClient.cs 349-361) raises it from `LLUDPServer.cs` 1435-1439
        // on each ping check at least three seconds after the last report.
        // `AddPacketsStats` (SimStatsReporter.cs 549-553) assigns the two
        // packet counters and adds the byte total through `AddunAckedBytes`
        // (517-521), which clamps a negative sum to 0. No case here names a
        // packet counter, so both stay 0, the value the other cases leave.
        // `ResetValues` (450) clears the total after every report, so this runs
        // per attempt and cannot accumulate across them.
        reporter.AddPacketsStats(0, 0, unackedBytes);
        if (item.TryGetProperty("agent_updates", out var agentUpdates))
            reporter.AddAgentUpdates(agentUpdates.GetInt32());
        foreach (var frame in frameInputs)
        {
            SetField(scene, "m_scriptExecutionTime", frame.Ticks);
            long frameMs = scene.GetAndResetScriptExecutionTime();
            reporter.AddFrameStats(1f, 1f, agentMs, 0f, 0f, 0f, 0f, frameMs);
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
        // The report's own `SimStats` (`SimStatsReporter.cs` 405-412), which
        // carries the regionFlags the heartbeat read from the estate module at
        // 260-266. The datagram is captured from it, so the recording carries
        // the word the pinned method computed rather than a zero the sender
        // was handed.
        first = sender.Capture(reported);
        break;
    }
    if (first == null || values == null || reported == null)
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
    // The reporter's array keeps the byte count and only the sender rescales
    // it: `AddunAckedBytes` clamps a negative sum to 0 (SimStatsReporter.cs
    // 517-521), `statsHeartBeat` stores it at slot 15 (383), and
    // `SendSimStats` writes `StatsValues[i] / 1024` for that slot alone
    // (LLClientView.cs 6144-6153).
    float unackedRaw = values[(int)StatsIndex.UnAckedBytes];
    float unackedKb = unackedRaw / 1024;
    int expectedRaw = unackedBytes < 0 ? 0 : unackedBytes;
    if (!FloatBitsEqual(unackedRaw, expectedRaw))
    {
        Console.Error.WriteLine(name + " unacked " + unackedRaw.ToString(CultureInfo.InvariantCulture) + " expected " + expectedRaw.ToString(CultureInfo.InvariantCulture));
        return 1;
    }
    if (!PacketCarries(first, SimStats.StatsIndexID[(int)StatsIndex.UnAckedBytes], unackedKb))
    {
        Console.Error.WriteLine(name + " unacked packet " + Hex(unackedKb));
        return 1;
    }
    // Slot 16, `StatsIndex.AgentMS`, the stat immediately after the unacked
    // byte, goes out raw. A case that sets it tells the recording apart from a
    // division applied to a window of slots rather than to slot 15 alone.
    float agentMsSlot = values[(int)StatsIndex.AgentMS];
    if (!PacketCarries(first, SimStats.StatsIndexID[(int)StatsIndex.AgentMS], agentMsSlot))
    {
        Console.Error.WriteLine(name + " agent ms packet " + Hex(agentMsSlot));
        return 1;
    }
    // The report's region flags are the estate module's word
    // (`SimStatsReporter.cs` 260-266, 408), and `SendSimStats` writes it at
    // offset 18 (`LLClientView.cs` 6134-6137). A case with no estate module
    // records 0, as every case before the estate rows did.
    uint regionFlags = reported.RegionFlags;
    if (BinaryPrimitives.ReadUInt32LittleEndian(first.AsSpan(18, 4)) != regionFlags)
    {
        Console.Error.WriteLine(name + " region flags packet " + regionFlags.ToString("x8", CultureInfo.InvariantCulture));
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
        unacked_bytes = (int)unackedRaw,
        unacked_kb = Hex(unackedKb),
        agent_ms_slot = Hex(agentMsSlot),
        region_flags = regionFlags.ToString("x8", CultureInfo.InvariantCulture),
        block = blockHex,
        packet = packetHex,
    });
}

var digest = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
var options = new JsonSerializerOptions { WriteIndented = true };
File.WriteAllText(args[1], JsonSerializer.Serialize(new
{
    runtime = "10.0.14",
    pin = WantPin,
    cases = document.RootElement.GetArrayLength(),
    digest,
}, options) + "\n");
File.WriteAllText(args[2], JsonSerializer.Serialize(new
{
    runtime = "10.0.14",
    pin = WantPin,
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

/// Applies each named boolean to the matching property of the pinned
/// `RegionSettings` or `EstateSettings`, snake_case to PascalCase. An absent
/// key keeps the C# fresh default, and a key with no property or a non-boolean
/// value is an error, not a silent skip.
static void ApplyBoolFlags(JsonElement element, object target)
{
    foreach (var property in element.EnumerateObject())
    {
        var name = string.Concat(property.Name
            .Split('_', StringSplitOptions.RemoveEmptyEntries)
            .Select(part => char.ToUpperInvariant(part[0]) + part[1..]));
        var flag = target.GetType().GetProperty(name, BindingFlags.Public | BindingFlags.Instance)
            ?? throw new InvalidOperationException(name + " was not found on " + target.GetType().Name);
        if (flag.PropertyType != typeof(bool))
            throw new InvalidOperationException(name + " is not a bool");
        flag.SetValue(target, property.Value.GetBoolean());
    }
}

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
