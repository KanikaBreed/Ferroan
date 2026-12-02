// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Buffers.Binary;
using System.IO.Compression;
using System.Text;
using Nini.Config;
using System.Threading;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.World.Archiver;
using OpenSim.Region.CoreModules.World.Terrain;
using OpenSim.Region.CoreModules.World.Terrain.FileLoaders;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;

if (args.Length != 1)
{
    Console.Error.WriteLine("usage: Raw32Oracle <output-directory>");
    return 2;
}

string outDir = args[0];
Directory.CreateDirectory(outDir);

byte[] member = BuildMember();
byte[] maskMember = BuildMember();
Write(maskMember, 10 * 256 + 10, -65535f);
byte[] wide = BuildWide();
byte[] trimIn = BuildTrim();
byte[] sectionIn = BuildSection();
byte[] tinyIn = new byte[4 * 4 * 4];
byte[] taintIn = new byte[4 * 4 * 4];
Write(taintIn, 0, 1f);
byte[] wordIn = new byte[17 * 16 * 4];
Write(wordIn, 16, 1f);
byte[] shortIn = new byte[100];
File.WriteAllBytes(Path.Combine(outDir, "member.r32"), member);
File.WriteAllBytes(Path.Combine(outDir, "mask-member.r32"), maskMember);
File.WriteAllBytes(Path.Combine(outDir, "wide.r32"), wide);
File.WriteAllBytes(Path.Combine(outDir, "trim-in.r32"), trimIn);
File.WriteAllBytes(Path.Combine(outDir, "section-in.r32"), sectionIn);
File.WriteAllBytes(Path.Combine(outDir, "tiny-in.r32"), tinyIn);
File.WriteAllBytes(Path.Combine(outDir, "taint-in.r32"), taintIn);
File.WriteAllBytes(Path.Combine(outDir, "word-in.r32"), wordIn);
File.WriteAllBytes(Path.Combine(outDir, "short.r32"), shortIn);

string oarPath = Path.Combine(outDir, "region.oar");
WriteOar(oarPath, "terrains/Raw32.r32", member);
string widePath = Path.Combine(outDir, "wide.oar");
WriteOar(widePath, "terrains/Raw32.r32", wide);
string maskPath = Path.Combine(outDir, "mask.oar");
WriteOar(maskPath, "terrains/Raw32.r32", maskMember);
string f32Path = Path.Combine(outDir, "f32.oar");
WriteOar(f32Path, "terrains/Raw32.f32", member);

var helpers = new SceneHelpers();
var scene = helpers.SetupScene("Raw32", UUID.Random(), 1000, 1000);
SceneHelpers.SetupSceneModules(scene, new TerrainModule(), new ArchiverModule());

var archiver = (ArchiverModule)scene.RequestModuleInterface<IRegionArchiverModule>();
var terrain = (TerrainModule)scene.RequestModuleInterface<ITerrainModule>();
byte[] initial = Save(terrain, "initial.r32");
File.WriteAllBytes(Path.Combine(outDir, "initial.r32"), initial);
if (initial.Length != 256 * 256 * 4)
{
    Console.WriteLine($"initial save is {initial.Length} bytes");
    return 6;
}

byte[] loaded = LoadOptions(archiver, terrain, scene, initial, oarPath);
File.WriteAllBytes(Path.Combine(outDir, "loaded.r32"), loaded);
int cell3 = BitConverter.SingleToInt32Bits(scene.Heightmap[3, 0]);
Console.WriteLine($"loaded {loaded.Length} cell7={(double)scene.Heightmap[7, 0]} cell3=0x{cell3:X8}");

