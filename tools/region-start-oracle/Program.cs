// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;

string WantPin = ReferencePins.Revision("OpenSim-Tranquillity");
string WantMeta = ReferencePins.Revision("libopenmetaverse");

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}
CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
if (args.Length != 1)
{
    Console.Error.WriteLine("usage: RegionStartOracle <output-directory>");
    return 1;
}

string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}
string checkout = Path.Combine(root, "OpenSim-Tranquillity");
string metaverse = Path.Combine(root, "libopenmetaverse");
if (Git(checkout, "rev-parse", "HEAD") != WantPin)
{
    Console.Error.WriteLine("Tranquillity pin mismatch");
    return 1;
}
if (Git(metaverse, "rev-parse", "HEAD") != WantMeta)
{
    Console.Error.WriteLine("libopenmetaverse pin mismatch");
    return 1;
}
if (Git(checkout, "status", "--porcelain").Length != 0)
{
    Console.Error.WriteLine("Tranquillity checkout is dirty");
    return 1;
}

string sceneInventory = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs"));
string partInventory = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs"));
string instance = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Region.ScriptEngine.Shared/Interfaces/IScriptInstance.cs"));
string taskItem = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Framework/TaskInventoryItem.cs"));
string scheduler = File.ReadAllText(Path.Combine(checkout, "Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs"));
string engine = File.ReadAllText(Path.Combine(checkout, "Source/Phlox.ScriptEngine/PhloxEngine.cs"));
string enums = File.ReadAllText(Path.Combine(metaverse, "OpenMetaverse.Types/Enums.cs"));

// The region start call: postOnRez false, stateSource 0.
string regionStartCall = "sog.CreateScriptInstances(0, false, DefaultScriptEngine, 0);";
if (!sceneInventory.Contains(regionStartCall, StringComparison.Ordinal))
{
    Console.Error.WriteLine("missing " + regionStartCall);
    return 1;
}
// StateSource.RegionStart is the 0 the region start passes.
if (!instance.Contains("RegionStart = 0,", StringComparison.Ordinal))
{
    Console.Error.WriteLine("missing StateSource.RegionStart = 0");
    return 1;
}
// Script items are the LSL inventory type, and that type is 10.
if (!partInventory.Contains("if (item.InvType == (int)InventoryType.LSL)", StringComparison.Ordinal))
{
    Console.Error.WriteLine("missing the LSL item selection");
    return 1;
}
string lslType = "LSL = 10,";
if (!enums.Contains(lslType, StringComparison.Ordinal))
{
    Console.Error.WriteLine("missing " + lslType);
    return 1;
}
// The Running flag is the item's own bool, and a loaded item starts with it on.
if (!taskItem.Contains("public bool ScriptRunning { get; set; }", StringComparison.Ordinal)
    || !taskItem.Contains("ScriptRunning = true;", StringComparison.Ordinal))
{
    Console.Error.WriteLine("missing the ScriptRunning default");
    return 1;
}

// The fresh start: the Running gate holds a stopped item, and a running item
// gets the state_entry post.
string runningGate = "if (invItem != null && !invItem.ScriptRunning)";
string held = "lock (m_AllScriptsLock) m_HeldFresh.Add(req.ItemID);";
string stateEntryPost = "EventType = SupportedEventList.Events.STATE_ENTRY,";
if (!WindowHas(scheduler, "var invItem = req.Prim.Inventory?.GetInventoryItem(req.ItemID);", 1400,
        new[] { runningGate, held, stateEntryPost }))
{
    Console.Error.WriteLine("the fresh start order changed");
    return 1;
}

// on_rez is posted only when the request asks for it; the region start does not.
string rezGate = "if (req.PostOnRez)";
string rezEvent = "EventType = SupportedEventList.Events.ON_REZ,";
if (!WindowHas(scheduler, rezGate, 400, new[] { rezEvent }))
{
    Console.Error.WriteLine("the on_rez gate changed");
    return 1;
}

// The arrival changed is posted only when the state has changed().
string changedGate = "(int)SupportedEventList.Events.CHANGED) != null";
string arrivalCall = "int arrivalChange = ArrivalChange(req);";
if (!WindowHas(scheduler, arrivalCall, 700, new[] { changedGate }))
{
    Console.Error.WriteLine("the changed gate changed");
    return 1;
}

// ArrivalChange returns CHANGED_REGION_START for a region start, and that bit is 0x400.
string arrivalConst = "const int CHANGED_REGION = 0x100, CHANGED_TELEPORT = 0x200, CHANGED_REGION_START = 0x400;";
string regionStartCase = "case StateSource.RegionStart:";
string regionStartReturn = "return CHANGED_REGION_START;";
if (!scheduler.Contains(arrivalConst, StringComparison.Ordinal)
    || !WindowHas(scheduler, regionStartCase, 120, new[] { regionStartReturn }))
{
    Console.Error.WriteLine("ArrivalChange changed");
    return 1;
}
int startBit = Hex(scheduler, "CHANGED_REGION_START = 0x");

