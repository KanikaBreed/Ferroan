// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using NDesk.Options;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.Framework.UserManagement;
using OpenSim.Region.CoreModules.World.Archiver;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;

if (args.Length != 4 || args[2] != "--revision")
{
    Console.Error.WriteLine("usage: LoadOarOptionsOracle <generate|verify> <fixture-dir> --revision <sha>");
    return 2;
}

string action = args[0];
string fixtureDir = args[1];
string revision = args[3];
if (action != "generate" && action != "verify")
{
    Console.Error.WriteLine("action must be generate or verify");
    return 2;
}

var enUs = CultureInfo.GetCultureInfo("en-US");
CultureInfo.CurrentCulture = enUs;
CultureInfo.CurrentUICulture = enUs;
CultureInfo.DefaultThreadCurrentCulture = enUs;
CultureInfo.DefaultThreadCurrentUICulture = enUs;

// SceneHelpers loads service plugins by a relative filename. `dotnet run`
// leaves the working directory at the repository root, so point it at the
// directory that holds those assemblies. The console then looks for
// region.oar, which must not exist, so the cases switch to an empty directory.
Directory.SetCurrentDirectory(AppContext.BaseDirectory);

var config = new IniConfigSource();
config.AddConfig("Modules");
config.Configs["Modules"].Set("UserManagementModule", "BasicUserManagementModule");

var helpers = new SceneHelpers();
var scene = helpers.SetupScene("LoadOar", UUID.Random(), 1000, 1000, config);
var archiver = new ArchiverModule();
var users = new UserManagementModule();
SceneHelpers.SetupSceneModules(scene, config, archiver, users);
scene.SetModuleInterfaces();
if (scene.UserManagementModule == null)
{
    Console.Error.WriteLine("UserManagementModule was not registered");
    return 3;
}

UUID known = new UUID("11111111-2222-3333-4444-555555555555");
UserAccountHelpers.CreateUserWithInventory(scene, "Known", "Resident", known, "pw");
users.AddUser(known, "Known", "Resident", "");

var wideConfig = new IniConfigSource();
wideConfig.AddConfig("Modules");
wideConfig.Configs["Modules"].Set("UserManagementModule", "BasicUserManagementModule");
var wide = helpers.SetupScene("LoadOarWide", UUID.Random(), 1004, 1004, 512, 512, wideConfig);
var wideArchiver = new ArchiverModule();
SceneHelpers.SetupSceneModules(wide, wideConfig, wideArchiver);

string scratch = Path.Combine(Path.GetTempPath(), "ferroan-load-oar-options");
Directory.CreateDirectory(scratch);
foreach (string leftover in Directory.GetFiles(scratch))
    File.Delete(leftover);
Directory.SetCurrentDirectory(scratch);

