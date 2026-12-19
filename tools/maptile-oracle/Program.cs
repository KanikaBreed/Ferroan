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
using OpenSim.Framework.Servers;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.CoreModules.ServiceConnectorsOut.Asset;
using OpenSim.Region.CoreModules.World.Land;
using OpenSim.Region.CoreModules.World.LegacyMap;
using OpenSim.Region.CoreModules.World.Terrain;
using OpenSim.Region.CoreModules.World.WorldMap;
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

    Oracle.SetHeightmap(scene, tile.Width, tile.Height, tile.Pattern);
    Oracle.SetSettings(scene, tile.Water, tile.Start, tile.Range, tile.Textures);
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

// P5.57a, Q673: the prim pass. Each case builds a fresh scene, adds its prims
// as real SceneObjectGroup parts, reads back the values DrawObjectVolume sees
// and records them with the pre-encode bitmap's pixels. The comparison against
// Ferroan is the section 5 item 1 tolerance - every channel within 2 - because
// the two rasterizers' antialiasing is not bit-identical; the terrain half of
// each bitmap is the Q672 renderer's and matches exactly, as cases.txt proves.
var primLines = new StringBuilder();
primLines.Append("pin ").Append(revision).Append('\n');
int primColourType = -1;
int primAlphaType = -1;
int uuidTail = 1;

int primSceneIndex = 0;
foreach (Oracle.PrimCase tile in Oracle.PrimCases())
{
    // A fresh scene per case: the pass draws whatever entities the scene
    // holds, so a case must not inherit the last one's prims. Each scene
    // registers with the grid service, which refuses a region overlapping
    // one already registered and a second region under one name
    // (GridService.cs 236-268), so every case carries its own name and
    // sits one grid square east of the terrain loop's scene and of the
    // cases before it. The name and location are inert for the bitmap:
    // the pass reads the heightmap and the region's sizes, and all of
    // those are scene-local.
    Scene primScene = helpers.SetupScene(
        $"maptile-prim-{primSceneIndex}", UUID.Random(), 1001u + (uint)primSceneIndex, 1000);
    primSceneIndex++;
    SceneHelpers.SetupSceneModules(primScene, new TerrainModule());

    Oracle.SetHeightmap(primScene, tile.Width, tile.Height, tile.Pattern);
    Oracle.SetSettings(primScene, tile.Water, tile.Start, tile.Range, tile.Textures);
    foreach (UUID id in tile.Textures)
    {
        if (textures.TryGetValue(id, out byte[] data))
            Oracle.Store(primScene, id, data);
    }

    var records = new List<Oracle.PrimRecord>();
    uint localIdTail = 0;
    foreach (Oracle.PrimSpec spec in tile.Prims)
        records.Add(Oracle.AddPrim(primScene, spec, uuidTail++, ++localIdTail));

    IConfigSource config = new IniConfigSource();
    config.AddConfig("Map");
    config.Configs["Map"].Set("MapImageModule", "MapImageModule");
    config.Configs["Map"].Set("TextureOnMapTile", tile.Textured ? "true" : "false");
    config.Configs["Map"].Set("MapColorWater", tile.Colours[0]);
    for (int index = 0; index < 4; index++)
        config.Configs["Map"].Set($"MapColor{index + 1}", tile.Colours[index + 1]);

    var module = new MapImageModule();
    module.Initialise(config);
    module.AddRegion(primScene);

    SKBitmap bitmap = module.CreateMapTile();
    if (bitmap == null)
    {
        Console.Error.WriteLine($"case {tile.Name}: CreateMapTile returned null");
        return 1;
    }

    if (primColourType < 0)
    {
        primColourType = (int)bitmap.ColorType;
        primAlphaType = (int)bitmap.AlphaType;
        if (bitmap.RowBytes != bitmap.Width * 4)
        {
            Console.Error.WriteLine($"case {tile.Name}: row bytes {bitmap.RowBytes}");
            return 1;
        }
    }

    string heightmap = Oracle.HeightmapDigest(primScene.Heightmap);
    string pixels = Oracle.BitmapPixels(bitmap);
    bitmap.Dispose();

    RegionSettings settings = primScene.RegionInfo.RegionSettings;
    primLines.Append("case ")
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
        .Append(tile.Pattern).Append(' ')
        .Append(primScene.RegionInfo.RegionSizeX).Append(' ')
        .Append(primScene.RegionInfo.RegionSizeY).Append(' ')
        .Append(records.Count).Append(' ');
    foreach (Oracle.PrimRecord record in records)
    {
        primLines.Append(record.LocalId).Append(';')
            .Append(Oracle.NumberF(record.Position.X)).Append(';')
            .Append(Oracle.NumberF(record.Position.Y)).Append(';')
            .Append(Oracle.NumberF(record.Position.Z)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.X)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.Y)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.Z)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.W)).Append(';')
            .Append(Oracle.NumberF(record.Scale.X)).Append(';')
            .Append(Oracle.NumberF(record.Scale.Y)).Append(';')
            .Append(Oracle.NumberF(record.Scale.Z)).Append(';')
            .Append(record.PCode).Append(';');
        if (record.Texture is OpenMetaverse.Color4 texture)
            primLines.Append(Oracle.NumberF(texture.R)).Append(',')
                .Append(Oracle.NumberF(texture.G)).Append(',')
                .Append(Oracle.NumberF(texture.B)).Append(',')
                .Append(Oracle.NumberF(texture.A));
        else
            primLines.Append("none");
        primLines.Append(' ');
    }
    primLines.Append(pixels).Append('\n');
}