byte[] displacement = LoadOptions(archiver, terrain, scene, initial, oarPath, "--displacement=<8.9,-1.2,1.5>");
File.WriteAllBytes(Path.Combine(outDir, "displacement.r32"), displacement);
byte[] rotation90 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--rotation=90");
File.WriteAllBytes(Path.Combine(outDir, "rotation90.r32"), rotation90);
byte[] rotation45 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--rotation=45");
File.WriteAllBytes(Path.Combine(outDir, "rotation45.r32"), rotation45);
byte[] rotation270 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--rotation=270");
File.WriteAllBytes(Path.Combine(outDir, "rotation270.r32"), rotation270);
byte[] rotationNeg90 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--rotation=-90");
File.WriteAllBytes(Path.Combine(outDir, "rotation-neg90.r32"), rotationNeg90);
byte[] bounding = LoadOptions(archiver, terrain, scene, initial, widePath, "--bounding-origin=<256,0,-100>");
File.WriteAllBytes(Path.Combine(outDir, "bounding.r32"), bounding);
byte[] mask = LoadOptions(archiver, terrain, scene, initial, maskPath);
File.WriteAllBytes(Path.Combine(outDir, "mask.r32"), mask);
byte[] f32Loaded = LoadOptions(archiver, terrain, scene, initial, f32Path);
File.WriteAllBytes(Path.Combine(outDir, "f32.r32"), f32Loaded);
byte[] clip = LoadOptions(archiver, terrain, scene, initial, oarPath, "--bounding-size=<0,512,0>");
File.WriteAllBytes(Path.Combine(outDir, "clip.r32"), clip);
byte[] rotation180 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--rotation=180");
File.WriteAllBytes(Path.Combine(outDir, "rotation180.r32"), rotation180);
byte[] rotation45Disp = LoadOptions(archiver, terrain, scene, initial, oarPath, "--rotation=45", "--displacement=<3.5,-7.25,2.5>");
File.WriteAllBytes(Path.Combine(outDir, "rotation45-displacement.r32"), rotation45Disp);
byte[] maskZ = LoadOptions(archiver, terrain, scene, initial, maskPath, "--displacement=<0,0,2.5>");
File.WriteAllBytes(Path.Combine(outDir, "mask-z.r32"), maskZ);
byte[] fractional = LoadOptions(archiver, terrain, scene, initial, oarPath, "--bounding-origin=<-20.5,30.7,0>", "--bounding-size=<100.6,50.2,0>");
File.WriteAllBytes(Path.Combine(outDir, "fractional.r32"), fractional);
byte[] rotationNeg45 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--rotation=-45");
File.WriteAllBytes(Path.Combine(outDir, "rotation-neg45.r32"), rotationNeg45);
byte[] displacementNegX = LoadOptions(archiver, terrain, scene, initial, oarPath, "--displacement=<-3.5,0,0>");
File.WriteAllBytes(Path.Combine(outDir, "displacement-negx.r32"), displacementNegX);
byte[] displacement3e9 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--displacement=<3e9,0,0>");
File.WriteAllBytes(Path.Combine(outDir, "displacement-3e9.r32"), displacement3e9);
byte[] origin3e9 = LoadOptions(archiver, terrain, scene, initial, oarPath, "--bounding-origin=<3e9,0,0>");
File.WriteAllBytes(Path.Combine(outDir, "origin-3e9.r32"), origin3e9);
byte[] combination = LoadOptions(archiver, terrain, scene, initial, widePath, "--rotation=30", "--displacement=<4.5,-1.25,0.5>", "--bounding-origin=<100,100,0>");
File.WriteAllBytes(Path.Combine(outDir, "combination.r32"), combination);

// Tile (1000, 1000) is the 256 m scene above. A second region on that tile overlaps it.
var wideScene = helpers.SetupScene("Raw32Wide", UUID.Random(), 1002, 1002, 512, 512, new IniConfigSource());
SceneHelpers.SetupSceneModules(wideScene, new TerrainModule(), new ArchiverModule());
var wideArchiver = (ArchiverModule)wideScene.RequestModuleInterface<IRegionArchiverModule>();
var wideTerrain = (TerrainModule)wideScene.RequestModuleInterface<ITerrainModule>();
byte[] initial512 = Save(wideTerrain, "initial-512.r32");
File.WriteAllBytes(Path.Combine(outDir, "initial-512.r32"), initial512);
byte[] varregion = LoadOptions(wideArchiver, wideTerrain, wideScene, initial512, oarPath);
File.WriteAllBytes(Path.Combine(outDir, "varregion.r32"), varregion);
Console.WriteLine($"options displacement={displacement.Length} rotation90={rotation90.Length} rotation45={rotation45.Length} bounding={bounding.Length} mask={mask.Length} f32={f32Loaded.Length} clip={clip.Length} wide={initial512.Length}");

