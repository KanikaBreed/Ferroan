// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The terrain LLRAW loader at Pin10 (Q731, P5.18o).
//
// What is recorded is what the pinned code answers, not what Ferroan produces:
//
//   * `LLRAW.LoadStream` (`FileLoaders/LLRAW.cs` 152-179) over the committed
//     bodies, and `LLRAW.SaveStream` (189-250) over the two maps below, whose
//     bytes are committed whole because the format writes none of its own
//     metadata and every byte is a measurement;
//   * the lookup table `BuildLookupHeightTable` (60-72) builds and
//     `Array.Sort` orders, read back through reflection after the pin's own
//     method ran, with the digest of the arrangement and of the index every
//     outcome class of `SaveStream`'s binary search (213-217) picks. The
//     arrangement is what decides which of several equal-height encodings a
//     save writes, so it is recorded rather than inferred;
//   * `TerrainModule.LoadFromStream` (440-448) and `SaveToStream` (562-580)
//     over a real scene, so the heightmap the viewer receives after a `.raw`
//     load and the `SupportedHeight > MaxHeight()` gate are measured rather
//     than inferred, and the loader's identity facts (`FileExtension`,
//     `SupportedHeight`, `ToString`, the tile-save flags) the loader table
//     (`TerrainModule.cs` 738) registers them under.
//
// `fixtures/llraw/body.raw`, `trim.raw`, `short.raw` and `empty.raw` are
// **inputs**, committed and read in both modes, so a fixture cannot be
// regenerated against bytes this run invented. Every other file is a
// recording. The tail case and the three short-read cases are derived from the
// committed body in both modes, and each derived input's length and SHA-256 go
// into the recording beside the committed inputs' lines, so the derivation is
// pinned by the run's own output and not only by the code below.

using System.Buffers.Binary;
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Region.CoreModules.World.Terrain;
using OpenSim.Region.CoreModules.World.Terrain.FileLoaders;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;

const string Pin = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