// The rotation the prim pass transcribes, measured against the shipped
// assembly the operator comes from: every draw compares `vector * quaternion`
// over UtopiaSkye.OpenMetaverse 1.2.9 with the exact form
// crates/ferroan-modules/src/prim_pass.rs reproduces, products and
// association alike. The seed and the draw order are fixed, so verify re-runs
// the same 200,000 draws, and one bit mismatch fails the run before any file
// is written. The samples are the shipped operator's own answers for every
// 3125th draw — 64 of them, the even draws on normalized quaternions and the
// odd on raw ones — and the Rust test compares `rotate` against those bits.
var rotRnd = new Random(99);
var rotSamples = new StringBuilder();
int rotMismatches = 0;
for (int i = 0; i < 200_000; i++)
{
    var q = new Quaternion(
        (float)(rotRnd.NextDouble() * 2 - 1),
        (float)(rotRnd.NextDouble() * 2 - 1),
        (float)(rotRnd.NextDouble() * 2 - 1),
        (float)(rotRnd.NextDouble() * 2 - 1));
    bool normalized = i % 2 == 0;
    if (normalized)
        q.Normalize();
    var v = new Vector3(
        (float)(rotRnd.NextDouble() * 4 - 2),
        (float)(rotRnd.NextDouble() * 4 - 2),
        (float)(rotRnd.NextDouble() * 4 - 2));
    Vector3 shipped = v * q;
    Vector3 form = Oracle.OmvForm(v, q);
    if (Oracle.SingleBits(shipped.X) != Oracle.SingleBits(form.X)
        || Oracle.SingleBits(shipped.Y) != Oracle.SingleBits(form.Y)
        || Oracle.SingleBits(shipped.Z) != Oracle.SingleBits(form.Z))
    {
        rotMismatches++;
        if (rotMismatches <= 3)
            Console.Error.WriteLine(
                $"rotation mismatch v=({v.X:R},{v.Y:R},{v.Z:R}) q=({q.X:R},{q.Y:R},{q.Z:R},{q.W:R}) "
                + $"shipped=({shipped.X:R},{shipped.Y:R},{shipped.Z:R}) form=({form.X:R},{form.Y:R},{form.Z:R})");
    }
    if (i % 3125 == 0)
    {
        rotSamples
            .Append("sample ").Append(i / 3125).Append(normalized ? " n " : " r ")
            .Append(Oracle.NumberF(v.X)).Append(' ').Append(Oracle.NumberF(v.Y)).Append(' ')
            .Append(Oracle.NumberF(v.Z)).Append(' ')
            .Append(Oracle.NumberF(q.X)).Append(' ').Append(Oracle.NumberF(q.Y)).Append(' ')
            .Append(Oracle.NumberF(q.Z)).Append(' ').Append(Oracle.NumberF(q.W)).Append(' ')
            .Append(Oracle.NumberF(shipped.X)).Append(' ').Append(Oracle.NumberF(shipped.Y)).Append(' ')
            .Append(Oracle.NumberF(shipped.Z)).Append('\n');
    }
}
if (rotMismatches != 0)
{
    Console.Error.WriteLine($"rotation: {rotMismatches} mismatches over 200000 draws");
    return 1;
}
var rotLines = new StringBuilder();
rotLines.Append("pin ").Append(revision).Append('\n');
rotLines.Append("sweep seed 99 draws 200000 mismatches 0\n");
rotLines.Append(rotSamples);

