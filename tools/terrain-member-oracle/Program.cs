// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Security.Cryptography;
using System.Text;
using OpenSim.Region.CoreModules.World.Terrain.FileLoaders;
using OpenSim.Region.CoreModules.World.Terrain;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;
using OpenMetaverse;

const string Pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";
const int Bytes = 75_759_615;

if (args.Length != 4 || (args[0] != "generate" && args[0] != "verify") || args[2] != "--revision")
{
    Console.Error.WriteLine("usage: TerrainMemberOracle generate|verify <directory> --revision <sha>");
    return 2;
}

string action = args[0];
string directory = Path.GetFullPath(args[1]);
string revision = args[3];
if (revision != Pin)
{
    Console.Error.WriteLine($"revision {revision} is not {Pin}");
    return 2;
}

var buffer = new byte[Bytes];
var raw = new RAW32();
int edge;
using (var input = new MemoryStream(buffer, writable: false))
{
    var channel = raw.LoadStream(input);
    edge = channel.Width;
    if (channel.Height != edge)
    {
        Console.Error.WriteLine($"LoadStream edge {edge} by {channel.Height}");
        return 1;
    }
}

string cases = $"pin {revision}\nbytes {Bytes}\nedge {edge}\n";
// SceneHelpers loads simulator service assemblies relative to the working directory.
Directory.SetCurrentDirectory(AppContext.BaseDirectory);
var helpers = new SceneHelpers();
Scene west = helpers.SetupScene("west", UUID.Random(), 1000, 1000);
Scene east = helpers.SetupScene("east", UUID.Random(), 1001, 1000);
SceneHelpers.SetupSceneModules(west, new TerrainModule());
SceneHelpers.SetupSceneModules(east, new TerrainModule());
foreach (var (scene, height) in new[] { (west, 1f), (east, 2f), (west, 3f) })
{
    using var stream = new MemoryStream();
    using (var writer = new BinaryWriter(stream, Encoding.UTF8, leaveOpen: true))
        for (int i = 0; i < 256 * 256; i++)
            writer.Write(height);
    stream.Position = 0;
    scene.RequestModuleInterface<ITerrainModule>().LoadFromStream("terrain.r32", stream);
    var info = scene.RegionInfo;
    var row = scene.SimulationDataService.LoadBakedTerrain(info.RegionID,
        (int)info.RegionSizeX, (int)info.RegionSizeY, (int)info.RegionSizeZ);
    cases += FormattableString.Invariant($"baked {info.RegionName} {row[0, 0]}\n");
}
byte[] encoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(cases);
string digest = Convert.ToHexString(SHA256.HashData(encoded)).ToLowerInvariant();
Directory.CreateDirectory(directory);
string casesPath = Path.Combine(directory, "cases.txt");
string digestPath = Path.Combine(directory, "digest.txt");

if (action == "verify")
{
    if (!File.Exists(casesPath) || !File.Exists(digestPath))
    {
        Console.Error.WriteLine("terrain member fixture is missing");
        return 1;
    }
    byte[] stored = File.ReadAllBytes(casesPath);
    string storedDigest = File.ReadAllText(digestPath).Trim();
    if (!stored.AsSpan().SequenceEqual(encoded) || storedDigest != digest)
    {
        Console.Error.WriteLine($"terrain member fixture differs: edge {edge} {digest}");
        return 1;
    }
}
else
{
    File.WriteAllBytes(casesPath, encoded);
    File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
}

Console.WriteLine($"terrain member: edge {edge} {digest}");
return 0;