var cases = new (string Name, Scene Scene, string[] Args)[]
{
    C("default", scene, "load", "oar"),
    C("explicit-path", scene, "load", "oar", "maps/isle.oar"),
    C("merge-long", scene, "load", "oar", "--merge"),
    C("merge-short", scene, "load", "oar", "-m"),
    C("merge-slash", scene, "load", "oar", "/merge"),
    C("merge-disable-long", scene, "load", "oar", "--merge", "--merge-"),
    C("merge-disable-short", scene, "load", "oar", "--merge", "-m-"),
    C("merge-equals-one", scene, "load", "oar", "--merge=1"),
    C("bundle-ms", scene, "load", "oar", "-ms"),
    C("skip-assets", scene, "load", "oar", "--skip-assets"),
    C("debug-short", scene, "load", "oar", "-d"),
    C("debug-long", scene, "load", "oar", "--debug"),
    C("force-terrain", scene, "load", "oar", "--force-terrain"),
    C("forceterrain", scene, "load", "oar", "--forceterrain"),
    C("force-parcels", scene, "load", "oar", "--force-parcels"),
    C("forceparcels", scene, "load", "oar", "--forceparcels"),
    C("merge-terrain", scene, "load", "oar", "--merge-terrain"),
    C("merge-parcels", scene, "load", "oar", "--merge-parcels"),
    C("merge-replace", scene, "load", "oar", "--mergeReplaceObjects"),
    C("no-objects", scene, "load", "oar", "--no-objects"),
    C("no-default-user", scene, "load", "oar", "--no-defaultuser"),
    C("lookup-aliases", scene, "load", "oar", "--lookup-aliases"),
    C("force-and-skip", scene, "load", "oar", "--skip-assets", "--force-assets"),
    C("displacement-ok", scene, "load", "oar", "--displacement=<1.5,-2.25,3>"),
    C("displacement-bad", scene, "load", "oar", "--displacement=nope"),
    C("rotation-45", scene, "load", "oar", "--rotation=45"),
    C("rotation-360", scene, "load", "oar", "--rotation=360"),
    C("rotation-neg360", scene, "load", "oar", "--rotation=-360"),
    C("rotation-thousands", scene, "load", "oar", "--rotation=1,234"),
    C("rotation-exponent", scene, "load", "oar", "--rotation=1e2"),
    C("rotation-nan", scene, "load", "oar", "--rotation=NaN"),
    C("rotation-empty", scene, "load", "oar", "--rotation="),
    C("rotation-bad", scene, "load", "oar", "--rotation=nope"),
    C("rotation-missing", scene, "load", "oar", "--rotation"),
    C("displacement-missing", scene, "load", "oar", "--displacement"),
    C("rotation-center-ok", scene, "load", "oar", "--rotation-center=<10,20,30>"),
    C("rotation-center-bad", scene, "load", "oar", "--rotation-center=nope"),
    C("origin-bad", scene, "load", "oar", "--bounding-origin=nope"),
    C("origin-ok", scene, "load", "oar", "--bounding-origin=<1,2,3>"),
    C("size-bad", scene, "load", "oar", "--bounding-size=nope"),
    C("size-ok", scene, "load", "oar", "--bounding-size=<10,20,30>"),
    C("size-empty", scene, "load", "oar", "--bounding-size="),
    C("user-known", scene, "load", "oar", "--default-user=Known Resident"),
    C("user-case", scene, "load", "oar", "--default-user", "known resident"),
    C("user-missing", scene, "load", "oar", "--default-user=Nobody Here"),
    C("user-one-word", scene, "load", "oar", "--default-user=Onlyone"),
    C("user-empty", scene, "load", "oar", "--default-user="),
    C("unknown-is-path", scene, "load", "oar", "--unknown", "file.oar"),
    C("bundle-bad", scene, "load", "oar", "-mfile.oar"),
    C("end-options", scene, "load", "oar", "--", "--merge"),
    C("merge-case", scene, "load", "oar", "--Merge"),
    C("merge-then-disable", scene, "load", "oar", "--merge", "--merge-"),
    C("short-unknown", scene, "load", "oar", "-q"),
    C("rotation-inf", scene, "load", "oar", "--rotation=∞"),
    C("rotation-neg-inf", scene, "load", "oar", "--rotation=-∞"),
    C("user-double-space", scene, "load", "oar", "--default-user=Known  Resident"),
    C("rotation-then-bad", scene, "load", "oar", "--rotation=10", "--rotation=nope"),
    C("rotation-greedy", scene, "load", "oar", "--rotation", "--merge"),
    C("user-three-parts", scene, "load", "oar", "--default-user=Known Resident Extra"),
    C("user-spaces", scene, "load", "oar", "--default-user=   "),
    C("wide-default", wide, "load", "oar"),
    C("displacement-disable", scene, "load", "oar", "--displacement-"),
    C("size-disable", scene, "load", "oar", "--bounding-size-"),
    C("center-disable", scene, "load", "oar", "--rotation-center-"),
    C("rotation-space", scene, "load", "oar", "--rotation= 45"),
    C("path-after-flag", scene, "load", "oar", "--merge", "maps/isle.oar"),
    C("merge-and-bad-displacement", scene, "load", "oar", "--merge", "--displacement=nope"),
    C("dash-merge", scene, "load", "oar", "-merge"),
    C("dash-rotation", scene, "load", "oar", "-rotation", "30"),
    C("merge-plus", scene, "load", "oar", "--merge+", "f.oar"),
    C("displacement-plus", scene, "load", "oar", "--displacement+"),
    C("rotation-double-dash", scene, "load", "oar", "--rotation", "--", "x"),
    C("bundle-md-equals", scene, "load", "oar", "-md=x"),
    C("bundle-dm-colon", scene, "load", "oar", "-dm:x"),
    C("bundle-ms-equals", scene, "load", "oar", "-ms=x", "f.oar"),
    C("double-dash-path", scene, "load", "oar", "--", "--", "f.oar"),
};

var sb = new StringBuilder();
sb.Append("pin ").Append(revision).Append('\n');
foreach (var item in cases)
{
    var archiverModule = (ArchiverModule)item.Scene.RequestModuleInterface<IRegionArchiverModule>();
    Copy one = CopyParse(item.Scene, item.Args);
    Real two = RealParse(archiverModule, item.Args);
    if (!Agree(item.Name, one, two))
        return 1;
    WriteCase(sb, item.Name, item.Scene, item.Args, one);
}
sb.Append('\n');
string text = sb.ToString();
string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();