if (args.Length != 4 || (args[0] != "generate" && args[0] != "verify") || args[2] != "--revision")
{
    Console.Error.WriteLine("usage: LlrawOracle generate|verify <directory> --revision <sha>");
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

// `cargo xtask` runs the oracle with the repository root as the working
// directory, and `ServerUtils.LoadPlugin` reaches the inventory service through
// `Assembly.LoadFrom("OpenSim.Services.InventoryService.dll")`, which resolves
// that bare name against the process working directory and not the application
// directory. Every other oracle that builds a `SceneHelpers` makes the same
// change for the same reason; the directory argument is absolute, so nothing
// below depends on the previous working directory.
Directory.SetCurrentDirectory(AppContext.BaseDirectory);

// ---------------------------------------------------------------------------
// The inputs, read before anything is written and in both modes.
//
// `body.raw` is a conformant 256x256 LLRAW file: 13 bytes per cell, the first
// two the height (`byte0 * (byte1 / 128)`), the rest the pattern the pin's own
// saver writes. Its layout is written out in `fixtures/llraw/README.md` and
// `the_body_is_the_pattern_it_claims_to_be` in
// `crates/ferroan-scene/src/llraw.rs` regenerates it from that description and
// holds the committed file to it, so the body is auditable from the tree alone.
// The eighteen special cells on the channel's bottom row (file row 255) carry
// the ties, the extremes and the byte pairs whose heights repeat.
//
// `trim.raw` is `body.raw` plus 6,669 bytes of 0xA5: 257x257 cells' worth, so
// `LoadStream`'s square root lands on 257, the trim to a multiple of 256 takes
// it to 256, and the trailing 6,669 bytes are never read. `short.raw` is 100
// bytes of 0xA5 and `empty.raw` is nothing: both trim up to 256 and run out of
// stream, which is the `EndOfStreamException` the pin's `BinaryReader` throws.
// ---------------------------------------------------------------------------
string bodyPath = Path.Combine(directory, "body.raw");
string trimPath = Path.Combine(directory, "trim.raw");
string shortPath = Path.Combine(directory, "short.raw");
string emptyPath = Path.Combine(directory, "empty.raw");
foreach (string missing in new[] { bodyPath, trimPath, shortPath, emptyPath })
{
    if (!File.Exists(missing))
    {
        Console.Error.WriteLine($"{Path.GetFileName(missing)} is missing from {directory}");
        return 1;
    }
}
byte[] body = File.ReadAllBytes(bodyPath);
byte[] trim = File.ReadAllBytes(trimPath);
byte[] shortIn = File.ReadAllBytes(shortPath);
byte[] empty = File.ReadAllBytes(emptyPath);
// The tail case is derived from the committed body in both modes: two extra
// bytes make the length 851,970, whose integer division by 13 is still 65,536,
// so the square is 256 and the two trailing bytes are never read.
byte[] tail = new byte[body.Length + 2];
body.CopyTo(tail, 0);
tail[^2] = 0xA5;
tail[^1] = 0x2B;

// The short-read cases are derived from the committed body in both modes too,
// and they measure the one place `LoadStream` does not throw on a file shorter
// than the square its length implies. `bs.ReadBytes(11)` (173) answers the
// bytes a stream has instead of throwing, so the last cell's skip short-reads
// while both of that cell's `ReadByte`s (172) are still in range: at 851,967
// bytes — one under the full square — and at 851,957 — eleven under, where the
// skip has nothing left to read — the pin answers a complete 256x256 channel,
// because the bytes the stream runs out of are skip bytes and carry no height.
// At 851,956, one byte below that window, the last cell's second `ReadByte` is
// past the end and the `EndOfStreamException` follows, the exception
// `short.raw` and `empty.raw` already record. The three lengths are recorded
// with their own size and SHA-256 beside the committed inputs' lines, so the
// window's two ends and the refusal below it are each pinned by the recording
// and not by this comment's arithmetic.
byte[] cut1 = Oracle.Cut(body, 1);
byte[] cut11 = Oracle.Cut(body, 11);
byte[] cut12 = Oracle.Cut(body, 12);

var lines = new StringBuilder();
lines.Append("pin ").Append(revision).Append('\n');
lines.Append("body ").Append(body.Length).Append(' ').Append(Oracle.Sha(body)).Append('\n');
lines.Append("trim ").Append(trim.Length).Append(' ').Append(Oracle.Sha(trim)).Append('\n');
lines.Append("short ").Append(shortIn.Length).Append(' ').Append(Oracle.Sha(shortIn)).Append('\n');
lines.Append("empty ").Append(empty.Length).Append(' ').Append(Oracle.Sha(empty)).Append('\n');
lines.Append("cut1 ").Append(cut1.Length).Append(' ').Append(Oracle.Sha(cut1)).Append('\n');
lines.Append("cut11 ").Append(cut11.Length).Append(' ').Append(Oracle.Sha(cut11)).Append('\n');
lines.Append("cut12 ").Append(cut12.Length).Append(' ').Append(Oracle.Sha(cut12)).Append('\n');

// ---------------------------------------------------------------------------
// The loader's identity, as the loader table (TerrainModule.cs 738) registers
// it: `m_loaders[".raw"] = new LLRAW()`.
// ---------------------------------------------------------------------------
var llraw = new LLRAW();
lines.Append("loader LLRAW type ").Append(llraw.GetType().Name)
    .Append(" extension ").Append(llraw.FileExtension)
    .Append(" supported-height ").Append(llraw.SupportedHeight)
    .Append(" tile-save ").Append(llraw.SupportsTileSave() ? "true" : "false")
    .Append(" extended-tile-save ").Append(llraw.SupportsExtendedTileSave() ? "true" : "false")
    .Append(" tostring ").Append(llraw.ToString()).Append('\n');

// ---------------------------------------------------------------------------
// The lookup table, built by the pin's own `BuildLookupHeightTable` and read
// back through reflection. `SaveStream` (191-192) builds it on first use and
// drops it at 249, so the field is only reachable by running the method.
// ---------------------------------------------------------------------------
MethodInfo build = typeof(LLRAW).GetMethod("BuildLookupHeightTable", BindingFlags.NonPublic | BindingFlags.Instance)
    ?? throw new InvalidOperationException("the pin carries no BuildLookupHeightTable");
FieldInfo tableField = typeof(LLRAW).GetField("LookupHeightTable", BindingFlags.NonPublic | BindingFlags.Instance)
    ?? throw new InvalidOperationException("the pin carries no LookupHeightTable field");
build.Invoke(llraw, null);
Array built = (Array)tableField.GetValue(llraw)!;
if (built.Length != 256 * 256)
{
    Console.Error.WriteLine($"the lookup table holds {built.Length} entries");
    return 1;
}
var table = new LLRAW.HeightmapLookupValue[built.Length];
for (int k = 0; k < built.Length; k++)
    table[k] = (LLRAW.HeightmapLookupValue)built.GetValue(k)!;

bool sorted = true;
for (int k = 1; k < table.Length; k++)
{
    if (table[k].Value < table[k - 1].Value)
    {
        sorted = false;
        break;
    }
}
lines.Append("table built ").Append(table.Length).Append(" sorted ").Append(sorted ? "true" : "false").Append('\n');
if (!sorted)
    return 1;

// The arrangement: every position's Index field, in order, as little-endian
// u16. `Array.Sort` is not stable, and which of several equal-height entries
// lands where decides the bytes a save writes, so the whole arrangement is
// what Ferroan's port of the runtime's introsort is compared against.
var arrangement = new byte[table.Length * 2];
for (int k = 0; k < table.Length; k++)
    BinaryPrimitives.WriteUInt16LittleEndian(arrangement.AsSpan(k * 2), table[k].Index);
lines.Append("arrangement ").Append(table.Length).Append(' ').Append(Oracle.Sha(arrangement)).Append('\n');

// The blocks of equal value, in ascending value order.
var blockStart = new List<int>();
var blockEnd = new List<int>();
var blockValue = new List<float>();
{
    int k = 0;
    while (k < table.Length)
    {
        int end = k;
        while (end + 1 < table.Length && table[end + 1].Value == table[k].Value)
            end++;
        blockStart.Add(k);
        blockEnd.Add(end);
        blockValue.Add(table[k].Value);
        k = end + 1;
    }
}
lines.Append("blocks ").Append(blockValue.Count)
    .Append(" first-value ").Append(Oracle.Invariant(blockValue[0]))
    .Append(" last-value ").Append(Oracle.Invariant(blockValue[^1])).Append('\n');

// The outcome classes of `SaveStream`'s search (213-217), in one fixed order:
// the index the search picks for every block's own value (the found case),
// then for every value plus one two-hundred-and-fifty-sixth (the gap case,
// which lands on the last entry of the block below), then for 1000 (above the
// table's maximum, which lands on the last entry). The chosen Index fields, as
// little-endian u16 in that order, are what Ferroan's ported search must pick
// the same of.
var outcomes = new List<ushort>(blockValue.Count * 2 + 1);
foreach (float value in blockValue)
    outcomes.Add(Oracle.ChosenIndex(table, value));
foreach (float value in blockValue)
    outcomes.Add(Oracle.ChosenIndex(table, value + 1f / 256f));
outcomes.Add(Oracle.ChosenIndex(table, 1000f));
var outcomeBytes = new byte[outcomes.Count * 2];
for (int k = 0; k < outcomes.Count; k++)
    BinaryPrimitives.WriteUInt16LittleEndian(outcomeBytes.AsSpan(k * 2), outcomes[k]);
lines.Append("outcomes found ").Append(blockValue.Count)
    .Append(" gap ").Append(blockValue.Count)
    .Append(" above 1")
    .Append(" sha ").Append(Oracle.Sha(outcomeBytes)).Append('\n');

// The reflection table against the real `SaveStream`: one cell of a 16x16 map
// at the target height, the thirteen bytes the pin wrote for that cell, and
// whether the reflected table's prediction matches them. A mismatch here would
// mean the recorded arrangement and outcomes are not what the save path uses.
foreach (float target in new[] { 0f, -1f, 1f, 0.5f, 100f, 508.0078125f, 511f, 0.3f })
{
    var probe = new TerrainChannel(16, 16);
    probe[3, 5] = target;
    byte[] written = Oracle.SaveChannel(llraw, probe);
    // The file row of channel cell (3,5) is 15-5 = 10 (SaveStream 201).
    int at = (10 * 16 + 3) * 13;
    byte[] cell = written.AsSpan(at, 13).ToArray();
    ushort chosen = Oracle.ChosenIndex(table, target);
    byte[] predicted = Oracle.Pattern(chosen);
    bool match = cell.AsSpan().SequenceEqual(predicted);
    lines.Append("crosscheck t=").Append(Oracle.Invariant(target))
        .Append(" bytes ").Append(Convert.ToHexString(cell).ToLowerInvariant())
        .Append(" match ").Append(match ? "true" : "false").Append('\n');
    if (!match)
    {
        Console.Error.WriteLine($"the reflected table disagrees with SaveStream at t={target}");
        return 1;
    }
}

// ---------------------------------------------------------------------------
// The loads, straight at the loader.
// ---------------------------------------------------------------------------
lines.Append("load body ").Append(Oracle.Load(llraw, body)).Append('\n');
lines.Append("load trim ").Append(Oracle.Load(llraw, trim)).Append('\n');
lines.Append("load tail ").Append(Oracle.Load(llraw, tail)).Append('\n');
lines.Append("load short ").Append(Oracle.Load(llraw, shortIn)).Append('\n');
lines.Append("load empty ").Append(Oracle.Load(llraw, empty)).Append('\n');
// The short-read window and the byte below it: what `ReadBytes(11)` (173)
// answers instead of throwing, and where the last cell's `ReadByte` (172)
// still throws.
lines.Append("load cut1 ").Append(Oracle.Load(llraw, cut1)).Append('\n');
lines.Append("load cut11 ").Append(Oracle.Load(llraw, cut11)).Append('\n');
lines.Append("load cut12 ").Append(Oracle.Load(llraw, cut12)).Append('\n');

// ---------------------------------------------------------------------------
// The saves, straight at the loader. `ladder` tiles twenty values over the
// cells at (x + 2y) mod 20, which is asymmetric in x and in y, so a transposed
// or a vertically flipped reading changes the bytes instead of passing. The
// values carry the tie blocks (0 has 511 encodings, 1 has 8), the clamp
// (-1, -100), the gaps (0.3, 300.5, 508), the maximum (508.0078125) and the
// heights above it (511, 1000).
// ---------------------------------------------------------------------------
float[] ladder =
{
    0f, -1f, -100f, 0.0078125f, 0.25f, 0.5f, 1f, 63.5f, 64f, 100f,
    127.5f, 128f, 200f, 255f, 300.5f, 508f, 508.0078125f, 511f, 1000f, 0.3f,
};
lines.Append("ladder-values ").Append(string.Join(":", Oracle.Invariant(ladder))).Append('\n');
TerrainChannel ladderMap = Oracle.Map(16, 16, ladder);
lines.Append("map ladder ").Append(ladderMap.Width).Append(' ').Append(ladderMap.Height).Append(' ')
    .Append(Oracle.ChannelDigest(ladderMap)).Append('\n');
byte[] ladderSave = Oracle.SaveChannel(llraw, ladderMap);
lines.Append("save ladder wrote ").Append(ladderSave.Length).Append(" bytes ").Append(Oracle.Sha(ladderSave)).Append('\n');
lines.Append("save ladder head ").Append(Oracle.Hex(ladderSave, 16)).Append('\n');

// The round trip at the region size: the same ladder over a 256x256 map, saved
// and loaded back through the pin's own two methods. The reloaded channel is
// not the saved map — every height is re-encoded through the lookup table — and
// what the pin's round trip answers is recorded so Ferroan's composition is
// compared against it and not against itself.
TerrainChannel bigMap = Oracle.Map(256, 256, ladder);
byte[] bigSave = Oracle.SaveChannel(llraw, bigMap);
lines.Append("roundtrip save ").Append(bigSave.Length).Append(" bytes ").Append(Oracle.Sha(bigSave)).Append('\n');
lines.Append("roundtrip reload ").Append(Oracle.Load(llraw, bigSave)).Append('\n');

// ---------------------------------------------------------------------------
// The module paths: `LoadFromStream` 440-448 and `SaveToStream` 562-580 over a
// real scene, so the heightmap the viewer receives after the load is recorded
// off the scene's own channel.
// ---------------------------------------------------------------------------
var helpers = new SceneHelpers();
Scene loads = helpers.SetupScene("llraw", UUID.Random(), 1000, 1000);
loads.Heightmap = new TerrainChannel(256, 256);
SceneHelpers.SetupSceneModules(loads, new TerrainModule());
ITerrainModule loadsTerrain = loads.RequestModuleInterface<ITerrainModule>()
    ?? throw new InvalidOperationException("the scene registered no terrain module");
lines.Append("module load .raw ").Append(Oracle.ModuleLoad(loadsTerrain, "terrain.raw", body)).Append('\n');
lines.Append("module channel after .raw load ").Append(Oracle.ChannelDigest(loads.Heightmap)).Append('\n');
lines.Append("module cells after .raw load ").Append(Oracle.SampleCells(loads.Heightmap)).Append('\n');
Oracle.Outcome moduleSave = Oracle.ModuleSave(loadsTerrain, "terrain.raw");
lines.Append("module save .raw ").Append(moduleSave.Described()).Append('\n');
if (moduleSave.Bytes is null)
    return 1;

// A second scene whose map puts `SupportedHeight` (4096) at or below
// `MaxHeight()`, which is the branch at 568 that selects no loader.
Scene gate = helpers.SetupScene("llraw-gate", UUID.Random(), 1001, 1000);
gate.Heightmap = Oracle.Filled(256, 256, 5000f);
SceneHelpers.SetupSceneModules(gate, new TerrainModule());
ITerrainModule gateTerrain = gate.RequestModuleInterface<ITerrainModule>()
    ?? throw new InvalidOperationException("the scene registered no terrain module");
Oracle.Outcome gateSave = Oracle.ModuleSave(gateTerrain, "terrain.raw");
lines.Append("module save .raw gate ").Append(gateSave.Described()).Append('\n');

// ---------------------------------------------------------------------------
// Assemble.
// ---------------------------------------------------------------------------
byte[] encoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(lines.ToString());
string digest = Convert.ToHexString(SHA256.HashData(encoded)).ToLowerInvariant();
Directory.CreateDirectory(directory);
string casesPath = Path.Combine(directory, "cases.txt");
string digestPath = Path.Combine(directory, "digest.txt");
string savePath = Path.Combine(directory, "save-ladder.raw");

if (action == "verify")
{
    foreach (string missing in new[] { casesPath, digestPath, savePath })
    {
        if (!File.Exists(missing))
        {
            Console.Error.WriteLine($"{Path.GetFileName(missing)} is missing");
            return 1;
        }
    }
    byte[] stored = File.ReadAllBytes(casesPath);
    string storedDigest = File.ReadAllText(digestPath).Trim();
    if (!stored.AsSpan().SequenceEqual(encoded) || storedDigest != digest)
    {
        Console.Error.WriteLine($"llraw fixture differs: {digest}");
        return 1;
    }
    byte[] storedSave = File.ReadAllBytes(savePath);
    if (!storedSave.AsSpan().SequenceEqual(ladderSave))
    {
        Console.Error.WriteLine(
            $"save-ladder.raw differs: {Oracle.Sha(ladderSave)} against {storedSave.Length} stored bytes");
        return 1;
    }
}
else
{
    File.WriteAllBytes(casesPath, encoded);
    File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
    File.WriteAllBytes(savePath, ladderSave);
}

Console.Out.Write(lines.ToString());
return 0;

/// <summary>
/// The measurements that need no scene, and the ones that do.
/// </summary>
static class Oracle
{
    /// One operation's answer: bytes it wrote, or the exception it threw, or the
    /// string a void call left.
    public sealed class Outcome
    {
        public byte[] Bytes;
        public string Threw;
        public string Note;

        public string Described()
        {
            if (Threw is not null)
                return $"threw {Threw}";
            if (Bytes is not null)
                return $"wrote {Bytes.Length} bytes {Sha(Bytes)}";
            return Note ?? "returned";
        }
    }

    public static string Sha(byte[] bytes) => Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant();

    public static string Hex(byte[] bytes, int count) =>
        Convert.ToHexString(bytes, 0, Math.Min(count, bytes.Length)).ToLowerInvariant();

    public static string[] Invariant(float[] values) =>
        values.Select(value => value.ToString("R", CultureInfo.InvariantCulture)).ToArray();

    public static string Invariant(float value) => value.ToString("R", CultureInfo.InvariantCulture);

    /// The cells of a channel in `y * width + x` order, the order
    /// `ferroan_scene::Heightmap` keeps, as their own float bits.
    public static string ChannelDigest(ITerrainChannel channel)
    {
        using var buffer = new MemoryStream();
        for (int y = 0; y < channel.Height; y++)
        {
            for (int x = 0; x < channel.Width; x++)
            {
                buffer.Write(BitConverter.GetBytes(channel[x, y]));
            }
        }
        return Sha(buffer.ToArray());
    }

    /// The eight cells the 256-square recordings read, in channel coordinates.
    public static string SampleCells(ITerrainChannel channel)
    {
        int[] xs = { 0, 1, 2, 3, 10, 255, 128, 64 };
        int[] ys = { 0, 0, 0, 0, 0, 0, 64, 128 };
        var text = new StringBuilder();
        for (int i = 0; i < xs.Length; i++)
        {
            if (i > 0)
                text.Append(' ');
            text.Append(FormattableString.Invariant(
                $"({xs[i]},{ys[i]})={channel[xs[i], ys[i]].ToString("R", CultureInfo.InvariantCulture)}"));
        }
        return text.ToString();
    }

    /// `SaveStream`'s search (213-217) over the reflected table: the Index the
    /// pin would write for a cell at height `t`, negatives clamped as 204 does.
    public static ushort ChosenIndex(LLRAW.HeightmapLookupValue[] table, float t)
    {
        double clamped = t;
        if (clamped < 0d)
            clamped = 0d;
        int index = Array.BinarySearch(table, new LLRAW.HeightmapLookupValue(0, (float)clamped));
        if (index < 0)
            index = ~index - 1;
        return table[index].Index;
    }

    /// The thirteen bytes `SaveStream` (233-245) writes for an index.
    public static byte[] Pattern(ushort index)
    {
        byte red = (byte)(index & 0xFF);
        byte green = (byte)((index >> 8) & 0xFF);
        return new byte[] { red, green, 20, 0, 0, 0, 0, 255, 255, 255, 255, red, green };
    }

    /// `loader.SaveStream` over a channel: the bytes it wrote, or what it threw.
    public static Outcome Save(ITerrainLoader loader, ITerrainChannel channel)
    {
        using var stream = new KeepStream();
        try
        {
            loader.SaveStream(stream, channel);
        }
        catch (Exception error)
        {
            return new Outcome { Threw = Describe(error) };
        }
        return new Outcome { Bytes = stream.ToArray() };
    }

    /// `LLRAW.SaveStream` over a channel, the bytes unwrapped.
    public static byte[] SaveChannel(LLRAW loader, ITerrainChannel channel)
    {
        Outcome outcome = Save(loader, channel);
        if (outcome.Bytes is null)
            throw new InvalidOperationException($"the save did not write bytes: {outcome.Described()}");
        return outcome.Bytes;
    }

    /// `loader.LoadStream` over a body: the channel it answered, or what it threw.
    public static string Load(ITerrainLoader loader, byte[] body)
    {
        using var stream = new MemoryStream(body, writable: false);
        try
        {
            ITerrainChannel channel = loader.LoadStream(stream);
            return FormattableString.Invariant(
                $"channel {channel.Width}x{channel.Height} {ChannelDigest(channel)} cells {SampleCells(channel)}");
        }
        catch (Exception error)
        {
            return Describe(error);
        }
    }

    /// `TerrainModule.LoadFromStream` over a body under a file name.
    public static string ModuleLoad(ITerrainModule terrain, string filename, byte[] body)
    {
        using var stream = new MemoryStream(body, writable: false);
        try
        {
            terrain.LoadFromStream(filename, stream);
            return "loaded";
        }
        catch (Exception error)
        {
            return Describe(error);
        }
    }

    /// `TerrainModule.SaveToStream` over the scene's own channel.
    public static Outcome ModuleSave(ITerrainModule terrain, string filename)
    {
        using var stream = new KeepStream();
        try
        {
            terrain.SaveToStream(filename, stream);
        }
        catch (Exception error)
        {
            return new Outcome { Threw = Describe(error) };
        }
        byte[] written = stream.ToArray();
        return written.Length == 0
            ? new Outcome { Note = "wrote nothing" }
            : new Outcome { Bytes = written };
    }

    /// A channel every cell of which is `value`.
    public static TerrainChannel Filled(int width, int height, float value)
    {
        var channel = new TerrainChannel(width, height);
        for (int x = 0; x < width; x++)
            for (int y = 0; y < height; y++)
                channel[x, y] = value;
        return channel;
    }

    /// A channel tiling `values` over its cells at (x + 2y) mod values.Length.
    public static TerrainChannel Map(int width, int height, float[] values)
    {
        var channel = new TerrainChannel(width, height);
        for (int x = 0; x < width; x++)
            for (int y = 0; y < height; y++)
                channel[x, y] = values[(x + 2 * y) % values.Length];
        return channel;
    }

    /// The committed body minus its last `count` bytes, one of the three
    /// derived short-read inputs. The count is bounded by the body's own length
    /// because a negative or larger count would name a length the derivation
    /// never meant to record.
    public static byte[] Cut(byte[] body, int count)
    {
        if (count < 0 || count > body.Length)
        {
            throw new ArgumentOutOfRangeException(nameof(count), count, "not a tail length of the body");
        }
        byte[] cut = new byte[body.Length - count];
        body.AsSpan(0, cut.Length).CopyTo(cut);
        return cut;
    }

    public static string Describe(Exception error) =>
        FormattableString.Invariant($"{error.GetType().Name}: {error.Message}");

    /// A `MemoryStream` whose `Dispose` does nothing, because the pin's
    /// `BinaryWriter` disposes the stream it was given and the bytes are read
    /// after the call returns.
    public sealed class KeepStream : MemoryStream
    {
        protected override void Dispose(bool disposing)
        {
        }
    }
}