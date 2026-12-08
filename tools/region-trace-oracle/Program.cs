// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Captures the fresh region-start execution trace from the pinned scheduler.
//
// The scenarios run through the pin's own test harness (Tests/InWorldz.Phlox.Tests
// SchedulerHarness: a real PhloxEngine on a test scene, DoWork pumped by hand),
// started the way the region starts them: an inventory item, then
// SceneObjectPartInventory.CreateScriptInstance(item, 0, false, engine, 0) —
// the region start's own call, with StateSource.RegionStart and no PostOnRez.
// What the harness observes — the event order, the item's lifetime after the
// start, the parcel-paused outcome — is written to <output-directory>/trace.txt
// with its digest, for the Rust comparison tests in
// crates/ferroan-scripting/tests/region_trace.rs to read.
//
// The harness is the pin's (MPL-2.0, Legion Builds); it is referenced, not
// copied. This tool is new Ferroan code. Run it with FERROAN_REF pointing at
// the clean pin clone, as cargo xtask does for the other pin-building oracles.
//
// usage: RegionTraceOracle <output-directory>

using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.World.Land;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;
using InWorldz.Phlox.Tests;

string wantPin = ReferencePins.Revision("OpenSim-Tranquillity");

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}
CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
if (args.Length != 1)
{
    Console.Error.WriteLine("usage: RegionTraceOracle <output-directory>");
    return 1;
}

// The checkout the trace must come from: the pin, clean.
string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}
string checkout = Path.Combine(root, "OpenSim-Tranquillity");
if (Git(checkout, "rev-parse", "HEAD") != wantPin)
{
    Console.Error.WriteLine("Tranquillity pin mismatch");
    return 1;
}
if (Git(checkout, "status", "--porcelain").Length != 0)
{
    Console.Error.WriteLine("Tranquillity checkout is dirty");
    return 1;
}

// The scenario sources. One line each: the fixture records them verbatim and
// the Rust comparison tests compile exactly these bytes.
const string BothSource = "default { state_entry() { llSay(0, \"entered\"); } changed(integer change) { llSay(1, (string)change); } touch_start(integer num) { llSay(0, \"touched\"); } }";
const string StateChangeSource = "default { state_entry() { llSay(0, \"first\"); state second; } changed(integer change) { llSay(1, (string)change); } } state second { state_entry() { llSay(0, \"second-entry\"); } }";
const string EntrySource = "default { state_entry() { llSay(0, \"entered\"); } }";
const string PausedSource = "default { state_entry() { llSay(0, \"entered\"); } changed(integer change) { llSay(1, (string)change); } }";
const string SleepSource = "default { state_entry() { llSay(0, \"a\"); llSleep(0.05); llSay(0, \"b\"); } }";
const string ChangedSleepSource = "default { state_entry() { llSay(0, \"entry\"); } changed(integer change) { llSay(0, \"a\"); llSleep(0.05); llSay(0, \"b\"); } }";
const string LongSource = "default { state_entry() { integer i; integer n; for (i = 0; i < 200000; i++) { n += i; } llSay(0, \"done\"); } changed(integer change) { llSay(1, (string)change); } }";

var trace = new StringBuilder();
trace.Append("# Region-start execution trace, captured from the pinned scheduler.\n");
trace.Append("# Generator: tools/region-trace-oracle. The start is the region start's own call, SceneObjectPartInventory.CreateScriptInstance(item, 0, false, engine, 0).\n");
trace.Append("# The harness is the pin's Tests/InWorldz.Phlox.Tests SchedulerHarness: a real PhloxEngine on a test scene, DoWork pumped by hand. It is referenced, not copied.\n");
trace.Append("pin ").Append(wantPin).Append('\n');

// ── fresh-both: state_entry then changed, the instance held, a later touch reaches it ──
{
    using var h = new SchedulerHarness();
    var item = StartRegion(h, h.Prim, BothSource, running: true);
    if (!h.PumpUntil(() => h.SaidOn.Count >= 2, Wait()))
    {
        Console.Error.WriteLine("fresh-both did not say both events: " + h.Diagnose(item));
        return 2;
    }
    h.PumpExeFor(Settle());
    var said = h.SaidOn.ToArray();
    string lifetime = Lifetime(h, item);
    // The lifetime readout: a later event reaches the held instance.
    h.ClearSaid(item);
    h.PostTouch(item);
    bool touched = h.PumpUntil(() => h.SaidOn.Any(m => m.Message == "touched"), Wait());
    trace.Append("scenario fresh-both\n");
    trace.Append("source ").Append(BothSource).Append('\n');
    foreach (var (channel, message) in said)
    {
        trace.Append("said ").Append(channel).Append(':').Append(message).Append('\n');
    }
    trace.Append("lifetime ").Append(lifetime).Append('\n');
    trace.Append("touch-reaches-instance ").Append(touched ? "yes" : "no").Append('\n');
}