Directory.CreateDirectory(fixtureDir);
string casesPath = Path.Combine(fixtureDir, "cases.txt");
string digestPath = Path.Combine(fixtureDir, "digest.txt");
if (action == "generate")
{
    var utf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
    File.WriteAllText(casesPath, text, utf8);
    File.WriteAllText(digestPath, digest + "\n", utf8);
    Console.WriteLine($"load oar options: {cases.Length} cases {digest}");
    return 0;
}

string gotCases = File.ReadAllText(casesPath);
string gotDigest = File.ReadAllText(digestPath).Trim();
if (gotCases != text || gotDigest != digest)
{
    Console.Error.WriteLine("load oar options fixture mismatch");
    Console.Error.WriteLine($"digest file {gotDigest}");
    Console.Error.WriteLine($"digest run  {digest}");
    return 1;
}
Console.WriteLine($"load oar options: {cases.Length} cases {digest}");
return 0;

static (string Name, Scene Scene, string[] Args) C(string name, Scene scene, params string[] args)
{
    return (name, scene, args);
}

static bool Agree(string name, Copy copy, Real real)
{
    if (copy.Kind != real.Kind)
    {
        Console.Error.WriteLine($"{name}: copy {copy.Kind} real {real.Kind} ({real.Detail})");
        return false;
    }
    if (copy.Kind == "option" && copy.Message != real.Message)
    {
        Console.Error.WriteLine($"{name}: option message\n  copy {copy.Message}\n  real {real.Message}");
        return false;
    }
    if (copy.Kind == "ready" && !real.Loading)
    {
        Console.Error.WriteLine($"{name}: copy continued but the command did not log Loading archive");
        return false;
    }
    if (copy.Kind != "ready" && real.Loading)
    {
        Console.Error.WriteLine($"{name}: the command logged Loading archive for {copy.Kind}");
        return false;
    }
    if (!copy.Logs.SequenceEqual(real.Logs))
    {
        Console.Error.WriteLine($"{name}: log mismatch");
        foreach (string line in copy.Logs)
            Console.Error.WriteLine($"  copy {line}");
        foreach (string line in real.Logs)
            Console.Error.WriteLine($"  real {line}");
        return false;
    }
    if (copy.Kind == "ready" && copy.User != null)
    {
        string needle = "Using User " + copy.User;
        if (!real.Messages.Any(line => line.Contains(needle, StringComparison.Ordinal)))
        {
            Console.Error.WriteLine($"{name}: command log has no '{needle}'");
            foreach (string line in real.Messages)
                Console.Error.WriteLine($"  {line}");
            return false;
        }
    }
    return true;
}

static void WriteCase(StringBuilder sb, string name, Scene scene, string[] args, Copy copy)
{
    sb.Append("case ").Append(name).Append('\n');
    sb.Append("region ").Append(scene.RegionInfo.RegionSizeX).Append(' ').Append(scene.RegionInfo.RegionSizeY).Append('\n');
    foreach (string arg in args)
        sb.Append("arg ").Append(arg).Append('\n');
    sb.Append("result ").Append(copy.Kind).Append('\n');
    if (copy.Kind == "option")
    {
        sb.Append("message ").Append(copy.Message).Append('\n');
        foreach (string line in copy.Logs)
            sb.Append("log ").Append(line).Append('\n');
        sb.Append("end\n");
        return;
    }
    sb.Append("path ").Append(copy.Path).Append('\n');
    Flag(sb, "merge", copy.Merge);
    Flag(sb, "merge-replace-objects", copy.MergeReplaceObjects);
    Flag(sb, "skip-assets", copy.SkipAssets);
    Flag(sb, "force-assets", copy.ForceAssets);
    Flag(sb, "merge-terrain", copy.MergeTerrain);
    Flag(sb, "merge-parcels", copy.MergeParcels);
    Flag(sb, "no-objects", copy.NoObjects);
    Flag(sb, "no-default-user", copy.NoDefaultUser);
    Flag(sb, "lookup-aliases", copy.LookupAliases);
    Flag(sb, "debug", copy.Debug);
    sb.Append("user ").Append(copy.User ?? "-").Append('\n');
    sb.Append("displacement ").Append(Hex3(copy.Displacement)).Append('\n');
    sb.Append("rotation ").Append(Hex(copy.Rotation)).Append('\n');
    sb.Append("center ").Append(Hex3(copy.RotationCenter)).Append('\n');
    sb.Append("origin ").Append(Hex3(copy.BoundingOrigin)).Append('\n');
    sb.Append("size ").Append(Hex3(copy.BoundingSize)).Append('\n');
    foreach (string line in copy.Logs)
        sb.Append("log ").Append(line).Append('\n');
    sb.Append("end\n");
}

