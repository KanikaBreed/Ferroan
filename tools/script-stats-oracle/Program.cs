// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Buffers.Binary;
using System.Globalization;
using System.Text;
using System.Text.Json;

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
string stats = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Framework/SimStats.cs"));
string reporter = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Region.Framework/Scenes/SimStatsReporter.cs"));
string scene = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Region.Framework/Scenes/Scene.cs"));
if (!stats.Contains("ScriptMS = 10,", StringComparison.Ordinal)
    || !stats.Contains("ActiveScripts = 15,", StringComparison.Ordinal)
    || !stats.Contains("ScriptEps = 31,", StringComparison.Ordinal)
    || !WindowHas(stats, "enum StatsIndex", 2500, "ActiveScripts = 19")
    || !WindowHas(stats, "enum StatsIndex", 2500, "ScriptEps = 28")
    || !WindowHas(stats, "enum StatsIndex", 2500, "ScriptMS = 37"))
{
    Console.Error.WriteLine("stat ids changed");
    return 1;
}
if (!reporter.Contains("scriptTimeMS   *= perframefactor;", StringComparison.Ordinal)
    || !reporter.Contains("newvalues[(int)StatsIndex.ActiveScripts] = m_activeScripts;", StringComparison.Ordinal)
    || !reporter.Contains("newvalues[(int)StatsIndex.ScriptMS] = scriptTimeMS;", StringComparison.Ordinal)
    || !reporter.Contains("newvalues[(int)StatsIndex.ScriptEps] = (float)Math.Round(m_scriptEventsPerSecond * updateTimeFactor);", StringComparison.Ordinal))
{
    Console.Error.WriteLine("reporter changed");
    return 1;
}
if (!scene.Contains("StatsReporter.addScriptEvents(1);", StringComparison.Ordinal)
    || !scene.Contains("public void AddScriptEvents(int cntr)", StringComparison.Ordinal)
    || !scene.Contains("return (ticks * 1000L) / Stopwatch.Frequency;", StringComparison.Ordinal))
{
    Console.Error.WriteLine("scene counters changed");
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

    float scriptTime = 0;
    foreach (var frame in frames.EnumerateArray())
    {
        if (!TryLong(frame, "ticks", out var ticks) || !TryLong(frame, "frequency", out var frequency) || frequency <= 0)
        {
            Console.Error.WriteLine(name + " frame");
            return 1;
        }
        long frameMs = (ticks * 1000L) / frequency;
        scriptTime += (float)frameMs;
    }
    scriptTime *= perFrame;

    float activeScripts = active;
    float scriptEps = (float)Math.Round(events * update);
    var block = new byte[24];
    WritePair(block, 0, 15, activeScripts);
    WritePair(block, 8, 31, scriptEps);
    WritePair(block, 16, 10, scriptTime);
    var blockHex = Convert.ToHexString(block).ToLowerInvariant();
    var activeHex = Hex(activeScripts);
    var msHex = Hex(scriptTime);
    var epsHex = Hex(scriptEps);
    canonical.Append(name).Append(" active=").Append(activeHex)
        .Append(" ms=").Append(msHex)
        .Append(" eps=").Append(epsHex)
        .Append(" block=").Append(blockHex)
        .Append('\n');
    literals.Add(new
    {
        name,
        active = activeHex,
        script_ms = msHex,
        script_eps = epsHex,
        block = blockHex,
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

static bool WindowHas(string text, string marker, int window, string needle)
{
    int at = text.IndexOf(marker, StringComparison.Ordinal);
    if (at < 0)
        return false;
    int end = Math.Min(text.Length, at + window);
    return text.Substring(at, end - at).Contains(needle, StringComparison.Ordinal);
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