var raw = new RAW32();
byte[] streamed;
using (var input = new MemoryStream(member, writable: false))
{
    var channel = raw.LoadStream(input);
    streamed = SaveChannel(raw, channel);
}
File.WriteAllBytes(Path.Combine(outDir, "stream.r32"), streamed);

byte[] trimmed;
using (var input = new MemoryStream(trimIn, writable: false))
{
    var channel = raw.LoadStream(input);
    trimmed = SaveChannel(raw, channel);
}
File.WriteAllBytes(Path.Combine(outDir, "trim-out.r32"), trimmed);
Console.WriteLine($"trim {channelWidth(trimmed)} bytes {trimmed.Length}");

string sectionPath = Path.Combine(outDir, "section-in.r32");
var section = raw.LoadFile(sectionPath, 1, 1, 2, 99, 16, 16);
byte[] sectionOut = SaveChannel(raw, section);
File.WriteAllBytes(Path.Combine(outDir, "section-out.r32"), sectionOut);
Console.WriteLine($"section {sectionOut.Length} cell0=0x{BitConverter.SingleToInt32Bits(section[0, 0]):X8} cell1=0x{BitConverter.SingleToInt32Bits(section[1, 0]):X8}");

var tiny = raw.LoadFile(Path.Combine(outDir, "tiny-in.r32"), 0, 0, 1, 1, 4, 4);
byte[] tinyOut = SaveChannel(raw, tiny);
File.WriteAllBytes(Path.Combine(outDir, "tiny-out.r32"), tinyOut);
Console.WriteLine($"tiny {tinyOut.Length}");

bool wordFailed = false;
try
{
    var word = raw.LoadFile(Path.Combine(outDir, "word-in.r32"), 0, 0, 1, 1, 17, 16);
    byte[] wordOut = SaveChannel(raw, word);
    File.WriteAllBytes(Path.Combine(outDir, "word-out.r32"), wordOut);
    Console.WriteLine($"word {wordOut.Length} cell16={(double)word[16, 0]}");
}
catch (Exception ex)
{
    wordFailed = true;
    File.WriteAllText(Path.Combine(outDir, "word.txt"), ex.GetType().FullName + "\n");
    Console.WriteLine($"word {ex.GetType().FullName}");
}

try
{
    raw.LoadFile(Path.Combine(outDir, "taint-in.r32"), 0, 0, 1, 1, 4, 4);
    Console.WriteLine("taint loaded");
    return 4;
}
catch (Exception ex)
{
    File.WriteAllText(Path.Combine(outDir, "taint.txt"), ex.GetType().FullName + "\n");
    Console.WriteLine($"taint {ex.GetType().FullName}");
}

try
{
    using var input = new MemoryStream(shortIn, writable: false);
    raw.LoadStream(input);
    Console.WriteLine("short loaded");
    return 1;
}
catch (Exception ex)
{
    File.WriteAllText(Path.Combine(outDir, "short.txt"), ex.GetType().FullName + "\n");
    Console.WriteLine($"short {ex.GetType().FullName}");
}

if (wordFailed)
    return 5;

if (!loaded.AsSpan().SequenceEqual(streamed))
{
    int mismatch = FirstMismatch(loaded, streamed);
    Console.WriteLine($"load oar differs from LoadStream at byte {mismatch}");
    return 3;
}