static void Flag(StringBuilder sb, string name, bool on)
{
    sb.Append(name).Append(' ').Append(on ? '1' : '0').Append('\n');
}

static string Hex3(Vector3 value)
{
    return Hex(value.X) + " " + Hex(value.Y) + " " + Hex(value.Z);
}

static string Hex(float value)
{
    uint bits = unchecked((uint)BitConverter.SingleToInt32Bits(value));
    return bits.ToString("x8");
}

static Copy CopyParse(Scene scene, string[] args)
{
    var copy = new Copy();
    bool merge = false;
    bool mergeReplaceObjects = false;
    bool skipAssets = false;
    bool forceAssets = false;
    bool mergeTerrain = false;
    bool mergeParcels = false;
    bool noObjects = false;
    bool noDefaultUser = false;
    bool lookupAliases = false;
    Vector3 displacement = new Vector3(0f, 0f, 0f);
    string defaultUser = "";
    float rotation = 0f;
    Vector3 rotationCenter = new Vector3(scene.RegionInfo.RegionSizeX / 2f, scene.RegionInfo.RegionSizeY / 2f, 0);
    Vector3 boundingOrigin = new Vector3(0f, 0f, Constants.MinSimulationHeight);
    Vector3 boundingSize = new Vector3(
        scene.RegionInfo.RegionSizeX,
        scene.RegionInfo.RegionSizeY,
        Constants.MaxSimulationHeight - Constants.MinSimulationHeight);
    bool debug = false;
    var logs = copy.Logs;

    var options = new OptionSet();
    options.Add("m|merge", delegate (string v) { merge = v != null; });
    options.Add("mergeReplaceObjects", delegate (string v) { mergeReplaceObjects = v != null; });
    options.Add("s|skip-assets", delegate (string v) { skipAssets = v != null; });
    options.Add("force-assets", delegate (string v) { forceAssets = v != null; });
    options.Add("merge-terrain", delegate (string v) { mergeTerrain = v != null; });
    options.Add("force-terrain", delegate (string v) { mergeTerrain = v != null; });
    options.Add("forceterrain", delegate (string v) { mergeTerrain = v != null; });
    options.Add("merge-parcels", delegate (string v) { mergeParcels = v != null; });
    options.Add("force-parcels", delegate (string v) { mergeParcels = v != null; });
    options.Add("forceparcels", delegate (string v) { mergeParcels = v != null; });
    options.Add("no-objects", delegate (string v) { noObjects = v != null; });
    options.Add("default-user=", delegate (string v) { defaultUser = v == null ? "" : v; });
    options.Add("no-defaultuser", delegate (string v) { noDefaultUser = v != null; });
    options.Add("lookup-aliases", delegate (string v) { lookupAliases = v != null; });
    options.Add("displacement=", delegate (string v)
    {
        try
        {
            displacement = v == null ? Vector3.Zero : Vector3.Parse(v);
        }
        catch
        {
            logs.Add("[ARCHIVER MODULE] failure parsing displacement");
            logs.Add("[ARCHIVER MODULE]    Must be represented as vector3: --displacement \"<128,128,0>\"");
            return;
        }
    });
    options.Add("rotation=", delegate (string v)
    {
        try
        {
            rotation = v == null ? 0f : float.Parse(v);
        }
        catch
        {
            logs.Add("[ARCHIVER MODULE] failure parsing rotation");
            logs.Add("[ARCHIVER MODULE]    Must be an angle in degrees between -360 and +360: --rotation 45");
            return;
        }
        rotation = Math.Clamp(rotation, -359f, 359f);
    });
    options.Add("rotation-center=", delegate (string v)
    {
        try
        {
            logs.Add("[ARCHIVER MODULE] Warning: --rotation-center no longer does anything and will be removed soon!");
            rotationCenter = v == null ? Vector3.Zero : Vector3.Parse(v);
        }
        catch
        {
            logs.Add("[ARCHIVER MODULE] failure parsing rotation displacement");
            logs.Add("[ARCHIVER MODULE]    Must be represented as vector3: --rotation-center \"<128,128,0>\"");
            return;
        }
    });
    options.Add("bounding-origin=", delegate (string v)
    {
        try
        {
            boundingOrigin = v == null ? Vector3.Zero : Vector3.Parse(v);
        }
        catch
        {
            logs.Add("[ARCHIVER MODULE] failure parsing bounding cube origin");
            logs.Add("[ARCHIVER MODULE]    Must be represented as vector3: --bounding-origin \"<128,128,0>\"");
            return;
        }
    });
    options.Add("bounding-size=", delegate (string v)
    {
        try
        {
            boundingSize = v == null
                ? new Vector3(scene.RegionInfo.RegionSizeX, scene.RegionInfo.RegionSizeY, float.MaxValue)
                : Vector3.Parse(v);
        }
        catch
        {
            logs.Add("[ARCHIVER MODULE] failure parsing bounding cube size");
            logs.Add("[ARCHIVER MODULE]    Must be represented as a positive vector3: --bounding-size \"<256,256,4096>\"");
            return;
        }
    });
    options.Add("d|debug", delegate (string v) { debug = v != null; });

    List<string> mainParams;
    try
    {
        mainParams = options.Parse(args);
    }
    catch (OptionException e)
    {
        copy.Kind = "option";
        copy.Message = e.Message;
        return copy;
    }

    copy.Merge = merge;
    copy.MergeReplaceObjects = mergeReplaceObjects;
    copy.SkipAssets = skipAssets;
    copy.ForceAssets = forceAssets;
    copy.MergeTerrain = mergeTerrain;
    copy.MergeParcels = mergeParcels;
    copy.NoObjects = noObjects;
    copy.NoDefaultUser = noDefaultUser;
    copy.LookupAliases = lookupAliases;
    copy.Debug = debug;
    copy.Displacement = displacement;
    copy.Rotation = rotation;
    copy.RotationCenter = rotationCenter;
    copy.BoundingOrigin = boundingOrigin;
    copy.BoundingSize = boundingSize;
    copy.Path = mainParams.Count > 2 ? mainParams[2] : "region.oar";

    if (defaultUser != "")
    {
        UUID id = UUID.Zero;
        try
        {
            id = scene.UserManagementModule.GetUserIdByName(defaultUser);
        }
        catch
        {
            logs.Add("[ARCHIVER MODULE] default user \"" + defaultUser + "\" must be in format \"First Last\"");
        }
        if (id.IsZero())
        {
            logs.Add("[ARCHIVER MODULE] cannot find specified default user " + defaultUser);
            copy.Kind = "aborted";
            return copy;
        }
        copy.User = id.ToString();
    }
    copy.Kind = "ready";
    return copy;
}