// ── state-change: the new state's entry runs and the posted changed is dropped ──
{
    using var h = new SchedulerHarness();
    var item = StartRegion(h, h.Prim, StateChangeSource, running: true);
    if (!h.PumpUntil(() => h.SaidOn.Any(m => m.Message == "second-entry"), Wait()))
    {
        Console.Error.WriteLine("state-change did not run the new state: " + h.Diagnose(item));
        return 2;
    }
    // A window that proves the posted changed never ran.
    h.PumpExeFor(Settle());
    bool changedDropped = !h.SaidOn.Any(m => m.Message == "1024");
    var said = h.SaidOn.ToArray();
    trace.Append("scenario state-change\n");
    trace.Append("source ").Append(StateChangeSource).Append('\n');
    foreach (var (channel, message) in said)
    {
        trace.Append("said ").Append(channel).Append(':').Append(message).Append('\n');
    }
    trace.Append("changed-dropped ").Append(changedDropped ? "yes" : "no").Append('\n');
}

// ── stopped: the item loads and is held fresh; no state_entry runs ──
{
    using var h = new SchedulerHarness();
    var item = StartRegion(h, h.Prim, EntrySource, running: false);
    // Wait for the load to finish: the loader holds the compiled script.
    // The running flag is checked after the load (the scheduler holds the
    // item fresh in m_HeldFresh), so the wait cannot be for the item's
    // absence — it is for the compile, then for the scheduler's handoff.
    if (!h.PumpUntil(() => h.Diagnose(item).Contains("loadedScripts=1"), Wait()))
    {
        Console.Error.WriteLine("stopped load never completed: " + h.Diagnose(item));
        return 2;
    }
    // The handoff runs on the loader's DoWork; pump it, then a fixed window
    // that proves nothing was said.
    h.Pump(8);
    h.PumpExeFor(Settle());
    bool saidNothing = h.SaidOn.Count == 0;
    trace.Append("scenario stopped\n");
    trace.Append("source ").Append(EntrySource).Append('\n');
    if (!saidNothing)
    {
        trace.Append("said");
        foreach (var (channel, message) in h.SaidOn)
        {
            trace.Append(' ').Append(channel).Append(':').Append(message);
        }
        trace.Append('\n');
    }
    else
    {
        trace.Append("said\n");
    }
    trace.Append("lifetime ").Append(Lifetime(h, item)).Append('\n');
}

// ── parcel-paused: the script on the disallowed parcel is paused, never stopped ──
{
    using var h = new SchedulerHarness(cfg => cfg.Configs["Startup"].Set("serverside_object_permissions", "true"));
    var land = new LandManagementModule();
    SceneHelpers.SetupSceneModules(h.Scene, h.Config, land, new DefaultPermissionsModule());
    var parcelOwner = new UUID("00000000-0000-0000-0000-430000000001");
    var resident = new UUID("00000000-0000-0000-0000-430000000002");
    int half = (int)Constants.RegionSize / 2;
    var west = new LandObject(parcelOwner, false, h.Scene);
    west.LandData.Name = "west";
    west.SetLandBitmap(west.GetSquareLandBitmap(0, 0, half, (int)Constants.RegionSize));
    var westParcel = land.AddLandObject(west);
    westParcel.LandData.Flags &= ~(uint)(ParcelFlags.AllowOtherScripts | ParcelFlags.AllowGroupScripts);
    var sog = SceneHelpers.CreateSceneObject(1, resident, "paused-", 0x4310);
    sog.Name = "paused";
    sog.RootPart.Name = "paused";
    sog.AbsolutePosition = new Vector3(64, 64, 25);
    h.Scene.AddNewSceneObject(sog, false);
    var item = StartRegion(h, sog.RootPart, PausedSource, running: true);
    if (!h.PumpUntil(() => h.StatusOf(item).Contains("LocalDisable=Parcel"), Wait()))
    {
        Console.Error.WriteLine("parcel-paused never paused: " + h.Diagnose(item) + " / " + h.StatusOf(item));
        return 2;
    }
    // A window that proves nothing was said.
    h.PumpExeFor(Settle());
    bool saidNothing = h.SaidOn.Count == 0;
    string status = h.StatusOf(item);
    trace.Append("scenario parcel-paused\n");
    trace.Append("source ").Append(PausedSource).Append('\n');
    trace.Append("paused yes\n");
    trace.Append("local-disable ").Append(Token(status, "LocalDisable=")).Append('\n');
    if (saidNothing)
    {
        trace.Append("said\n");
    }
    else
    {
        trace.Append("said");
        foreach (var (channel, message) in h.SaidOn)
        {
            trace.Append(' ').Append(channel).Append(':').Append(message);
        }
        trace.Append('\n');
    }
    trace.Append("queued-events ").Append(Token(status, "queued=")).Append('\n');
    trace.Append("lifetime ").Append(Lifetime(h, item)).Append('\n');
}