if (!Distinct(displacement, loaded) || !Distinct(rotation90, loaded) || !Distinct(rotation45, rotation90))
{
    Console.WriteLine("a displacement or rotation load matched a load it must not");
    return 7;
}
if (!rotation270.AsSpan().SequenceEqual(rotationNeg90))
{
    int mismatch = FirstMismatch(rotation270, rotationNeg90);
    Console.WriteLine($"rotation -90 differs from 270 at byte {mismatch}");
    return 8;
}
if (!Distinct(bounding, initial) || !Distinct(bounding, loaded))
{
    Console.WriteLine("bounding-origin load did not read past the region corner");
    return 9;
}
int maskAt = (10 * 256 + 10) * 4;
if (!mask.AsSpan(maskAt, 4).SequenceEqual(initial.AsSpan(maskAt, 4)) || mask.AsSpan().SequenceEqual(loaded))
{
    Console.WriteLine("the -65535 sample did not keep the destination cell");
    return 10;
}
if (!f32Loaded.AsSpan().SequenceEqual(loaded) || !clip.AsSpan().SequenceEqual(loaded))
{
    Console.WriteLine("the .f32 load or the clipped bounding size differs from the default load");
    return 11;
}
foreach (byte[] saved in new[] { displacement, rotation90, rotation45, rotation270, rotationNeg90, bounding, mask, f32Loaded, clip, rotation180, rotation45Disp, maskZ, fractional, rotationNeg45, displacementNegX, displacement3e9, origin3e9, combination })
{
    if (saved.Length != 256 * 256 * 4)
    {
        Console.WriteLine($"a merged save is {saved.Length} bytes");
        return 12;
    }
}
if (!Distinct(rotation180, loaded) || !Distinct(rotation180, rotation90))
{
    Console.WriteLine("rotation 180 matched a load it must not");
    return 13;
}
if (!maskZ.AsSpan(maskAt, 4).SequenceEqual(initial.AsSpan(maskAt, 4)) || maskZ.AsSpan().SequenceEqual(mask))
{
    Console.WriteLine("mask displacement Z changed the masked cell or left the rest of the map");
    return 14;
}
if (!displacement3e9.AsSpan().SequenceEqual(initial) || !origin3e9.AsSpan().SequenceEqual(initial))
{
    Console.WriteLine("a 3e9 displacement or bounding origin changed the map");
    return 15;
}
if (initial512.Length != 512 * 512 * 4 || varregion.Length != 512 * 512 * 4 || varregion.AsSpan().SequenceEqual(initial512))
{
    Console.WriteLine($"the 512 destination load is initial {initial512.Length} merged {varregion.Length}");
    return 16;
}

if (!StoreLoadedTerrain(scene, archiver, initial, oarPath))
    return 17;

Console.WriteLine("load oar matches LoadStream");
return 0;

/// A default `load oar`, then the patch check and the terrain tick.
/// A sentinel baked row is stored first. The load must replace it.
/// `GetDatabaseBlob` of the row `SaveTerrain` stored is `terrain-row.bin`.
/// The tick before the check does not store. A later check and tick do not
/// store again.
static bool StoreLoadedTerrain(Scene scene, ArchiverModule archiver, byte[] initial, string oarPath)
{
    Restore(scene, initial);
    UUID region = scene.RegionInfo.RegionID;
    int sizeX = (int)scene.RegionInfo.RegionSizeX;
    int sizeY = (int)scene.RegionInfo.RegionSizeY;
    int sizeZ = (int)scene.RegionInfo.RegionSizeZ;
    var bakedSentinel = new TerrainData(sizeX, sizeY, sizeZ);
    scene.SimulationDataService.StoreBakedTerrain(bakedSentinel, region);
    archiver.HandleLoadOarConsoleCommand(
        "RegionArchiverModule",
        new[] { "load", "oar", oarPath });

    TerrainData live = scene.Heightmap.GetTerrainData();
    TerrainData baked = scene.SimulationDataService.LoadBakedTerrain(region, sizeX, sizeY, sizeZ);
    if (baked is null || ReferenceEquals(baked, bakedSentinel))
    {
        Console.WriteLine("load oar did not replace the baked terrain row");
        return false;
    }
    baked.GetDatabaseBlob(out int bakedRevision, out Array bakedBlob);
    if (bakedRevision != 23 || bakedBlob is not byte[] bakedBytes || bakedBytes.Length == 0)
    {
        Console.WriteLine($"baked row revision {bakedRevision} is not the gzip blob");
        return false;
    }
    File.WriteAllBytes(Path.Combine(Path.GetDirectoryName(oarPath), "baked-row.bin"), bakedBytes);

    var sentinel = new TerrainData(sizeX, sizeY, sizeZ);
    scene.SimulationDataService.StoreTerrain(sentinel, region);

    scene.EventManager.TriggerTerrainTick();
    if (!ReferenceEquals(scene.SimulationDataService.LoadTerrain(region, sizeX, sizeY, sizeZ), sentinel))
    {
        Console.WriteLine("terrain tick stored before the patch check");
        return false;
    }

    scene.EventManager.TriggerTerrainCheckUpdates();
    TerrainData stored = null;
    for (int i = 0; i < 50; i++)
    {
        scene.EventManager.TriggerTerrainTick();
        TerrainData row = scene.SimulationDataService.LoadTerrain(region, sizeX, sizeY, sizeZ);
        if (ReferenceEquals(row, live))
        {
            stored = row;
            break;
        }
        Thread.Sleep(20);
    }
    if (stored is null)
    {
        Console.WriteLine("terrain tick did not store the loaded map");
        return false;
    }

    stored.GetDatabaseBlob(out int revision, out Array blob);
    if (revision != 23 || blob is not byte[] bytes || bytes.Length == 0)
    {
        Console.WriteLine($"terrain row revision {revision} is not the gzip blob");
        return false;
    }
    stored.GetDatabaseBlob(out int againRevision, out Array again);
    if (againRevision != revision || again is not byte[] againBytes || !againBytes.AsSpan().SequenceEqual(bytes))
    {
        Console.WriteLine("GetDatabaseBlob is not stable");
        return false;
    }

    string outDir = Path.GetDirectoryName(oarPath);
    File.WriteAllBytes(Path.Combine(outDir, "terrain-row.bin"), bytes);

    scene.SimulationDataService.StoreTerrain(sentinel, region);
    scene.EventManager.TriggerTerrainCheckUpdates();
    for (int i = 0; i < 10; i++)
    {
        Thread.Sleep(20);
        scene.EventManager.TriggerTerrainTick();
        if (!ReferenceEquals(scene.SimulationDataService.LoadTerrain(region, sizeX, sizeY, sizeZ), sentinel))
        {
            Console.WriteLine("a second terrain tick stored the map again");
            return false;
        }
    }

    Console.WriteLine($"terrain tick stored revision {revision}, {bytes.Length} bytes");
    return true;
}