// Q674, P5.58: the terrain and parcel map assets. Each case builds a fresh
// scene, registers the real legacy generator behind a capturing proxy and the
// pinned WorldMapModule, and calls the module's public GenerateMaptile() —
// the deletes at 1562-1575, the scale at 1585-1604, the two JPEG encodes at
// 1786-1800, the two stores at 1626 and 1655 and the settings row at
// 1628-1629 and 1657-1658 — end to end. What is recorded is what the pin
// stored and what the row carries after: the pre-encode bitmap's digest or
// pixels, the two JPEGs' bytes, the stored assets' metadata, and the old ids'
// deletion. The asset ids are UUID.Random() per run (1610, 1642), so the
// recording carries the scene's region id, which names the assets, and whether
// each settings id was set, not the ids themselves. The three ids the
// recording does carry — the region id and the two previous ones — are derived
// from the case index, not drawn per run: verify byte-compares the recording,
// and random ids would answer a different digest on every regeneration.
var assetLines = new StringBuilder();
assetLines.Append("pin ").Append(revision).Append('\n');
assetLines.Append("asset-type ").Append((sbyte)AssetType.Texture).Append('\n');
assetLines.Append("maptile-flag ").Append((int)AssetFlags.Maptile).Append('\n');
assetLines.Append("land-unit ").Append(Constants.LandUnit).Append('\n');
assetLines.Append("region-size ").Append(Constants.RegionSize).Append('\n');
// The sale bit the overlay's scan tests at 1723, recorded as the fifth
// constant the Rust test compares against `map_assets::PARCEL_FOR_SALE`. The
// sale case's `SaleLandChannel` proxy below sets it through the enum and the
// test's own channel answers the bit it names, so without this line a Rust
// constant that drifted from the pin's would still paint the recorded rect
// and verify.
assetLines.Append("for-sale-flag ").Append((int)ParcelFlags.ForSale).Append('\n');
// One asset cache for the whole section. The harness's connector resolves its
// cache in RegionLoaded, which SceneHelpers fires (178) before the scene's
// module interfaces exist (SetModuleInterfaces is at 201), so m_Cache stays
// null: a Local asset is stored nowhere and the mock storage provider confirms
// no delete. WireAssetCache below restores the production order before the
// section's first store.
Oracle.RecordingAssetCache assetCache = new Oracle.RecordingAssetCache();
int assetSceneIndex = 0;
foreach (Oracle.AssetCase tile in Oracle.AssetCases())
{
    // One grid square east of the prim cases' (1001-1011), so a scene's
    // registration cannot meet one already registered (GridService.cs
    // 236-268), and the 512 case's two squares are clear of them too. The
    // region id is recorded — both stored assets carry it as their name and
    // creator (1614-1616, 1646-1648) — so it is derived from the case index,
    // region under `d`; the index is the case's own at every recorded id
    // below and steps at the end of the loop.
    Scene assetScene = helpers.SetupScene(
        $"maptile-asset-{assetSceneIndex}",
        new UUID($"00000000-0000-4000-8000-0000000d{assetSceneIndex:0000}"),
        1100u + (uint)assetSceneIndex, 1000);
    SceneHelpers.SetupSceneModules(assetScene, new TerrainModule());

    // Before the first store of the case: with no cache wired, Store() returns
    // a Local asset's id without storing it (LocalAssetServiceConnector.cs
    // 312-320) and the local case's assets read back nothing, and the delete
    // below leaves no trace the storage provider confirms (MockAssetDataPlugin.cs
    // 63-66).
    Oracle.WireAssetCache(assetScene, assetCache);

    // 1585-1587 reads RegionInfo's two uints before any cast; they are public
    // fields, so the case sets the sizes the scale test sees.
    assetScene.RegionInfo.RegionSizeX = (uint)tile.RegionX;
    assetScene.RegionInfo.RegionSizeY = (uint)tile.RegionY;

    Oracle.SetHeightmap(assetScene, tile.Width, tile.Height, tile.Pattern);
    Oracle.SetSettings(assetScene, tile.Water, tile.Start, tile.Range, tile.Textures);
    foreach (UUID id in tile.Textures)
    {
        if (textures.TryGetValue(id, out byte[] data))
            Oracle.Store(assetScene, id, data);
    }

    var records = new List<Oracle.PrimRecord>();
    int assetUuidTail = 1;
    uint localIdTail = 0;
    foreach (Oracle.PrimSpec spec in tile.Prims)
        records.Add(Oracle.AddPrim(assetScene, spec, assetUuidTail++, ++localIdTail));

    // The previous assets the row carries (1562, 1570): stored so the delete
    // has something to delete and the recording can confirm the id is gone.
    // The recording carries both ids, so like the region id they are derived
    // from the case index — terrain under `e`, parcel under `f` — and not
    // drawn per run.
    UUID oldTerrain = UUID.Zero;
    UUID oldParcel = UUID.Zero;
    if (tile.OldTerrain)
    {
        oldTerrain = new UUID($"00000000-0000-4000-8000-0000000e{assetSceneIndex:0000}");
        Oracle.StoreOld(assetScene, oldTerrain);
    }
    if (tile.OldParcel)
    {
        oldParcel = new UUID($"00000000-0000-4000-8000-0000000f{assetSceneIndex:0000}");
        Oracle.StoreOld(assetScene, oldParcel);
    }
    assetScene.RegionInfo.RegionSettings.TerrainImageID = oldTerrain;
    assetScene.RegionInfo.RegionSettings.ParcelImageID = oldParcel;

    // The overlay's scan reads the scene's LandChannel (1722). The test channel
    // answers "NO LAND" at every cell, so a sale case swaps in a proxy that
    // answers a for-sale parcel at the case's cells. The swap is after the
    // prims: AddNewSceneObject runs against the test channel, and only
    // GenerateOverlay reads the land during the generation.
    if (tile.SaleCells.Length > 0)
        assetScene.LandChannel = Oracle.SaleLandChannel(assetScene, tile.SaleCells);

    IConfigSource config = new IniConfigSource();
    config.AddConfig("Map");
    config.Configs["Map"].Set("MapImageModule", "MapImageModule");
    config.Configs["Map"].Set("WorldMapModule", "WorldMap");
    config.Configs["Map"].Set("TextureOnMapTile", tile.Textured ? "true" : "false");
    config.Configs["Map"].Set("MapColorWater", tile.Colours[0]);
    for (int index = 0; index < 4; index++)
        config.Configs["Map"].Set($"MapColor{index + 1}", tile.Colours[index + 1]);
    config.Configs["Map"].Set("LocalV1MapAssets", tile.Local ? "true" : "false");

    var generator = new MapImageModule();
    var capture = new Oracle.CapturingGenerator(generator);
    var map = new WorldMapModule();
    // RegionLoaded (205) requests the generator through the scene's module
    // interfaces, and SetupSceneModules fires it before SetModuleInterfaces,
    // so the capturing proxy is registered here first — as the pin's own
    // WorldMap test registers its stub generator.
    assetScene.RegisterModuleInterface((IMapImageGenerator)capture);

    // AddRegion's AddHandlers (192-196) registers the map page on the default
    // HTTP server; the pin's own test adds one for the same reason.
    const uint Port = 19438;
    bool added = MainServer.Instance.DefaultServer is null;
    if (added)
        MainServer.Instance.AddHttpServer(new BaseHttpServer(Port));
    try
    {
        SceneHelpers.SetupSceneModules(assetScene, config, generator, map);
        map.GenerateMaptile();
    }
    finally
    {
        if (added)
            MainServer.Instance.RemoveHttpServer(Port);
    }

    RegionSettings settings = assetScene.RegionInfo.RegionSettings;
    string regionId = assetScene.RegionInfo.RegionID.ToString();

    // The old ids' deletion (1564, 1572): a deleted id answers null from the
    // scene's asset service. The connector expires the id in its cache, and
    // the cache answers a miss with null, so the null is the delete's; the
    // storage provider behind it removes nothing (MockAssetDataPlugin.cs
    // 63-66) and confirms no delete either way. An id the case did not set is
    // trivially gone.
    bool oldTerrainDeleted =
        oldTerrain == UUID.Zero || assetScene.AssetService.Get(oldTerrain.ToString()) == null;
    bool oldParcelDeleted =
        oldParcel == UUID.Zero || assetScene.AssetService.Get(oldParcel.ToString()) == null;

    // The row carries the new ids (1628-1629, 1657-1658), and each reads back
    // as an asset the pin stored.
    bool terrainIdSet = settings.TerrainImageID != UUID.Zero;
    bool parcelIdSet = settings.ParcelImageID != UUID.Zero;
    AssetBase terrainAsset = terrainIdSet
        ? assetScene.AssetService.Get(settings.TerrainImageID.ToString())
        : null;
    AssetBase parcelAsset = parcelIdSet
        ? assetScene.AssetService.Get(settings.ParcelImageID.ToString())
        : null;
    if (terrainIdSet && terrainAsset == null)
    {
        Console.Error.WriteLine(
            $"case {tile.Name}: TerrainImageID {settings.TerrainImageID} reads back nothing");
        return 1;
    }
    if (parcelIdSet && parcelAsset == null)
    {
        Console.Error.WriteLine(
            $"case {tile.Name}: ParcelImageID {settings.ParcelImageID} reads back nothing");
        return 1;
    }
    if (capture.CapturedDigest == null)
    {
        Console.Error.WriteLine($"case {tile.Name}: CreateMapTile answered no bitmap");
        return 1;
    }

    // The pre-encode bitmap: the digest for a case with no prims — the terrain
    // half is the Q672 renderer's exact output, as cases.txt proves — and the
    // pixels for a case with one, because the two rasterizers' antialiasing is
    // not bit-identical and the comparison is within 2 per channel.
    string bitmapKind = tile.Prims.Length == 0 ? "digest" : "pixels";
    string bitmapData = tile.Prims.Length == 0 ? capture.CapturedDigest : capture.CapturedPixels;

    assetLines.Append("case ")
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
        .Append(Oracle.HeightmapDigest(assetScene.Heightmap)).Append(' ')
        .Append(tile.Pattern).Append(' ')
        .Append(tile.RegionX).Append(' ').Append(tile.RegionY).Append(' ')
        .Append(tile.Local ? "true" : "false").Append(' ')
        .Append(oldTerrain).Append(' ')
        .Append(oldParcel).Append(' ')
        .Append(tile.SaleCells.Length == 0
            ? "-"
            : string.Join(";", tile.SaleCells.Select(cell => $"{cell.X},{cell.Y}")))
        .Append(' ')
        .Append(records.Count).Append(' ');
    foreach (Oracle.PrimRecord record in records)
    {
        assetLines.Append(record.LocalId).Append(';')
            .Append(Oracle.NumberF(record.Position.X)).Append(';')
            .Append(Oracle.NumberF(record.Position.Y)).Append(';')
            .Append(Oracle.NumberF(record.Position.Z)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.X)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.Y)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.Z)).Append(';')
            .Append(Oracle.NumberF(record.Rotation.W)).Append(';')
            .Append(Oracle.NumberF(record.Scale.X)).Append(';')
            .Append(Oracle.NumberF(record.Scale.Y)).Append(';')
            .Append(Oracle.NumberF(record.Scale.Z)).Append(';')
            .Append(record.PCode).Append(';');
        if (record.Texture is OpenMetaverse.Color4 texture)
            assetLines.Append(Oracle.NumberF(texture.R)).Append(',')
                .Append(Oracle.NumberF(texture.G)).Append(',')
                .Append(Oracle.NumberF(texture.B)).Append(',')
                .Append(Oracle.NumberF(texture.A));
        else
            assetLines.Append("none");
        assetLines.Append(' ');
    }
    assetLines.Append(regionId).Append(' ')
        .Append(assetScene.RegionInfo.RegionName).Append(' ')
        .Append(bitmapKind).Append(' ')
        .Append(bitmapData).Append(' ');
    Oracle.AppendAsset(assetLines, terrainAsset);
    Oracle.AppendAsset(assetLines, parcelAsset);
    assetLines.Append(terrainIdSet ? "true" : "false").Append(' ')
        .Append(parcelIdSet ? "true" : "false").Append(' ')
        .Append(oldTerrainDeleted ? "true" : "false").Append(' ')
        .Append(oldParcelDeleted ? "true" : "false").Append('\n');
    assetSceneIndex++;
}

