// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The pre-encode map tile bitmap from the pinned C# generators.
//
// Each case builds a heightmap and a region settings row in a real Pin10 scene,
// reads the five colour keys and `TextureOnMapTile` from an ini the same way the
// region does, stores the case's terrain textures in the scene's asset service,
// and calls `MapImageModule.CreateMapTile`. What is recorded is the SHA-256 of
// that bitmap's pixels in logical RGBA order, row major from the top left, which
// is the order `crates/ferroan-modules/src/bitmap.rs` stores them in.
//
// `fixtures/maptile/textures.txt` is an input, committed: the JPEG 2000 bytes
// the cases store. Ferroan decodes the same bytes with pnj2k and must reach the
// average colour this program's CoreJ2K does.

using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.World.LegacyMap;
using OpenSim.Region.CoreModules.World.Terrain;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;
using SkiaSharp;

const string Pin = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

if (args.Length != 4 || (args[0] != "generate" && args[0] != "verify") || args[2] != "--revision")
{
    Console.Error.WriteLine("usage: MapTileOracle generate|verify <directory> --revision <sha>");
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

// The textures the cases store. An input in both modes, so a fixture cannot be
// regenerated against bytes this run invented.
Dictionary<UUID, byte[]> textures;
try
{
    textures = Oracle.ReadTextures(Path.Combine(directory, "textures.txt"));
}
catch (Exception error)
{
    Console.Error.WriteLine($"textures.txt: {error.Message}");
    return 1;
}

// SceneHelpers loads simulator service assemblies relative to the working
// directory.
Directory.SetCurrentDirectory(AppContext.BaseDirectory);
var helpers = new SceneHelpers();
Scene scene = helpers.SetupScene("maptile", UUID.Random(), 1000, 1000);
SceneHelpers.SetupSceneModules(scene, new TerrainModule());

var lines = new StringBuilder();
lines.Append("pin ").Append(revision).Append('\n');
int colourType = -1;
int alphaType = -1;

foreach (Oracle.MapTileCase tile in Oracle.Cases())
{
    if (scene.Entities.Count != 0)
    {
        // CreateMapTile draws prims whenever the scene has entities
        // (MapImageModule.cs 130-132). That pass is P5.57a, Q673, so a case
        // that reaches it is not evidence for this row.
        Console.Error.WriteLine(
            $"case {tile.Name}: the scene holds {scene.Entities.Count} entities");
        return 1;
    }

    Oracle.SetHeightmap(scene, tile);
    Oracle.SetSettings(scene, tile);
    foreach (UUID id in tile.Textures)
    {
        if (textures.TryGetValue(id, out byte[] data))
            Oracle.Store(scene, id, data);
    }

    IConfigSource config = new IniConfigSource();
    config.AddConfig("Map");
    config.Configs["Map"].Set("MapImageModule", "MapImageModule");
    config.Configs["Map"].Set("TextureOnMapTile", tile.Textured ? "true" : "false");
    config.Configs["Map"].Set("MapColorWater", tile.Colours[0]);
    for (int index = 0; index < 4; index++)
        config.Configs["Map"].Set($"MapColor{index + 1}", tile.Colours[index + 1]);

    var module = new MapImageModule();
    module.Initialise(config);
    module.AddRegion(scene);

    SKBitmap bitmap = module.CreateMapTile();
    if (bitmap == null)
    {
        Console.Error.WriteLine($"case {tile.Name}: CreateMapTile returned null");
        return 1;
    }

    if (colourType < 0)
    {
        // The digest is taken a pixel at a time in logical RGBA, so it does not
        // depend on the colour type Skia chose. This records the choice for a
        // reader, and refuses a bitmap whose rows are not packed, which would
        // make a raw dump ambiguous.
        colourType = (int)bitmap.ColorType;
        alphaType = (int)bitmap.AlphaType;
        if (bitmap.RowBytes != bitmap.Width * 4)
        {
            Console.Error.WriteLine($"case {tile.Name}: row bytes {bitmap.RowBytes}");
            return 1;
        }
    }

    string heightmap = Oracle.HeightmapDigest(scene.Heightmap);
    string pixels = Oracle.BitmapDigest(bitmap);
    bitmap.Dispose();

    RegionSettings settings = scene.RegionInfo.RegionSettings;
    lines.Append("case ")
        .Append(tile.Name).Append(' ')
        .Append(tile.Textured ? "textured" : "shaded").Append(' ')
        .Append(tile.Width).Append(' ').Append(tile.Height).Append(' ')
        .Append(Oracle.Number(tile.Water)).Append(' ')
        .Append(Oracle.Number(settings.Elevation1SW)).Append(' ')
        .Append(Oracle.Number(settings.Elevation1NW)).Append(' ')
        .Append(Oracle.Number(settings.Elevation1SE)).Append(' ')
        .Append(Oracle.Number(settings.Elevation1NE)).Append(' ')
        .Append(Oracle.Number(settings.Elevation2SW)).Append(' ')
        .Append(Oracle.Number(settings.Elevation2NW)).Append(' ')
        .Append(Oracle.Number(settings.Elevation2SE)).Append(' ')
        .Append(Oracle.Number(settings.Elevation2NE)).Append(' ')
        .Append(settings.TerrainTexture1).Append(' ')
        .Append(settings.TerrainTexture2).Append(' ')
        .Append(settings.TerrainTexture3).Append(' ')
        .Append(settings.TerrainTexture4).Append(' ')
        .Append(tile.Colours[0]).Append(' ')
        .Append(tile.Colours[1]).Append(' ')
        .Append(tile.Colours[2]).Append(' ')
        .Append(tile.Colours[3]).Append(' ')
        .Append(tile.Colours[4]).Append(' ')
        .Append(heightmap).Append(' ')
        .Append(pixels).Append(' ')
        .Append(tile.Pattern).Append('\n');
}

lines.Insert(lines.ToString().IndexOf('\n') + 1,
    $"layout colour-type {colourType} alpha-type {alphaType}\n");

byte[] encoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(lines.ToString());
string digest = Convert.ToHexString(SHA256.HashData(encoded)).ToLowerInvariant();
Directory.CreateDirectory(directory);
string casesPath = Path.Combine(directory, "cases.txt");
string digestPath = Path.Combine(directory, "digest.txt");

if (action == "verify")
{
    if (!File.Exists(casesPath) || !File.Exists(digestPath))
    {
        Console.Error.WriteLine("map tile fixture is missing");
        return 1;
    }
    byte[] stored = File.ReadAllBytes(casesPath);
    string storedDigest = File.ReadAllText(digestPath).Trim();
    if (!stored.AsSpan().SequenceEqual(encoded) || storedDigest != digest)
    {
        Console.Error.WriteLine($"map tile fixture differs: {digest}");
        return 1;
    }
}
else
{
    File.WriteAllBytes(casesPath, encoded);
    File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
}

Console.WriteLine($"map tile: {colourType} {alphaType} {digest}");
return 0;

/// The cases, the scene setup and the digests.
static class Oracle
{
    /// One case: a renderer, a heightmap, a settings row and five colour keys.
    public sealed class MapTileCase
    {
        public string Name = "";
        public bool Textured;
        public int Width = 16;
        public int Height = 16;

        /// `flat:<v>`, `ramp:<base>:<dx>:<dy>` or
        /// `block:<base>:<raised>:<x0>:<x1>:<y0>:<y1>`. The block's four bounds
        /// are two `x` fields and then two `y` fields, as `HeightAt` reads them.
        public string Pattern = "flat:20";
        public double Water = 20;

        /// Elevation1 and Elevation2 in wire order SW, NW, SE, NE.
        public double[] Start = { 10, 10, 10, 10 };
        public double[] Range = { 60, 60, 60, 60 };
        public UUID[] Textures = { UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero };

        /// `MapColorWater`, then `MapColor1` to `MapColor4`.
        public string[] Colours = { "#1D475F", "#A58976", "#455931", "#A29A8D", "#C8C8C8" };
    }

    public static IEnumerable<MapTileCase> Cases()
    {
        // The four hardcoded SL 1.20 terrain UUIDs the textured renderer seeds
        // its mapping with (TexturedMapTileRenderer.cs 130-133), and the four
        // `RegionSettings.DEFAULT_TERRAIN_TEXTURE_*` a stock region row holds.
        // They are different sets: a stock region's textures are not in the
        // seeded mapping, so each one is fetched.
        var legacy = new[]
        {
            new UUID("0bc58228-74a0-7e83-89bc-5c23464bcec5"),
            new UUID("63338ede-0037-c4fd-855b-015d77112fc8"),
            new UUID("303cd381-8560-7579-23f1-f0a880799740"),
            new UUID("53a2f406-4895-1d13-d541-d2e3b86bc19c"),
        };
        var stock = new[]
        {
            RegionSettings.DEFAULT_TERRAIN_TEXTURE_1,
            RegionSettings.DEFAULT_TERRAIN_TEXTURE_2,
            RegionSettings.DEFAULT_TERRAIN_TEXTURE_3,
            RegionSettings.DEFAULT_TERRAIN_TEXTURE_4,
        };
        var textureA = new UUID("00000000-0000-4000-8000-000000000a01");
        var textureB = new UUID("00000000-0000-4000-8000-000000000b02");
        var textureC = new UUID("00000000-0000-4000-8000-000000000c03");

        // Shaded: TextureOnMapTile false.
        yield return new MapTileCase
        {
            Name = "shaded-flat-16",
            Pattern = "flat:30",
            Water = 20,
        };
        yield return new MapTileCase
        {
            Name = "shaded-ramp-32",
            Width = 32,
            Height = 32,
            Pattern = "ramp:5:1:0.5",
            Water = 20,
        };
        yield return new MapTileCase
        {
            // A raised 7 x 7 block, so the darken arm runs along its south-west
            // edge — a cell just outside the block is lower than the one to its
            // north-east — and the pin's `x - 1 > 0` and `yr + 1 < hm.Height`
            // guards are both reached. `HeightAt` reads the four bounds as two
            // x fields and then two y fields, so this is x 3 to 9 and y 3 to 9.
            Name = "shaded-block-16",
            Pattern = "block:20:60:3:9:3:9",
            Water = 10,
        };
        yield return new MapTileCase
        {
            // Land above water, with all five keys overridden. The shaded
            // renderer reads only `MapColorWater` (`ShadedMapTileRenderer.cs`
            // 54 is its one `GetConfigVarFromSections` call), so the four land
            // keys are present and unread: a port that coloured shaded land from
            // `MapColor1` would answer red here and not green.
            Name = "shaded-keys-16",
            Pattern = "flat:30",
            Water = 20,
            Colours = new[] { "#123456", "#AA0000", "#00AA00", "#0000AA", "#AAAAAA" },
        };
        yield return new MapTileCase
        {
            // The region's own size, so the integer column ratio runs over 256
            // columns and not over 16.
            Name = "shaded-ramp-256",
            Width = 256,
            Height = 256,
            Pattern = "ramp:-20:0.25:-0.125",
            Water = 20,
        };

        // Textured: TextureOnMapTile true.
        yield return new MapTileCase
        {
            // A stock region: all four ids are the DEFAULT_TERRAIN_TEXTURE_
            // ones, which are not in the seeded mapping, so each is fetched and
            // each fetch answers nothing, and the four config colours are used.
            Name = "textured-stock-16",
            Textured = true,
            Pattern = "ramp:5:1:0.5",
            Water = 20,
            Textures = stock,
        };
        yield return new MapTileCase
        {
            // One real JPEG 2000 asset, so the decode and the average colour
            // run on pixels the pin's own decoder produced.
            Name = "textured-asset-32",
            Textured = true,
            Width = 32,
            Height = 32,
            Pattern = "ramp:5:1:0.5",
            Water = 20,
            Textures = new[] { textureA, stock[1], stock[2], stock[3] },
        };
        yield return new MapTileCase
        {
            // The four seeded UUIDs, so no fetch happens and each colour comes
            // from the mapping Initialise built.
            Name = "textured-legacy-16",
            Textured = true,
            Pattern = "ramp:5:1:0.5",
            Water = 20,
            Textures = legacy,
        };
        yield return new MapTileCase
        {
            // An asset whose bytes are not a codestream: CoreJ2K throws, the
            // renderer logs and answers the default colour.
            Name = "textured-undecodable-16",
            Textured = true,
            Pattern = "ramp:5:1:0.5",
            Water = 20,
            Textures = new[] { textureC, stock[1], stock[2], stock[3] },
        };
        yield return new MapTileCase
        {
            // Distinct elevation levels at the four corners and two assets, so
            // the bilinear low and high and both HSV interpolations run.
            Name = "textured-corners-32",
            Textured = true,
            Width = 32,
            Height = 32,
            Pattern = "ramp:20:0.5:0.25",
            Water = 10,
            Start = new[] { 0.0, 200.0, 40.0, 240.0 },
            Range = new[] { 300.0, 500.0, 340.0, 540.0 },
            Textures = new[] { textureA, textureB, stock[2], stock[3] },
        };
        yield return new MapTileCase
        {
            // `Util.BLANK_TEXTURE_UUID`, the mapping's fifth seeded entry, in
            // the first slot and three of the SL 1.20 textures in the rest, so
            // nothing is fetched and the four colours are white and three earth
            // tones. A mapping that did not seed the blank id would fetch it,
            // find nothing and answer `MapColor1` instead.
            Name = "textured-blank-16",
            Textured = true,
            Pattern = "ramp:5:1:0.5",
            Water = 20,
            Textures = new[]
            {
                Util.BLANK_TEXTURE_UUID,
                legacy[0],
                legacy[1],
                legacy[2],
            },
        };
        yield return new MapTileCase
        {
            // Land above water with all five keys overridden and the stock
            // textures, which are not in the seeded mapping and not in the
            // asset service, so all four average colours come from the keys.
            // The textured renderer reads all five (`TexturedMapTileRenderer.cs`
            // 159-163), so a renderer that ignored one of `MapColor1` to
            // `MapColor4` answers a different tile here.
            Name = "textured-keys-16",
            Textured = true,
            Pattern = "ramp:5:1:0.5",
            Water = 20,
            Colours = new[] { "#123456", "#AA0000", "#00AA00", "#0000AA", "#AAAAAA" },
            Textures = stock,
        };
        yield return new MapTileCase
        {
            // The same four keys as `textured-keys-16`, over a ramp whose
            // elevations span `Start` to `Range` instead of sitting inside its
            // first third. `hmod` is the cell's height plus a noise term, and
            // the three `interpolateHSV` call sites at 390-392 split the
            // low-to-high span into thirds, so a span of 40 over a ramp of
            // 20 to 57.5 puts cells in all three; `textured-keys-16`'s span of
            // 50 over a ramp of 5 to 27.5 tops out near 40.5 and puts no cell in
            // the third. That is the difference this case exists for. In the
            // first, hues 0 and 120
            // are 120 apart and neither test at 279-280 fires. In the third,
            // hue 240 is against hue 0, 240 apart, so `c1.h` is shifted by
            // 360 and the recorded bitmap carries the shifted hue. A port that
            // dropped the shift answers a different tile here and the same tile
            // everywhere else in `cases.txt`.
            Name = "textured-branches-16",
            Textured = true,
            Pattern = "ramp:20:1.25:1.25",
            Water = 10,
            Start = new[] { 20.0, 20.0, 20.0, 20.0 },
            Range = new[] { 60.0, 60.0, 60.0, 60.0 },
            Colours = new[] { "#123456", "#AA0000", "#00AA00", "#0000AA", "#AAAAAA" },
            Textures = stock,
        };
        yield return new MapTileCase
        {
            // All water under a textured renderer, with the water key
            // overridden and the stock textures.
            Name = "textured-water-16",
            Textured = true,
            Pattern = "flat:10",
            Water = 20,
            Colours = new[] { "#123456", "#A58976", "#455931", "#A29A8D", "#C8C8C8" },
            Textures = stock,
        };
        yield return new MapTileCase
        {
            Name = "textured-ramp-256",
            Textured = true,
            Width = 256,
            Height = 256,
            Pattern = "ramp:-20:0.25:-0.125",
            Water = 20,
            Start = new[] { 10.0, 999.0, 20.0, 999.0 },
            Range = new[] { 60.0, 1200.0, 70.0, 1200.0 },
            Textures = stock,
        };
        yield return new MapTileCase
        {
            // The block pattern under a textured renderer, which is the only
            // recorded terrain that falls toward the north-east. Every other
            // textured case is a ramp or a flat, and a ramp's two slopes make
            // `getHeight(x, y) - getHeight(x + 1, y + 1)` negative, so the
            // highlight arm at `TexturedMapTileRenderer.cs` 404-411 runs on no
            // tile the fixture records: `hfdiff` is past 0.02 only where a cell
            // is higher than the one north-east of it. The block's edge does it.
            // At (9, 9) the cell is 80 and its north-east neighbour is 20, so
            // `getHeight` answers 46.64 against 20 and `hfdiff` is
            // (46.64 - 20) * 0.06 = 1.5984. The arm desaturates and lightens the
            // colour the interpolation chose, so a port that dropped it, or that
            // used the blacken arm's bare `hfdiff` at 416-417 in place of
            // `hfdiff * highlightfactor`, answers a different tile here. The
            // shaded renderer's own arm is already covered by `shaded-block-16`,
            // which is the same pattern.
            Name = "textured-highlight-16",
            Textured = true,
            Pattern = "block:20:60:3:9:3:9",
            Water = 10,
            Textures = stock,
        };
        yield return new MapTileCase
        {
            // `Elevation2` below `Elevation1` at every corner, which is the case
            // `TexturedMapTileRenderer.cs` 373-379 exists for: "someone tried to
            // fool us. High value should be higher than low every time". With the
            // integer column and row ratios the selected corner's pair is the
            // whole span, so `low` reads 60 and `high` reads 10 and the swap is
            // the only thing that puts them the right way round. Without it every
            // cell answers `hsv1` or `hsv4` at 382-383, because `hmod` is either
            // under `low` or over `high`; with it the cells between the two
            // interpolate. No other case inverts the pair, so deleting the swap
            // changes this tile and no other recorded one.
            Name = "textured-inverted-16",
            Textured = true,
            Pattern = "ramp:20:1.25:1.25",
            Water = 10,
            Start = new[] { 60.0, 60.0, 60.0, 60.0 },
            Range = new[] { 10.0, 10.0, 10.0, 10.0 },
            Textures = stock,
        };
        yield return new MapTileCase
        {
            // A block whose raise is 6e8 metres, so the north-east difference at
            // both of its edges is past 2^31 / 4.5 = 477,218,589 and
            // `Math.Abs((int)(hfdiff * 4.5f))` is handed `int.MinValue`, which
            // throws in every compilation setting. This is the case no recorded
            // one reaches: every other pattern's largest difference is the 1180
            // metres of `textured-ramp-256`'s elevation levels.
            Name = "shaded-overflow-16",
            Pattern = "block:20:600000000:3:9:3:9",
            Water = 10,
        };
        yield return new MapTileCase
        {
            // The positive half of the same saturation, which the case above
            // cannot reach: its block puts a *negative* overflow at x = 2, before
            // any positive one, so `ShadowDebugContinue` is already false when
            // the east edge saturates and the two models answer the same tile.
            //
            // Here the only overflowing cell is the tall one at (0, 1), and it
            // overflows positively. A negative one would need a cell whose
            // north-east neighbour is it, and that neighbour is one column to the
            // left, so the cell would have to sit at x = -1. .NET 10.0.15 x64
            // Release measures `(int)(6e8f * 4.5f)` at 2147483647, so
            // `Math.Abs` of it is itself and the `+ 1` at 164 wraps to
            // `int.MinValue` and does not throw: the catch at 178 never runs.
            // The terrain is 20 at every cell, water at 5, 6e8 metres at
            // (x = 0, y = 1) and 30 metres at (x = 3, y = 2), which is the shape
            // the review measured and transcribed into a .NET 10 program. (2, 1)
            // at 20 against (3, 2) at 30 is then a difference of -10, a term of
            // 46, and a darkening of the pixel (1, 15) that the cell (1, 0)
            // painted (20, 100, 20): (0, 54, 0). A port that answered
            // `int.MinValue` for the positive saturation has the flag false by
            // then, skips that darkening and leaves (20, 100, 20), so the two
            // models answer different bitmaps and this case tells them apart.
            //
            // The explicit cell list is the fourth pattern kind because no
            // existing one can put a tall cell in column 0 next to a small step:
            // `block` gives one raised rectangle over a flat base, so every
            // non-zero difference is +raised or -raised and the two edges
            // saturate together, and `ramp` gives one constant difference, which
            // is either past 2^31 / 4.5 at every cell or nowhere near it. The
            // map is the smallest the pin's `TerrainChannel` accepts: its taint
            // array is `SizeX / 16 * SizeY / 16` bits (`TerrainData.cs` 459-460
            // and 478, `Constants.TerrainPatchSize` 16), so a smaller map leaves
            // it empty and `TerrainData.set_Item` throws
            // `IndexOutOfRangeException` from `TerrainTaintsArray.Set`.
            Name = "shaded-positive-overflow-16",
            Width = 16,
            Height = 16,
            Pattern = "cells:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:600000000:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:30:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20:20",
            Water = 5,
        };
    }

    public static void SetHeightmap(Scene scene, MapTileCase tile)
    {
        var channel = new TerrainChannel(tile.Width, tile.Height);
        string[] pattern = tile.Pattern.Split(':');
        for (int x = 0; x < tile.Width; x++)
            for (int y = 0; y < tile.Height; y++)
                channel[x, y] = HeightAt(pattern, tile.Width, x, y);
        scene.Heightmap = channel;
    }

    /// One pattern's height at a cell, as a `float`, computed in `double` and
    /// cast once. `crates/ferroan-modules` computes the same four patterns the
    /// same way and records the digest of its own buffer, so the two agree or
    /// the fixture says so.
    public static float HeightAt(string[] pattern, int width, int x, int y)
    {
        // The block's four bounds are read as two `x` fields and then two `y`
        // fields — `block:<base>:<raised>:<x0>:<x1>:<y0>:<y1>` — because that is
        // the order the fields arrive in. `crates/ferroan-modules/tests/map_tile_oracle.rs`
        // rebuilds the same four patterns and its heightmap digest is checked
        // against this side's, so the two readings have to agree.
        //
        // `cells:<v0>:<v1>:...` names every cell of the map in the order
        // `Terrain::cells` keeps them, `y * width + x`, so the list is read the
        // same way on both sides and a transposed reading changes the heightmap
        // digest rather than passing.
        double value = pattern[0] switch
        {
            "flat" => Parse(pattern[1]),
            "ramp" => Parse(pattern[1]) + Parse(pattern[2]) * x + Parse(pattern[3]) * y,
            "block" => Parse(pattern[1])
                       + (x >= ToInt(pattern[3]) && x <= ToInt(pattern[4])
                          && y >= ToInt(pattern[5]) && y <= ToInt(pattern[6])
                          ? Parse(pattern[2])
                          : 0),
            "cells" => Parse(pattern[1 + y * width + x]),
            _ => throw new InvalidOperationException($"unknown pattern {pattern[0]}"),
        };
        return (float)value;
    }

    public static void SetSettings(Scene scene, MapTileCase tile)
    {
        RegionSettings settings = scene.RegionInfo.RegionSettings;
        settings.WaterHeight = tile.Water;
        settings.Elevation1SW = tile.Start[0];
        settings.Elevation1NW = tile.Start[1];
        settings.Elevation1SE = tile.Start[2];
        settings.Elevation1NE = tile.Start[3];
        settings.Elevation2SW = tile.Range[0];
        settings.Elevation2NW = tile.Range[1];
        settings.Elevation2SE = tile.Range[2];
        settings.Elevation2NE = tile.Range[3];
        settings.TerrainTexture1 = tile.Textures[0];
        settings.TerrainTexture2 = tile.Textures[1];
        settings.TerrainTexture3 = tile.Textures[2];
        settings.TerrainTexture4 = tile.Textures[3];
    }

    public static void Store(Scene scene, UUID id, byte[] data)
    {
        var asset = new AssetBase(id, $"terrain-{id}", 0, UUID.Zero.ToString());
        asset.Data = data;
        string stored = scene.AssetService.Store(asset);
        if (stored != id.ToString())
            throw new InvalidOperationException($"Store answered {stored} for {id}");
        if (scene.AssetService.Get(id.ToString())?.Data == null)
            throw new InvalidOperationException($"{id} did not come back");
    }

    /// The SHA-256 of the heightmap as `float` bytes, Y outer and X inner, which
    /// is the order `Heightmap::cells` keeps.
    public static string HeightmapDigest(ITerrainChannel heightmap)
    {
        var bytes = new byte[heightmap.Width * heightmap.Height * 4];
        int index = 0;
        for (int y = 0; y < heightmap.Height; y++)
            for (int x = 0; x < heightmap.Width; x++)
            {
                BitConverter.GetBytes(heightmap[x, y]).CopyTo(bytes, index);
                index += 4;
            }
        return Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant();
    }

    /// The SHA-256 of the bitmap in logical RGBA order, row major from the top
    /// left. Reading a pixel at a time keeps the digest independent of the
    /// colour type Skia chose.
    public static string BitmapDigest(SKBitmap bitmap)
    {
        var bytes = new byte[bitmap.Width * bitmap.Height * 4];
        int index = 0;
        for (int y = 0; y < bitmap.Height; y++)
            for (int x = 0; x < bitmap.Width; x++)
            {
                SKColor colour = bitmap.GetPixel(x, y);
                bytes[index++] = colour.Red;
                bytes[index++] = colour.Green;
                bytes[index++] = colour.Blue;
                bytes[index++] = colour.Alpha;
            }
        return Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant();
    }

    public static Dictionary<UUID, byte[]> ReadTextures(string path)
    {
        var textures = new Dictionary<UUID, byte[]>();
        foreach (string line in File.ReadAllLines(path))
        {
            if (line.StartsWith('#') || line.Trim().Length == 0)
                continue;
            string[] fields = line.Split(' ');
            if (fields.Length != 3)
                throw new InvalidOperationException($"line has {fields.Length} fields");
            UUID id = new UUID(fields[0]);
            byte[] data = Convert.FromHexString(fields[2]);
            string digest = Convert.ToHexString(SHA256.HashData(data)).ToLowerInvariant();
            if (digest != fields[1])
                throw new InvalidOperationException($"{id} does not match its digest");
            textures.Add(id, data);
        }
        if (textures.Count == 0)
            throw new InvalidOperationException("no textures");
        return textures;
    }

    public static string Number(double value) =>
        value.ToString("R", CultureInfo.InvariantCulture);

    static double Parse(string text) => double.Parse(text, CultureInfo.InvariantCulture);

    static int ToInt(string text) => int.Parse(text, CultureInfo.InvariantCulture);
}