static int channelWidth(byte[] saved)
{
    return saved.Length / 4;
}

static bool Distinct(byte[] left, byte[] right)
{
    return !left.AsSpan().SequenceEqual(right);
}

static byte[] LoadOptions(ArchiverModule archiver, TerrainModule terrain, Scene scene, byte[] initial, string oar, params string[] options)
{
    Restore(scene, initial);
    var args = new List<string> { "load", "oar", oar };
    args.AddRange(options);
    archiver.HandleLoadOarConsoleCommand("RegionArchiverModule", args.ToArray());
    return Save(terrain, "case.r32");
}

static void Restore(Scene scene, byte[] initial)
{
    int edge = scene.Heightmap.Width;
    if (initial.Length != edge * edge * 4 || scene.Heightmap.Height != edge)
    {
        throw new InvalidOperationException($"heightmap save is {initial.Length} bytes for edge {edge}");
    }
    for (int y = 0; y < edge; y++)
    {
        for (int x = 0; x < edge; x++)
        {
            float value = BinaryPrimitives.ReadSingleLittleEndian(initial.AsSpan((y * edge + x) * 4));
            scene.Heightmap[x, y] = value;
        }
    }
}

static int FirstMismatch(byte[] left, byte[] right)
{
    int n = Math.Min(left.Length, right.Length);
    for (int i = 0; i < n; i++)
    {
        if (left[i] != right[i])
            return i;
    }
    return n;
}

static byte[] Save(TerrainModule terrain, string name)
{
    var stream = new KeepStream();
    terrain.SaveToStream(name, stream);
    return stream.ToArray();
}

static byte[] SaveChannel(RAW32 raw, ITerrainChannel channel)
{
    var stream = new KeepStream();
    raw.SaveStream(stream, channel);
    return stream.ToArray();
}