lines.Insert(lines.ToString().IndexOf('\n') + 1,
    $"layout colour-type {colourType} alpha-type {alphaType}\n");
primLines.Insert(primLines.ToString().IndexOf('\n') + 1,
    $"layout colour-type {primColourType} alpha-type {primAlphaType}\n");

byte[] encoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(lines.ToString());
string digest = Convert.ToHexString(SHA256.HashData(encoded)).ToLowerInvariant();
byte[] primEncoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(primLines.ToString());
string primDigest = Convert.ToHexString(SHA256.HashData(primEncoded)).ToLowerInvariant();
byte[] rotEncoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(rotLines.ToString());
string rotDigest = Convert.ToHexString(SHA256.HashData(rotEncoded)).ToLowerInvariant();
byte[] assetEncoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(assetLines.ToString());
string assetDigest = Convert.ToHexString(SHA256.HashData(assetEncoded)).ToLowerInvariant();
Directory.CreateDirectory(directory);
string casesPath = Path.Combine(directory, "cases.txt");
string digestPath = Path.Combine(directory, "digest.txt");
string primCasesPath = Path.Combine(directory, "prims.txt");
string primDigestPath = Path.Combine(directory, "prims-digest.txt");
string rotProbePath = Path.Combine(directory, "rotprobe.txt");
string rotProbeDigestPath = Path.Combine(directory, "rotprobe-digest.txt");
string assetCasesPath = Path.Combine(directory, "assets.txt");
string assetDigestPath = Path.Combine(directory, "assets-digest.txt");

if (action == "verify")
{
    if (!File.Exists(casesPath) || !File.Exists(digestPath)
        || !File.Exists(primCasesPath) || !File.Exists(primDigestPath)
        || !File.Exists(rotProbePath) || !File.Exists(rotProbeDigestPath)
        || !File.Exists(assetCasesPath) || !File.Exists(assetDigestPath))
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
    byte[] storedPrims = File.ReadAllBytes(primCasesPath);
    string storedPrimDigest = File.ReadAllText(primDigestPath).Trim();
    if (!storedPrims.AsSpan().SequenceEqual(primEncoded) || storedPrimDigest != primDigest)
    {
        Console.Error.WriteLine($"map tile prim fixture differs: {primDigest}");
        return 1;
    }
    byte[] storedRot = File.ReadAllBytes(rotProbePath);
    string storedRotDigest = File.ReadAllText(rotProbeDigestPath).Trim();
    if (!storedRot.AsSpan().SequenceEqual(rotEncoded) || storedRotDigest != rotDigest)
    {
        Console.Error.WriteLine($"map tile rotation fixture differs: {rotDigest}");
        return 1;
    }
    byte[] storedAssets = File.ReadAllBytes(assetCasesPath);
    string storedAssetDigest = File.ReadAllText(assetDigestPath).Trim();
    if (!storedAssets.AsSpan().SequenceEqual(assetEncoded) || storedAssetDigest != assetDigest)
    {
        Console.Error.WriteLine($"map tile asset fixture differs: {assetDigest}");
        return 1;
    }
}
else
{
    File.WriteAllBytes(casesPath, encoded);
    File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
    File.WriteAllBytes(primCasesPath, primEncoded);
    File.WriteAllText(primDigestPath, primDigest + "\n", new UTF8Encoding(false));
    File.WriteAllBytes(rotProbePath, rotEncoded);
    File.WriteAllText(rotProbeDigestPath, rotDigest + "\n", new UTF8Encoding(false));
    File.WriteAllBytes(assetCasesPath, assetEncoded);
    File.WriteAllText(assetDigestPath, assetDigest + "\n", new UTF8Encoding(false));
}