// ── sleep-park: the sleep parks the script and the scheduler resumes it ──
{
    using var h = new SchedulerHarness();
    var item = StartRegion(h, h.Prim, SleepSource, running: true);
    if (!h.PumpUntil(() => h.SaidOn.Any(m => m.Message == "b"), Wait()))
    {
        Console.Error.WriteLine("sleep-park never resumed: " + h.Diagnose(item));
        return 2;
    }
    var said = h.SaidOn.ToArray();
    trace.Append("scenario sleep-park\n");
    trace.Append("source ").Append(SleepSource).Append('\n');
    foreach (var (channel, message) in said)
    {
        trace.Append("said ").Append(channel).Append(':').Append(message).Append('\n');
    }
    trace.Append("resumed yes\n");
}

// ── changed-sleep: a changed handler that sleeps runs once, resumed by the scheduler ──
{
    using var h = new SchedulerHarness();
    var item = StartRegion(h, h.Prim, ChangedSleepSource, running: true);
    if (!h.PumpUntil(() => h.SaidOn.Any(m => m.Message == "b"), Wait()))
    {
        Console.Error.WriteLine("changed-sleep never resumed: " + h.Diagnose(item));
        return 2;
    }
    // A window past the sleep that proves the posted changed is not run again.
    h.PumpExeFor(Settle());
    var said = h.SaidOn.ToArray();
    int runs = said.Count(m => m.Message == "a");
    trace.Append("scenario changed-sleep\n");
    trace.Append("source ").Append(ChangedSleepSource).Append('\n');
    foreach (var (channel, message) in said)
    {
        trace.Append("said ").Append(channel).Append(':').Append(message).Append('\n');
    }
    trace.Append("changed-runs ").Append(runs).Append('\n');
}

// ── long-start: a start that needs many timeslices finishes, driven by the scheduler alone ──
{
    using var h = new SchedulerHarness();
    var item = StartRegion(h, h.Prim, LongSource, running: true);
    if (!h.PumpUntil(() => h.SaidOn.Count >= 2, Wait()))
    {
        Console.Error.WriteLine("long-start never finished: " + h.Diagnose(item));
        return 2;
    }
    h.PumpExeFor(Settle());
    var said = h.SaidOn.ToArray();
    trace.Append("scenario long-start\n");
    trace.Append("source ").Append(LongSource).Append('\n');
    foreach (var (channel, message) in said)
    {
        trace.Append("said ").Append(channel).Append(':').Append(message).Append('\n');
    }
    trace.Append("finished yes\n");
}

string body = trace.ToString();
string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(body))).ToLowerInvariant();
Directory.CreateDirectory(args[0]);
File.WriteAllText(Path.Combine(args[0], "trace.txt"), body);
File.WriteAllText(Path.Combine(args[0], "trace.sha256"), digest + "\n");
Console.WriteLine("scenarios 7 " + digest);
return 0;

/// <summary>Adds the item to the part and starts it the way the region does:
/// CreateScriptInstance with StateSource.RegionStart and no PostOnRez.</summary>
static UUID StartRegion(SchedulerHarness h, SceneObjectPart part, string source, bool running)
{
    var item = TaskInventoryHelpers.AddScript(h.Scene.AssetService, part, UUID.Random(), UUID.Random(), "script", source);
    item.ScriptRunning = running;
    bool started = part.Inventory.CreateScriptInstance(item, 0, false, h.Engine.Name, 0);
    if (!started)
    {
        throw new InvalidOperationException("CreateScriptInstance refused the item");
    }
    return item.ItemID;
}

/// <summary>The item's lifetime after its start, as the harness reads it:
/// whether the scheduler holds an interpreter, and the item's enable flags
/// and run state.</summary>
static string Lifetime(SchedulerHarness h, UUID item)
{
    string diag = h.Diagnose(item);
    string status = h.StatusOf(item);
    return "interpreter=" + Token(diag, "interpreter=")
        + " all-scripts=" + Token(diag, "allScripts=")
        + " general-enable=" + Token(status, "GeneralEnable=")
        + " run-state=" + Token(status, "RunState=");
}

/// <summary>The whitespace-delimited token after <paramref name="prefix"/>.</summary>
static string Token(string text, string prefix)
{
    int at = text.IndexOf(prefix, StringComparison.Ordinal);
    if (at < 0)
    {
        return "?";
    }
    string rest = text[(at + prefix.Length)..];
    int end = rest.IndexOf(' ');
    return end < 0 ? rest : rest[..end];
}

/// <summary>The ceiling for a wait that is for something to happen.</summary>
static TimeSpan Wait() => TimeSpan.FromSeconds(60);

/// <summary>The fixed window that proves something did NOT happen.</summary>
static TimeSpan Settle() => TimeSpan.FromMilliseconds(200);

static string Git(string dir, params string[] args)
{
    var info = new ProcessStartInfo("git", string.Join(' ', args))
    {
        WorkingDirectory = dir,
        RedirectStandardOutput = true,
        RedirectStandardError = true,
        UseShellExecute = false,
    };
    using var process = Process.Start(info);
    if (process == null)
    {
        return "";
    }
    string output = process.StandardOutput.ReadToEnd();
    process.WaitForExit();
    return process.ExitCode == 0 ? output.Trim() : "";
}