static byte[] BuildMember()
{
    const int edge = 256;
    byte[] raw = new byte[edge * edge * 4 + 7];
    for (int y = 0; y < edge; y++)
    {
        for (int x = 0; x < edge; x++)
        {
            float value;
            if (y == 0 && x == 0)
                value = float.NaN;
            else if (y == 0 && x == 1)
                value = float.PositiveInfinity;
            else if (y == 0 && x == 2)
                value = float.NegativeInfinity;
            else if (y == 0 && x == 3)
                value = BitConverter.Int32BitsToSingle(unchecked((int)0x80000000));
            else if (y == 0 && x == 4)
                value = 1.0001f;
            else if (y == 0 && x == 5)
                value = -12.5f;
            else if (y == 0 && x == 6)
                value = BitConverter.Int32BitsToSingle(1);
            else if (y == 0 && x == 7)
                value = 100f;
            else
                value = ((x * 17 + y * 3) % 10007) * 0.01f;
            Write(raw, y * edge + x, value);
        }
    }
    for (int i = edge * edge * 4; i < raw.Length; i++)
        raw[i] = 0xA5;
    return raw;
}

static byte[] BuildWide()
{
    const int edge = 512;
    byte[] raw = new byte[edge * edge * 4];
    for (int y = 0; y < edge; y++)
    {
        for (int x = 0; x < edge; x++)
            Write(raw, y * edge + x, ((x * 17 + y * 3) % 10007) * 0.01f);
    }
    return raw;
}

static byte[] BuildTrim()
{
    const int edge = 300;
    byte[] raw = new byte[edge * edge * 4];
    for (int i = 0; i < edge * edge; i++)
        Write(raw, i, i * 0.001f);
    return raw;
}

static byte[] BuildSection()
{
    // offsetX 1, offsetY 1, fileWidth 2, section 16x16: one Y strip of
    // 16 * (2 * 16) floats, then each row skips 16 and reads 16.
    const int count = 1024;
    byte[] raw = new byte[count * 4];
    for (int i = 0; i < count; i++)
        Write(raw, i, i);
    Write(raw, 528, float.NaN);
    Write(raw, 529, BitConverter.Int32BitsToSingle(unchecked((int)0x80000000)));
    Write(raw, 530, float.PositiveInfinity);
    Write(raw, 531, BitConverter.Int32BitsToSingle(1));
    return raw;
}

static void Write(byte[] raw, int index, float value)
{
    BinaryPrimitives.WriteSingleLittleEndian(raw.AsSpan(index * 4), value);
}

static void WriteOar(string path, string terrainName, byte[] member)
{
    byte[] xml = Encoding.ASCII.GetBytes(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<archive major_version=\"0\" minor_version=\"3\">\n</archive>\n");
    using var tar = new MemoryStream();
    WriteTar(tar, "archive.xml", xml);
    WriteTar(tar, terrainName, member);
    tar.Write(new byte[1024]);
    using var file = File.Create(path);
    using var gzip = new GZipStream(file, CompressionLevel.SmallestSize);
    gzip.Write(tar.ToArray());
}

static void WriteTar(Stream tar, string name, byte[] body)
{
    byte[] header = new byte[512];
    byte[] nameBytes = Encoding.ASCII.GetBytes(name);
    if (nameBytes.Length > 100)
        throw new InvalidOperationException(name);
    nameBytes.CopyTo(header, 0);
    PutOctal(header, 100, 8, Convert.ToInt32("644", 8));
    PutOctal(header, 108, 8, 0);
    PutOctal(header, 116, 8, 0);
    PutOctal(header, 124, 12, body.Length);
    PutOctal(header, 136, 12, 0);
    for (int i = 148; i < 156; i++)
        header[i] = 0x20;
    header[156] = (byte)'0';
    Encoding.ASCII.GetBytes("ustar").CopyTo(header, 257);
    header[262] = 0;
    header[263] = (byte)'0';
    header[264] = (byte)'0';
    int sum = 0;
    foreach (byte b in header)
        sum += b;
    PutOctal(header, 148, 7, sum);
    header[155] = 0x20;
    tar.Write(header);
    tar.Write(body);
    int pad = (512 - (body.Length % 512)) % 512;
    if (pad != 0)
        tar.Write(new byte[pad]);
}

static void PutOctal(byte[] header, int offset, int width, int value)
{
    string text = Convert.ToString(value, 8).PadLeft(width - 1, '0');
    Encoding.ASCII.GetBytes(text).CopyTo(header, offset);
    header[offset + width - 1] = 0;
}

sealed class KeepStream : MemoryStream
{
    protected override void Dispose(bool disposing)
    {
    }
}