static Real RealParse(ArchiverModule archiver, string[] args)
{
    var real = new Real();
    using (var capture = new LogCapture())
    {
        try
        {
            archiver.HandleLoadOarConsoleCommand("load oar", args);
            real.Kind = "aborted";
        }
        catch (OptionException e)
        {
            real.Kind = "option";
            real.Message = e.Message;
        }
        catch (Exception e)
        {
            real.Kind = "threw";
            real.Detail = e.GetType().Name + ": " + e.Message;
        }
        real.Messages = capture.Messages.ToList();
    }
    real.Logs = real.Messages.Where(line => line.Contains("[ARCHIVER MODULE]", StringComparison.Ordinal)).ToList();
    real.Loading = real.Messages.Any(line => line.Contains("[ARCHIVER]: Loading archive", StringComparison.Ordinal));
    if (real.Kind == "threw" && real.Loading)
        real.Kind = "ready";
    else if (real.Kind == "aborted" && real.Loading)
        real.Kind = "ready";
    return real;
}

sealed class Copy
{
    public string Kind = "";
    public string Message = "";
    public string Path = "";
    public bool Merge;
    public bool MergeReplaceObjects;
    public bool SkipAssets;
    public bool ForceAssets;
    public bool MergeTerrain;
    public bool MergeParcels;
    public bool NoObjects;
    public bool NoDefaultUser;
    public bool LookupAliases;
    public bool Debug;
    public string User;
    public Vector3 Displacement;
    public float Rotation;
    public Vector3 RotationCenter;
    public Vector3 BoundingOrigin;
    public Vector3 BoundingSize;
    public List<string> Logs = new();
}

sealed class Real
{
    public string Kind = "";
    public string Message = "";
    public string Detail = "";
    public bool Loading;
    public List<string> Logs = new();
    public List<string> Messages = new();
}