// Every start is checked against the parcel after the run-queue add, and a
// refused script is paused, never refused.
string parcelCall = "EvaluateParcelRule(req.ItemID);";
string parcelRule = "private void EvaluateParcelRule(UUID itemId)";
string mayRun = "bool allowed = m_Engine.ScriptMayRunHere(part, itemId, out bool onlyByControls);";
string pauseDoc = "Pause, never stop or reset";
if (!scheduler.Contains(parcelRule, StringComparison.Ordinal)
    || !scheduler.Contains(mayRun, StringComparison.Ordinal)
    || !scheduler.Contains(pauseDoc, StringComparison.Ordinal)
    || !engine.Contains("internal bool ScriptMayRunHere(SceneObjectPart part, UUID itemId, out bool onlyByControls)", StringComparison.Ordinal))
{
    Console.Error.WriteLine("the parcel rule changed");
    return 1;
}
if (!WindowHas(scheduler, "// Only add to run queue if fresh", 500, new[] { "AddToRunQueue(interp);", parcelCall }))
{
    Console.Error.WriteLine("the start checks the parcel after the run-queue add");
    return 1;
}

Directory.CreateDirectory(args[0]);
var text = new StringBuilder();
text.Append("pin ").Append(WantPin).Append('\n');
text.Append("lsl-item-type 10\n");
text.Append("region-start ").Append(regionStartCall).Append('\n');
text.Append("state-source RegionStart = 0\n");
text.Append("running-flag TaskInventoryItem.ScriptRunning default true, never stored\n");
text.Append("events state_entry changed\n");
text.Append("on-rez posted only if req.PostOnRez\n");
text.Append("changed-posted only when the state has changed()\n");
text.Append("arrival-change CHANGED_REGION_START = ").Append(startBit).Append('\n');
text.Append("parcel EvaluateParcelRule after AddToRunQueue\n");
text.Append("parcel-pause PauseForParcel: Pause, never stop or reset\n");
string[] required =
{
    regionStartCall,
    "RegionStart = 0,",
    "if (item.InvType == (int)InventoryType.LSL)",
    lslType,
    "ScriptRunning = true;",
    runningGate,
    held,
    rezGate,
    changedGate,
    arrivalConst,
    regionStartCase,
    regionStartReturn,
    parcelCall,
    mayRun,
    pauseDoc,
};
foreach (string needle in required)
{
    text.Append("rule ").Append(needle).Append('\n');
}
string body = text.ToString();
string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(body))).ToLowerInvariant();
File.WriteAllText(Path.Combine(args[0], "start.txt"), body);
File.WriteAllText(Path.Combine(args[0], "start.sha256"), digest + "\n");
Console.WriteLine("lsl 10 start-bit " + startBit + " " + digest);
return 0;

static bool WindowHas(string text, string marker, int length, string[] needles)
{
    int at = text.IndexOf(marker, StringComparison.Ordinal);
    if (at < 0)
    {
        return false;
    }
    string window = text.Substring(at, Math.Min(text.Length - at, length));
    foreach (string needle in needles)
    {
        if (!window.Contains(needle, StringComparison.Ordinal))
        {
            return false;
        }
    }
    return true;
}

static int Hex(string text, string needle)
{
    int at = text.IndexOf(needle, StringComparison.Ordinal);
    if (at < 0)
    {
        throw new InvalidOperationException(needle);
    }
    int start = at + needle.Length;
    int end = start;
    while (end < text.Length && Uri.IsHexDigit(text[end]))
    {
        end++;
    }
    return int.Parse(text.Substring(start, end - start), NumberStyles.HexNumber, CultureInfo.InvariantCulture);
}

static string Git(string checkout, params string[] gitArgs)
{
    var start = new ProcessStartInfo("git")
    {
        WorkingDirectory = checkout,
        RedirectStandardOutput = true,
        RedirectStandardError = true,
        UseShellExecute = false,
    };
    start.ArgumentList.Add("-C");
    start.ArgumentList.Add(checkout);
    foreach (string arg in gitArgs)
    {
        start.ArgumentList.Add(arg);
    }
    using Process process = Process.Start(start);
    string output = process.StandardOutput.ReadToEnd().Trim();
    process.WaitForExit();
    if (process.ExitCode != 0)
    {
        Console.Error.WriteLine(process.StandardError.ReadToEnd());
        Environment.Exit(1);
    }
    return output;
}