Console.WriteLine($"map tile: {colourType} {alphaType} {digest}");
Console.WriteLine($"map tile prims: {primColourType} {primAlphaType} {primDigest}");
Console.WriteLine($"map tile rotprobe: {rotDigest}");
Console.WriteLine($"map tile assets: {assetDigest}");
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

        /// `flat:<v>`, `ramp:<base>:<dx>:<dy>`,
        /// `block:<base>:<raised>:<x0>:<x1>:<y0>:<y1>`,
        /// `checker:<period>:<lo>:<hi>` or `cells:<v0>:<v1>:...`. The block's
        /// four bounds are two `x` fields and then two `y` fields, as
        /// `HeightAt` reads them, and the checker alternates its two levels by
        /// the parity of the cell's block of `period` cells.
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

    public static void SetHeightmap(Scene scene, int width, int height, string pattern)
    {
        var channel = new TerrainChannel(width, height);
        string[] cells = pattern.Split(':');
        for (int x = 0; x < width; x++)
            for (int y = 0; y < height; y++)
                channel[x, y] = HeightAt(cells, width, x, y);
        scene.Heightmap = channel;
    }

    /// One pattern's height at a cell, as a `float`, computed in `double` and
    /// cast once. `crates/ferroan-modules` computes the same five patterns the
    /// same way and records the digest of its own buffer, so the two agree or
    /// the fixture says so.
    public static float HeightAt(string[] pattern, int width, int x, int y)
    {
        // The block's four bounds are read as two `x` fields and then two `y`
        // fields — `block:<base>:<raised>:<x0>:<x1>:<y0>:<y1>` — because that is
        // the order the fields arrive in. `crates/ferroan-modules/tests/map_tile_oracle.rs`
        // rebuilds the same five patterns and its heightmap digest is checked
        // against this side's, so the two readings have to agree.
        //
        // `cells:<v0>:<v1>:...` names every cell of the map in the order
        // `Terrain::cells` keeps them, `y * width + x`, so the list is read the
        // same way on both sides and a transposed reading changes the heightmap
        // digest rather than passing.
        //
        // `checker:<period>:<lo>:<hi>` alternates the two levels by the parity
        // of the cell's block of `period` cells, `(x / period + y / period) % 2`,
        // the integer division both sides carry.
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
            "checker" => (x / ToInt(pattern[1]) + y / ToInt(pattern[1])) % 2 == 0
                             ? Parse(pattern[2])
                             : Parse(pattern[3]),
            _ => throw new InvalidOperationException($"unknown pattern {pattern[0]}"),
        };
        return (float)value;
    }

    public static void SetSettings(
        Scene scene,
        double water,
        double[] start,
        double[] range,
        UUID[] textures)
    {
        RegionSettings settings = scene.RegionInfo.RegionSettings;
        settings.WaterHeight = water;
        settings.Elevation1SW = start[0];
        settings.Elevation1NW = start[1];
        settings.Elevation1SE = start[2];
        settings.Elevation1NE = start[3];
        settings.Elevation2SW = range[0];
        settings.Elevation2NW = range[1];
        settings.Elevation2SE = range[2];
        settings.Elevation2NE = range[3];
        settings.TerrainTexture1 = textures[0];
        settings.TerrainTexture2 = textures[1];
        settings.TerrainTexture3 = textures[2];
        settings.TerrainTexture4 = textures[3];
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

    /// The bitmap's pixels in logical RGBA order, row major from the top left,
    /// as base64. Q673's prim cases compare every channel within 2 against
    /// Ferroan's own bitmap, so the recording carries the pixels and not only
    /// their digest.
    public static string BitmapPixels(SKBitmap bitmap)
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
        return Convert.ToBase64String(bytes);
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

    /// A `float` in the shortest form that round-trips, so the Rust side's
    /// `parse::<f32>()` answers the same bits.
    public static string NumberF(float value) =>
        value.ToString("R", CultureInfo.InvariantCulture);

    /// The exact form of OpenMetaverse's `Vector3.operator *(Vector3,
    /// Quaternion)` (`OpenMetaverse.Types/Vector3.cs` 1557–1582 at the
    /// libopenmetaverse pin), with the operator's own intermediate products
    /// and association — the same form `crates/ferroan-modules/src/prim_pass.rs`'s
    /// `rotate` reproduces in Rust. The sweep compares it against the shipped
    /// operator bit for bit over 200,000 fixed-seed draws.
    public static Vector3 OmvForm(Vector3 vec, Quaternion rot)
    {
        float x2 = rot.X + rot.X;
        float y2 = rot.Y + rot.Y;
        float z2 = rot.Z + rot.Z;
        float wx2 = rot.W * x2;
        float wy2 = rot.W * y2;
        float wz2 = rot.W * z2;
        float xx2 = rot.X * x2;
        float xy2 = rot.X * y2;
        float xz2 = rot.X * z2;
        float yy2 = rot.Y * y2;
        float yz2 = rot.Y * z2;
        float zz2 = rot.Z * z2;
        float vX = vec.X, vY = vec.Y, vZ = vec.Z;
        return new Vector3(
            vX * (1.0f - yy2 - zz2) + vY * (xy2 - wz2) + vZ * (xz2 + wy2),
            vX * (xy2 + wz2) + vY * (1.0f - xx2 - zz2) + vZ * (yz2 - wx2),
            vX * (xz2 - wy2) + vY * (yz2 + wx2) + vZ * (1.0f - xx2 - yy2));
    }

    /// A `float` as its bits, so the sweep compares answers by value and not
    /// by rounding.
    public static uint SingleBits(float value) => BitConverter.SingleToUInt32Bits(value);

    static double Parse(string text) => double.Parse(text, CultureInfo.InvariantCulture);

    static int ToInt(string text) => int.Parse(text, CultureInfo.InvariantCulture);

    /// One prim case: the terrain fields of a `MapTileCase` plus the prims the
    /// scene holds.
    public sealed class PrimCase
    {
        public string Name = "";
        public bool Textured;
        public int Width = 16;
        public int Height = 16;

        /// The same pattern kinds as `MapTileCase.Pattern`.
        public string Pattern = "flat:20";
        public double Water = 10;

        /// Elevation1 and Elevation2 in wire order SW, NW, SE, NE.
        public double[] Start = { 10, 10, 10, 10 };
        public double[] Range = { 60, 60, 60, 60 };
        public UUID[] Textures = { UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero };

        /// `MapColorWater`, then `MapColor1` to `MapColor4`.
        public string[] Colours = { "#1D475F", "#A58976", "#455931", "#A29A8D", "#C8C8C8" };
        public PrimSpec[] Prims = Array.Empty<PrimSpec>();
    }

    /// One prim's intended inputs. `AddPrim` writes them into a real part and
    /// reads back what `DrawObjectVolume` will see; the read-back, not these,
    /// is what the fixture records.
    public sealed class PrimSpec
    {
        public Vector3 Position;
        public Quaternion Rotation = Quaternion.Identity;
        public Vector3 Scale = new Vector3(2, 2, 2);

        /// `PCodeEnum.Primitive`, 9: any pcode but Tree (255), NewTree (111)
        /// and Grass (95) is drawn.
        public byte PCode = 9;

        /// The default texture's RGBA, or null for a part whose texture entry
        /// has no default face, which `MapImageModule.cs` 330-333 skips. The
        /// literals carry their `f` suffixes on purpose: the shipped
        /// `UtopiaSkye.OpenMetaverse` 1.2.9 `Color4` has both a
        /// `(byte, byte, byte, byte)` and a `(float, float, float, float)`
        /// constructor, and C#'s implicit constant conversion binds an int
        /// literal to the byte one, so `new Color4(1, 1, 1, 1)` is 1/255 per
        /// channel and not white.
        public Color4? Texture = new Color4(1f, 1f, 1f, 1f);
    }

    /// What `DrawObjectVolume` reads from one part after the scene holds it.
    public sealed class PrimRecord
    {
        /// The per-case sequential stand-in for the id the scene allocated;
        /// see `AddPrim`.
        public uint LocalId;
        public Vector3 Position;
        public Quaternion Rotation;
        public Vector3 Scale;
        public byte PCode;
        public Color4? Texture;
    }

    public static IEnumerable<PrimCase> PrimCases()
    {
        // The base terrain for most cases is a flat 20 m map with water at 10:
        // every cell is land, painted (20, 100, 20) by the shaded renderer, so
        // a prim's dot is visible against it and the terrain half of each
        // bitmap is the Q672 renderer's exact output.
        yield return new PrimCase
        {
            // A 2 m cube south of centre with a white texture: the dot is
            // black, the inverse of white, and the Y flip about width - 1 puts
            // it at rows 10 and 11, not 3 and 4. A port that dropped the flip
            // answers a different bitmap; this case is square, so one flipped
            // about the height answers the same one - prim-flip-16x32 below is
            // the case that tells the two apart.
            Name = "prim-box-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(8, 4, 25) },
            },
        };
        yield return new PrimCase
        {
            // A mid-tone texture inverts channel by channel: 0.5, 0.25 and
            // 0.75 give 128, 192 and 64 after the byte round trip.
            Name = "prim-inverse-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec
                {
                    Position = new Vector3(8, 8, 25),
                    Texture = new Color4(0.5f, 0.25f, 0.75f, 1f),
                },
            },
        };
        yield return new PrimCase
        {
            // A black texture inverts to white, which 341-343 reads as "keep
            // the default grey": the dot is (128, 128, 128), not white.
            Name = "prim-grey-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(8, 8, 25), Texture = new Color4(0f, 0f, 0f, 1f) },
            },
        };
        yield return new PrimCase
        {
            // A 2x4x2 box rotated 90 degrees about Z: the footprint swaps from
            // two columns by four rows to four columns by two, so the rotation
            // is visible in the bitmap, and every projected edge lands on an
            // integer pixel boundary, which keeps the case free of the
            // antialiased pixels where the two rasterizers' coverage models
            // part ways (docs/found/Q673.md measures them).
            Name = "prim-rotate-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec
                {
                    Position = new Vector3(8, 8, 25),
                    Rotation = new Quaternion(0, 0, 0.70710678f, 0.70710678f),
                    Scale = new Vector3(2, 4, 2),
                },
            },
        };
        yield return new PrimCase
        {
            // The same cube tilted 30 degrees about X: the projection ignores
            // Z, so the top, bottom and both Y faces project to four
            // overlapping axis-aligned bands at fractional rows. The bands
            // double and triple up, the fringe rows are antialiased at
            // horizontal edges, and both rasterizers render those edges the
            // same way, within 1 per channel.
            Name = "prim-tilt-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec
                {
                    Position = new Vector3(8, 8, 25),
                    Rotation = new Quaternion(0.258819f, 0, 0, 0.9659258f),
                },
            },
        };
        yield return new PrimCase
        {
            // Two cubes at the same place, Z 25 and Z 30. The sort is
            // ascending, so the higher one paints last and the block is its
            // grey; a port that sorted the other way answers black.
            Name = "prim-zsort-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(8, 8, 25) },
                new PrimSpec
                {
                    Position = new Vector3(8, 8, 30),
                    Texture = new Color4(0.5f, 0.5f, 0.5f, 1f),
                },
            },
        };
        yield return new PrimCase
        {
            // One drawn cube among seven the pin skips: a tree, a NewTree, a
            // grass, a part whose every side is 1 m, one with no default
            // texture, one 280 m above the terrain, and one whose bounding box
            // starts at X = -1. Only the cube at (8, 8) paints. The three pcode
            // parts pin Tree (255), NewTree (111) and Grass (95), PCodeEnum at
            // PrimitiveBaseShape.cs 58-66, against the pin's filter at 325:
            // the port's skip test iterates its own constants, so a wrong
            // value would draw a part the pin skips, and this recording is
            // the only place that can go red.
            Name = "prim-filters-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(8, 8, 25) },
                new PrimSpec { Position = new Vector3(4, 4, 25), PCode = 255 },
                new PrimSpec { Position = new Vector3(8, 12, 25), PCode = 111 },
                new PrimSpec { Position = new Vector3(12, 4, 25), PCode = 95 },
                new PrimSpec { Position = new Vector3(4, 12, 25), Scale = new Vector3(1, 1, 1) },
                new PrimSpec { Position = new Vector3(12, 12, 25), Texture = null },
                new PrimSpec { Position = new Vector3(8, 4, 300) },
                new PrimSpec { Position = new Vector3(0, 12, 25) },
            },
        };
        yield return new PrimCase
        {
            // A part centred at X = -0.25 with a 1 m X side: its bounding box
            // starts at -0.75, which truncates to 0 and passes the edge check,
            // and it would cover a quarter of column 0 — but
            // PositionIsInCurrentRegion refuses X below zero first, as at
            // 3074-3085. A port that dropped that check paints the quarter.
            Name = "prim-outside-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec
                {
                    Position = new Vector3(-0.25f, 8, 25),
                    Scale = new Vector3(1, 2, 1),
                },
            },
        };
        yield return new PrimCase
        {
            // A part at a NaN position: the pin's non-finite check (371-374)
            // skips it, and neither rasterizer paints a NaN polygon.
            Name = "prim-nan-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(float.NaN, 8, 25) },
            },
        };
        yield return new PrimCase
        {
            // The pass over a textured tile: the stock terrain textures are
            // not in the asset service, so the terrain is the config keys'
            // interpolation, and the cube paints over it.
            Name = "prim-textured-16",
            Textured = true,
            Pattern = "flat:20",
            Water = 10,
            Textures = new[]
            {
                RegionSettings.DEFAULT_TERRAIN_TEXTURE_1,
                RegionSettings.DEFAULT_TERRAIN_TEXTURE_2,
                RegionSettings.DEFAULT_TERRAIN_TEXTURE_3,
                RegionSettings.DEFAULT_TERRAIN_TEXTURE_4,
            },
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(8, 8, 25) },
            },
        };
        yield return new PrimCase
        {
            // The one non-square map: every case above is 16 by 16, so
            // hm.Width - 1 and hm.Height - 1 are the same number and no
            // recorded bitmap can tell the pin's flip about the width from a
            // flip about the height. Here they are 15 and 31: a 2 m cube at
            // (8, 4, 25) puts its centre row at 11 under the width flip and at
            // 27 under the height one, and the pin's recording says which it
            // drew. The quirk is the pin's own (633-646) and no production
            // region reaches it - every region the pin serves is square - but
            // the port's Terrain carries a width and a height nothing ties
            // together, so the mirror is pinned here.
            Name = "prim-flip-16x32",
            Width = 16,
            Height = 32,
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(8, 4, 25) },
            },
        };
    }

    /// Builds one part in the scene from a spec and reads back what
    /// `DrawObjectVolume` will see: the world position and rotation, the
    /// shape's scale and pcode, and the default texture's RGBA after the
    /// entry's byte round trip. The recorded local id is the per-case
    /// sequential stand-in the caller passes, not the one the scene
    /// allocated: the scene derives its ids from `Random.Shared`
    /// (`Scene.cs` 870), so an allocated id changes on every run, while the
    /// id is not visible in the bitmap — the pass sorts by Z and needs the
    /// ids only unique — and two runs whose records differed in nothing but
    /// the allocated ids answered byte-identical pixels.
    public static PrimRecord AddPrim(Scene scene, PrimSpec spec, int uuidTail, uint localId)
    {
        var sog = SceneHelpers.CreateSceneObject(1, UUID.Random(), uuidTail);
        SceneObjectPart part = sog.RootPart;
        var shape = PrimitiveBaseShape.CreateBox();
        shape.PCode = spec.PCode;
        shape.Scale = spec.Scale;
        part.Shape = shape;
        if (spec.Texture is Color4 colour)
        {
            var entry = new Primitive.TextureEntry(UUID.Zero);
            entry.DefaultTexture.RGBA = colour;
            part.Shape.Textures = entry;
        }
        else
        {
            // A one-byte texture entry deserialises to an entry with no
            // default face, which 330-333 skips.
            part.Shape.TextureEntry = new byte[1];
        }
        part.GroupPosition = spec.Position;
        part.RotationOffset = spec.Rotation;
        scene.AddNewSceneObject(sog, true);

        Primitive.TextureEntry stored = part.Shape.Textures;
        return new PrimRecord
        {
            LocalId = localId,
            Position = part.GetWorldPosition(),
            Rotation = part.GetWorldRotation(),
            Scale = part.Shape.Scale,
            PCode = part.Shape.PCode,
            Texture = stored?.DefaultTexture?.RGBA,
        };
    }

    /// One asset case (Q674, P5.58): the terrain inputs of a `PrimCase` plus
    /// the region's two sizes, the `LocalV1MapAssets` value, the previous
    /// asset ids the row carries, the for-sale land cells and the prims.
    public sealed class AssetCase
    {
        public string Name = "";
        public bool Textured;
        public int Width = 16;
        public int Height = 16;

        /// The same pattern kinds as `MapTileCase.Pattern`.
        public string Pattern = "flat:20";
        public double Water = 10;

        /// Elevation1 and Elevation2 in wire order SW, NW, SE, NE.
        public double[] Start = { 10, 10, 10, 10 };
        public double[] Range = { 60, 60, 60, 60 };
        public UUID[] Textures = { UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero };

        /// `MapColorWater`, then `MapColor1` to `MapColor4`.
        public string[] Colours = { "#1D475F", "#A58976", "#455931", "#A29A8D", "#C8C8C8" };

        /// `RegionInfo.RegionSizeX` and `RegionSizeY`, the two uints the scale
        /// test at 1585-1587 reads.
        public int RegionX = 256;
        public int RegionY = 256;

        /// `LocalV1MapAssets` (152-153), which both assets' `Local` flag
        /// follows (1618, 1650).
        public bool Local;

        /// The row carries a previous terrain and/or parcel asset (1562, 1570),
        /// stored so the delete has something to delete.
        public bool OldTerrain;
        public bool OldParcel;

        /// The land cells that are for sale, in land units — the cells
        /// `GenerateOverlay`'s scan marks (1722-1723).
        public (int X, int Y)[] SaleCells = Array.Empty<(int, int)>();

        public PrimSpec[] Prims = Array.Empty<PrimSpec>();
    }

    public static IEnumerable<AssetCase> AssetCases()
    {
        yield return new AssetCase
        {
            // The row's first comparison: a terrain-only tile. Flat land above
            // water, no prims, no sale parcel, the default LocalV1MapAssets and
            // no previous asset on the row — one terrain JPEG at quality 100
            // and nothing else.
            Name = "asset-terrain-16",
            Pattern = "flat:20",
            Water = 10,
        };
        yield return new AssetCase
        {
            // The row's second: the stored JPEG includes one visible prim from
            // P5.57a — the same box south of centre prim-box-16 draws, so the
            // dot is the inverse of white at rows 10 and 11 under the pin's Y
            // flip. The terrain half is the Q672 renderer's.
            Name = "asset-prim-16",
            Pattern = "flat:20",
            Water = 10,
            Prims = new[]
            {
                new PrimSpec { Position = new Vector3(8, 4, 25) },
            },
        };
        yield return new AssetCase
        {
            // Previous terrain and parcel assets on the row (1562, 1570): both
            // deleted, the cached tile cleared with the terrain's (1566), and
            // the row carries the two new ids. A port that stored without
            // deleting answers the same two assets and leaves the old ids.
            Name = "asset-replace-16",
            Pattern = "flat:20",
            Water = 10,
            OldTerrain = true,
            OldParcel = true,
        };
        yield return new AssetCase
        {
            // LocalV1MapAssets true: both assets' Local flag follows the key.
            // A port that stored them local-agnostic answers false here and
            // true at asset-terrain-16 only by accident; the two cases together
            // pin the flag to the key.
            Name = "asset-local-16",
            Pattern = "flat:20",
            Water = 10,
            Local = true,
        };
        yield return new AssetCase
        {
            // One for-sale parcel: the overlay is generated, its rect painted
            // at the pin's flipped place — land cell (1, 1) paints at
            // (4, regionSizeY - 8), the bottom — and stored at quality 95
            // beside the terrain. A port that dropped the scan answers no
            // overlay, one that dropped the flip paints at the top, and one
            // that ignored the region's sizes paints the terrain's size. The
            // overlay is the region's 256 by 256 whatever the terrain is.
            Name = "asset-sale-16",
            Pattern = "flat:20",
            Water = 10,
            SaleCells = new[] { (1, 1) },
        };
        yield return new AssetCase
        {
            // A region past the legacy edge (1585-1604): the 512 by 512 bitmap
            // is scaled to 256 by 256 before the quality-100 encode. The scale
            // is exactly 0.5, so the `(int)` casts at 1597-1598 land the edge;
            // the stored JPEG's decoded size is the witness, and the block's
            // edge inside it is diluted past what a wrong kernel moves —
            // bilinear and box kernels over the same window both pass this
            // case's comparison (docs/found/Q674.md), which is what the next
            // case is for.
            Name = "asset-scale-512",
            Width = 512,
            Height = 512,
            Pattern = "block:20:60:128:384:128:384",
            Water = 10,
            RegionX = 512,
            RegionY = 512,
        };
        yield return new AssetCase
        {
            // The resize kernel's own comparison. The block case above cannot
            // witness the kernel: measured on its recording, a bilinear
            // triangle answers a whole-image MAE of 0.1994 against Mitchell's
            // 0.2035 and a box filter 0.3663, all inside the item's 3,
            // because a four-metre step is a small fraction of 65536 pixels.
            // A checkerboard at the block scale puts a boundary inside every
            // destination pixel's resample window, so the kernel's weights
            // decide the decoded colours across the image: measured on this
            // board, a box filter over the same window answers 5.03 against
            // the pin's decode where the committed Mitchell answers 2.21 —
            // the box fails the item's 3 where the block case diluted it past
            // noticing. The period is odd, so at the 0.5 scale every
            // destination column cycles through the board's phases; the
            // levels keep the step at 4 because the shaded renderer's shadow
            // term deepens a band at every step and this crate's resampler
            // diverges from Skia's the more at dense boundaries.
            // docs/found/Q674.md measures the four boards, the bilinear
            // masking and the encoder floor.
            Name = "asset-scale-checker-512",
            Width = 512,
            Height = 512,
            Pattern = "checker:5:40:44",
            Water = 10,
            RegionX = 512,
            RegionY = 512,
        };
    }

    /// Stores a previous map asset the row carries, so the delete at 1564 or
    /// 1572 has something to delete and the recording can confirm the id is
    /// gone afterwards. The bytes are inert: nothing decodes a deleted asset.
    public static void StoreOld(Scene scene, UUID id)
    {
        var asset = new AssetBase(id, "old-map-asset", (sbyte)AssetType.Texture, UUID.Zero.ToString());
        asset.Data = new byte[] { 1, 2, 3, 4 };
        string stored = scene.AssetService.Store(asset);
        if (stored != id.ToString())
            throw new InvalidOperationException($"Store answered {stored} for {id}");
    }

    /// The section's asset cache: an in-memory `IAssetCache` the connector
    /// resolves the way a production region's wiring resolves one, with the two
    /// differences from the harness's `TestsAssetCache` the recording needs.
    /// `Get` answers false for an id it does not hold — `TestsAssetCache.Get`
    /// (107-110) answers true with a null asset, which sends the connector's
    /// `Get` (140-162) through to the service — and `Expire` removes the asset,
    /// so a deleted id answers null from the connector. The harness's service
    /// cannot confirm a delete of its own: `SceneHelpers.StartAssetService`
    /// (214-237) configures the asset service with the `OpenSim.Tests.Common`
    /// storage provider, whose `Delete` removes nothing and answers false
    /// (MockAssetDataPlugin.cs 63-66). Without this cache the local case's
    /// assets — which `Store` caches instead of storing
    /// (LocalAssetServiceConnector.cs 312-320) — are unobservable, and the
    /// delete at 1564 or 1572 leaves no trace the recording can read.
    public sealed class RecordingAssetCache : ISharedRegionModule, IAssetCache
    {
        private readonly Dictionary<string, AssetBase> m_assets = new();

        public string Name => "MapTileOracleAssetCache";

        public Type ReplaceableInterface => null;

        public void Initialise(IConfigSource source)
        {
        }

        public void PostInitialise()
        {
        }

        public void Close()
        {
        }

        public void AddRegion(Scene scene)
        {
            // The registration TestsAssetCache.AddRegion makes (70): the
            // connector's RegionLoaded resolves the cache through it.
            scene.RegisterModuleInterface<IAssetCache>(this);
        }

        public void RemoveRegion(Scene scene)
        {
        }

        public void RegionLoaded(Scene scene)
        {
        }

        public void Cache(AssetBase asset, bool replace = false)
        {
            if (asset != null)
                m_assets[asset.ID] = asset;
        }

        public void CacheNegative(string id)
        {
        }

        public bool Get(string id, out AssetBase asset)
        {
            if (m_assets.TryGetValue(id, out AssetBase held))
            {
                asset = held;
                return true;
            }
            asset = null;
            return false;
        }

        public AssetBase GetCached(string id)
        {
            m_assets.TryGetValue(id, out AssetBase asset);
            return asset;
        }

        public bool GetFromMemory(string id, out AssetBase asset) => Get(id, out asset);

        public bool Check(string id) => m_assets.ContainsKey(id);

        public void Expire(string id) => m_assets.Remove(id);

        public void Clear() => m_assets.Clear();
    }

    /// Gives the scene's connector the cache a production region's wiring gives
    /// it. SceneHelpers fires the connector's RegionLoaded (178) before the
    /// scene's module interfaces are registered (SetModuleInterfaces is at
    /// 201), so LocalAssetServiceConnector.m_Cache (118-130) stays null in
    /// every harness scene. This registers the cache through its AddRegion and
    /// fires the connector's RegionLoaded again, so it resolves m_Cache in the
    /// order production gives it. The connector keeps the first cache it
    /// resolves for every later scene of the same helpers, so the section
    /// shares one; the ids are UUID.Random() per run, so the scenes cannot meet
    /// in it.
    public static void WireAssetCache(Scene scene, RecordingAssetCache cache)
    {
        cache.AddRegion(scene);
        cache.RegionLoaded(scene);
        scene.AddRegionModule(cache.Name, cache);
        ((LocalAssetServicesConnector)scene.AssetService).RegionLoaded(scene);
    }

    /// The scene's `ILandChannel` for a sale case. `GenerateOverlay` reads
    /// `GetLandObject(xx, yy)` at every four-metre cell (1722) and tests the
    /// `ForSale` bit (1723); the test channel answers "NO LAND" everywhere, so
    /// a sale case swaps in a proxy that answers a for-sale parcel at the
    /// case's cells and a parcel without the bit at the rest. The int overload
    /// is the one the scan's two int arguments bind; only that call is handled
    /// and nothing else in `GenerateMaptile` reads the channel.
    public static ILandChannel SaleLandChannel(Scene scene, (int X, int Y)[] saleCells)
    {
        var saleLand = new LandObject(UUID.Zero, false, scene);
        saleLand.LandData.Flags |= (uint)ParcelFlags.ForSale;
        var plainLand = new LandObject(UUID.Zero, false, scene);
        plainLand.LandData.Flags &= ~(uint)ParcelFlags.ForSale;
        var cells = new HashSet<(int, int)>(saleCells);
        return StubProxy.Create<ILandChannel>((method, args) =>
        {
            if (method.Name != nameof(ILandChannel.GetLandObject) || args is not [int x, int y])
                return (false, null);
            if (x < 0 || y < 0)
                return (true, (object)null);
            return (true,
                cells.Contains((x / Constants.LandUnit, y / Constants.LandUnit))
                    ? (object)saleLand
                    : (object)plainLand);
        });
    }

    /// The scene's `IMapImageGenerator` for an asset case: the real legacy
    /// module with the bitmap `GenerateMaptile` encoded captured on the way
    /// out. The module's `CreateMapTile` is not virtual, and the pin's public
    /// `GenerateMaptile` disposes the bitmap its `using` owns (1539-1548), so
    /// the digest and the pixels are copied inside the call, before the
    /// dispose. `CreateViewImage` and `WriteJpeg2000Image` delegate; nothing
    /// in this row calls them.
    public sealed class CapturingGenerator : IMapImageGenerator
    {
        private readonly MapImageModule inner;

        /// The SHA-256 of the pre-encode bitmap, or null when it answered none.
        public string CapturedDigest;

        /// The bitmap's pixels in logical RGBA, base64, or null.
        public string CapturedPixels;

        public CapturingGenerator(MapImageModule inner)
        {
            this.inner = inner;
        }

        public SKBitmap CreateMapTile()
        {
            SKBitmap bitmap = inner.CreateMapTile();
            if (bitmap != null)
            {
                CapturedDigest = BitmapDigest(bitmap);
                CapturedPixels = BitmapPixels(bitmap);
            }
            return bitmap;
        }

        public SKBitmap CreateViewImage(
            Vector3 camPos, Vector3 camDir, float fov, int width, int height, bool useTextures)
            => inner.CreateViewImage(camPos, camDir, fov, width, height, useTextures);

        public byte[] WriteJpeg2000Image() => inner.WriteJpeg2000Image();
    }

    /// One stored asset's recorded fields: whether it is there, the JPEG's
    /// bytes as base64, and the metadata the pin stored with it (1612-1621,
    /// 1644-1653). An asset that is not there answers false and nine dashes,
    /// which is what the row's absent half records.
    public static void AppendAsset(StringBuilder lines, AssetBase asset)
    {
        if (asset == null)
        {
            // Nine fields: present, then the eight the stored asset answers.
            lines.Append("false - - - - - - - - ");
            return;
        }
        lines.Append("true ")
            .Append(Convert.ToBase64String(asset.Data ?? Array.Empty<byte>()))
            .Append(' ').Append(asset.Name).Append(' ')
            .Append(asset.Description).Append(' ')
            .Append((sbyte)asset.Type).Append(' ')
            .Append((int)asset.Flags).Append(' ')
            .Append(asset.Local ? "true" : "false").Append(' ')
            .Append(asset.Temporary ? "true" : "false").Append(' ')
            .Append(asset.CreatorID).Append(' ');
    }
}