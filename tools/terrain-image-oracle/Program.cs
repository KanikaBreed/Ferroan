// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The terrain image loaders at Pin10: JPEG and TIFF (Q730, P5.18n) and BMP,
// PNG and GIF (Q729, P5.18m).
//
// What is recorded is what the pinned code answers, not what Ferroan produces:
//
//   * `JPEG.LoadStream` (`FileLoaders/JPEG.cs` 52-55) and what
//     `TerrainModule.LoadFromStream` (440-478) does with that throw, which the
//     row cites at 465-468;
//   * `TIFF.SaveStream` (`FileLoaders/TIFF.cs` 59-68), which encodes a
//     grayscale bitmap as PNG because SkiaSharp carries no TIFF encoder, and
//     `GenericSystemDrawing.LoadStream` (102-110) over the bytes that wrote and
//     over a real baseline TIFF body;
//   * `JPEG.SaveStream` (`FileLoaders/JPEG.cs` 73-82) at quality 90, and the
//     `defaultstripe.png` its `CreateBitmapFromMap` (187-216) decodes from the
//     process working directory;
//   * `BMP.SaveStream` (`FileLoaders/BMP.cs` 70-79), which encodes the
//     grayscale bitmap as BMP, and `GIF.SaveStream` (`FileLoaders/GIF.cs`
//     63-72) and `PNG.SaveStream` (`FileLoaders/PNG.cs` 63-72), which both
//     encode it as PNG because SkiaSharp carries no GIF encoder;
//   * the three loaders' `LoadBitmap` reading (112-130) over the bytes their
//     own savers wrote and over a real GIF body, and the channel
//     `TerrainModule.LoadFromStream` leaves the scene with for each of the
//     three extensions the table registers at 741-743;
//   * `TerrainModule.SaveToStream` (562-580) and its `SupportedHeight >
//     MaxHeight()` gate, and the loaders' `FileExtension`,
//     `SupportedHeight`, `ToString` and tile-save flags as the loader table
//     (`TerrainModule.cs` 739-745) registers them.
//
// `TIFF`, `BMP`, `GIF` and `PNG` are `internal`, so they are reached by name
// through the assembly the pin's own `JPEG` lives in; nothing here
// reimplements a loader.
//
// `fixtures/terrain-image/tiff-body.bin`, `translucent-body.png`,
// `alpha-body.png`, `defaultstripe.png`, `gif-body.gif` and
// `bmp-ferroan-save.bmp` are **inputs**, committed and read in both modes, so
// a fixture cannot be regenerated against bytes this run invented.
// `bmp-ferroan-save.bmp` is the one input that is a writer's output rather
// than a body — the paragraph at its read says what it is and where its bytes
// come from — and every other file besides the six is a recording of the run.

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
using SkiaSharp;

const string Pin = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

if (args.Length != 4 || (args[0] != "generate" && args[0] != "verify") || args[2] != "--revision")
{
    Console.Error.WriteLine("usage: TerrainImageOracle generate|verify <directory> --revision <sha>");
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

// The inputs, read before anything is written and in both modes.
//
// `tiff-body.bin` is a conformant baseline TIFF: an "II" header, one IFD of
// nine tags in ascending order, every SHORT inside its own field, one
// uncompressed 16x16 8-bit grayscale strip and a zero next-IFD offset. It is
// the body that decides whether the pin's TIFF loader refuses a TIFF because
// Skia carries no TIFF codec or because the body is bad, so the repository's
// own 2x2 D187 control is not it: `image` 0.25.10's TIFF decoder refuses that
// one with "Photometric interpretation RGB with bits per sample [8, 8, 8] is
// unsupported", its PhotometricInterpretation being BlackIsZero over three
// samples. Its layout is written out in
// `fixtures/terrain-image/README.md`, and `the_tiff_body_is_the_layout_it_claims_to_be`
// in `crates/ferroan-scene/src/terrain_image.rs` parses the committed file and
// holds it to that description, so the body is auditable from the tree alone
// rather than from a script outside it.
//
// `translucent-body.png` is a 4x1 RGBA PNG: opaque red, half green, quarter
// blue and transparent white. It carries the edge floor's refusal, its short
// edge being under the 16 the pin's own taint array needs. It does not settle
// whether the pin reads premultiplied or straight, which is what
// `alpha-body.png` is for: all four of its pixels round-trip exactly, 255 over
// an alpha of 128 storing 128 and reading back 255, so a straight reading and a
// premultiplied one agree on every one of them.
string bodyPath = Path.Combine(directory, "tiff-body.bin");
if (!File.Exists(bodyPath))
{
    Console.Error.WriteLine($"tiff-body.bin is missing from {directory}");
    return 1;
}
byte[] tiffBody = File.ReadAllBytes(bodyPath);
string alphaPath = Path.Combine(directory, "translucent-body.png");
if (!File.Exists(alphaPath))
{
    Console.Error.WriteLine($"translucent-body.png is missing from {directory}");
    return 1;
}
byte[] alphaBody = File.ReadAllBytes(alphaPath);
// `defaultstripe.png` is the palette `JPEG.CreateBitmapFromMap` (193) decodes
// from the process working directory. Neither pin's tree carries it, so the
// pin's JPEG save throws for every input; this is the historical
// `bin/defaultstripe.png`, recovered byte-identical from this repository's own
// object store (git blob 9db19c84bee5371f6027b81cfcb3db6519ef7a8f, 887 bytes).
// Placing it lets the pinned code run its own save path, which is the only way
// to measure what that path writes (TB391, D263).
string stripePath = Path.Combine(directory, "defaultstripe.png");
if (!File.Exists(stripePath))
{
    Console.Error.WriteLine($"defaultstripe.png is missing from {directory}");
    return 1;
}
byte[] stripeBody = File.ReadAllBytes(stripePath);
// `alpha-body.png` is a 16x16 RGBA body inside the edge floor, so the pin's
// loader answers a channel for it where the 4x1 `translucent-body.png` throws.
// The 4x1 body cannot answer the question on its own: `GetPixel` returns the
// straight source channels for all four of its pixels, because a round trip
// through premultiply is the identity on 255 over an alpha of 128 or on 255 over
// an alpha of 64, so a straight reading and a premultiplied one agree on every
// one of them. This body sweeps alpha over the whole range and so does not. Red
// runs across the columns and alpha down the rows, which carries both a
// discriminating cell, (15,0), red 240 over alpha 15, and the control where the
// two readings agree, (15,15) at alpha 255. `alpha-pixels.txt` carries all 256
// pixels it answered, which is what the rounding fit is measured against.
string alphaGridPath = Path.Combine(directory, "alpha-body.png");
if (!File.Exists(alphaGridPath))
{
    Console.Error.WriteLine($"alpha-body.png is missing from {directory}");
    return 1;
}
byte[] alphaGrid = File.ReadAllBytes(alphaGridPath);
// `gif-body.gif` is the GIF the BMP, GIF and PNG row (Q729, P5.18m) loads a
// real GIF through: a 16x16 GIF89a body, eight opaque palette colors, no
// interlace and no transparency, and an LZW stream carrying only literal
// codes — CLEAR, 200 palette indices, CLEAR, 56 palette indices, EOI — so the
// dictionary never reaches the GIF's 511-entry early-change point and every
// code stays at nine bits. The pixel index is (3x + 5y) % 8, asymmetric in x
// and in y, so a transposed or a flipped reading moves the channel digest
// instead of passing. It is an input, committed and read in both modes, and
// `the_gif_body_is_the_layout_it_claims_to_be` in
// `crates/ferroan-scene/src/terrain_image.rs` parses it and holds it to the
// description `fixtures/terrain-image/README.md` carries.
string gifPath = Path.Combine(directory, "gif-body.gif");
if (!File.Exists(gifPath))
{
    Console.Error.WriteLine($"gif-body.gif is missing from {directory}");
    return 1;
}
byte[] gifBody = File.ReadAllBytes(gifPath);
// `bmp-ferroan-save.bmp` is the body the row's BMP load and read-back are
// measured on, and it is Ferroan's, not the pin's: the pin's own
// `BMP.SaveStream` throws `NullReferenceException` (the `save BMP ladder` line
// below measures it), so no pin-written BMP body exists to load. These bytes
// are the standalone generator `cargo xtask terrain-image write-bmp`
// (`xtask/src/terrain_image_bmp.rs`) writes over the ladder map — not
// `save_terrain_bmp`, the function under test, so the byte-for-byte comparison
// in `a_bmp_save_writes_the_bytes_committed_once_and_the_pins_loader_reads_them`
// in `crates/ferroan-scene/src/terrain_image.rs`, which holds that function to
// them byte for byte, has an independent reference (the first-pass review's
// finding: the body used to be that function's own output). The pin's BMP
// loader reads them here, which is what makes the file a BMP the pin's decoder
// consumes, and the channel both sides make from it the row's heightmap match.
string bmpFerroanPath = Path.Combine(directory, "bmp-ferroan-save.bmp");
if (!File.Exists(bmpFerroanPath))
{
    Console.Error.WriteLine($"bmp-ferroan-save.bmp is missing from {directory}");
    return 1;
}
byte[] bmpFerroan = File.ReadAllBytes(bmpFerroanPath);

var lines = new StringBuilder();
lines.Append("pin ").Append(revision).Append('\n');
lines.Append("tiff-body ").Append(tiffBody.Length).Append(' ').Append(Oracle.Sha(tiffBody)).Append('\n');
lines.Append("translucent-body ").Append(alphaBody.Length).Append(' ').Append(Oracle.Sha(alphaBody)).Append('\n');
lines.Append("stripe ").Append(stripeBody.Length).Append(' ').Append(Oracle.Sha(stripeBody)).Append('\n');
lines.Append("alpha-body ").Append(alphaGrid.Length).Append(' ').Append(Oracle.Sha(alphaGrid)).Append('\n');
lines.Append("gif-body ").Append(gifBody.Length).Append(' ').Append(Oracle.Sha(gifBody)).Append('\n');
lines.Append("bmp-ferroan-save ").Append(bmpFerroan.Length).Append(' ').Append(Oracle.Sha(bmpFerroan)).Append('\n');

// ---------------------------------------------------------------------------
// The two maps. `ladder` tiles the eighteen values the fixture names over the
// cells at (x + 2y) mod 18, which is asymmetric in x and in y, so a transposed
// or a vertically flipped reading changes the heightmap digest instead of
// passing. `flat:100` is the map the `SaveToStream` gate is measured on: its
// maximum keeps `SupportedHeight` (256) above `MaxHeight()` ((int)max + 1).
// ---------------------------------------------------------------------------
TerrainChannel Map(string pattern)
{
    var channel = new TerrainChannel(16, 16);
    for (int x = 0; x < 16; x++)
    {
        for (int y = 0; y < 16; y++)
        {
            channel[x, y] = pattern switch
            {
                "ladder" => Oracle.Ladder[(x + 2 * y) % Oracle.Ladder.Length],
                "flat:100" => 100f,
                _ => throw new ArgumentException($"unknown pattern {pattern}"),
            };
        }
    }
    return channel;
}

TerrainChannel ladderMap = Map("ladder");
TerrainChannel flatMap = Map("flat:100");

lines.Append("map ladder 16 16 ").Append(Oracle.ChannelDigest(ladderMap)).Append('\n');
lines.Append("map flat:100 16 16 ").Append(Oracle.ChannelDigest(flatMap)).Append('\n');
lines.Append("ladder-values ").Append(string.Join(":", Oracle.Invariant(Oracle.Ladder))).Append('\n');
lines.Append("ladder-cells ").Append(Oracle.SampleCells(ladderMap)).Append('\n');

// ---------------------------------------------------------------------------
// The loaders the two terrain format rows name, and the identity facts the
// loader table (TerrainModule.cs 739-745) registers them under: JPEG and TIFF
// for Q730 (P5.18n), BMP, PNG and GIF for Q729 (P5.18m), at the table's
// 741-743.
// ---------------------------------------------------------------------------
Assembly pin = typeof(JPEG).Assembly;
ITerrainLoader LoaderByName(string typeName)
{
    Type type = pin.GetType($"OpenSim.Region.CoreModules.World.Terrain.FileLoaders.{typeName}")
        ?? throw new InvalidOperationException($"the pin carries no {typeName} loader type");
    return (ITerrainLoader)Activator.CreateInstance(type)!;
}
ITerrainLoader tiff = LoaderByName("TIFF");
ITerrainLoader bmp = LoaderByName("BMP");
ITerrainLoader gif = LoaderByName("GIF");
ITerrainLoader png = LoaderByName("PNG");
ITerrainLoader jpeg = new JPEG();

foreach ((string name, ITerrainLoader loader) in new (string, ITerrainLoader)[]
         { ("JPEG", jpeg), ("TIFF", tiff), ("BMP", bmp), ("PNG", png), ("GIF", gif) })
{
    lines.Append("loader ").Append(name)
        .Append(" type ").Append(loader.GetType().Name)
        .Append(" extension ").Append(loader.FileExtension)
        .Append(" supported-height ").Append(loader.SupportedHeight)
        .Append(" tile-save ").Append(loader.SupportsTileSave() ? "true" : "false")
        .Append(" extended-tile-save ").Append(loader.SupportsExtendedTileSave() ? "true" : "false")
        .Append(" tostring ").Append(loader.ToString()).Append('\n');
}

// ---------------------------------------------------------------------------
// The bitmap every grayscale save encodes, and which formats the pin's Skia
// can encode at all. `CreateGrayscaleBitmapFromMap` is `protected static` on
// `GenericSystemDrawing`, so it is reached by name through the assembly; its
// pixels are the pin's answer for the TIFF, GIF, PNG and BMP savers alike, and
// they are what `crates/ferroan-scene/src/terrain_image.rs`'s
// `grayscale_rgba` must equal cell for cell. The encode probe is the
// encode-side twin of the D187 decode measurement: every
// `SKEncodedImageFormat` tried at quality 100 over that same bitmap, answered
// as `null`, `wrote N bytes <sha>` or `threw <Type>`, which is what tells the
// BMP save's missing encoder from a broken call.
// ---------------------------------------------------------------------------
lines.Append("grayscale bitmap ").Append(Oracle.GrayscaleFacts(ladderMap)).Append('\n');
lines.Append("encode probe ").Append(Oracle.EncodeProbe(ladderMap)).Append('\n');

// ---------------------------------------------------------------------------
// The saves, straight at the loaders so the `SaveToStream` gate is not in the
// way. Each records the bytes it wrote, or what it threw and where.
// ---------------------------------------------------------------------------
// `JPEG.CreateBitmapFromMap` decodes `defaultstripe.png` from the process
// working directory, so where that directory is part of the observation. Its
// absolute path is **not** recorded: `cargo xtask` runs the oracle with the
// repository root as its working directory, and a committed fixture holding one
// machine's root would not verify on another. What is recorded is the two
// places the lookup can resolve and what it found in each.
lines.Append("stripe in cwd ")
    .Append(File.Exists(Path.Combine(Directory.GetCurrentDirectory(), "defaultstripe.png")) ? "true" : "false")
    .Append('\n');
lines.Append("stripe beside assembly ")
    .Append(File.Exists(Path.Combine(AppContext.BaseDirectory, "defaultstripe.png")) ? "true" : "false")
    .Append('\n');

Oracle.Outcome tiffSave = Oracle.Save(tiff, ladderMap);
lines.Append("save TIFF ladder ").Append(tiffSave.Described()).Append('\n');
if (tiffSave.Bytes is null)
{
    Console.Error.WriteLine($"TIFF.SaveStream wrote no bytes: {tiffSave.Described()}");
    return 1;
}
lines.Append("save TIFF ladder head ").Append(Oracle.Hex(tiffSave.Bytes, 16)).Append('\n');
lines.Append("save TIFF ladder decoded ").Append(Oracle.DecodeFacts(tiffSave.Bytes)).Append('\n');

// The three savers of the Q729 row (P5.18m), straight at the loaders over the
// same ladder map. `BMP.SaveStream` (70-79) encodes the grayscale bitmap as
// `SKEncodedImageFormat.Bmp`; `GIF.SaveStream` (63-72) and `PNG.SaveStream`
// (63-72) both encode it as `SKEncodedImageFormat.Png` at quality 100, the GIF
// saver because SkiaSharp carries no GIF encoder (GIF.cs 36 and 59 say so).
// The GIF and PNG saves are the same operation as the TIFF save above, so the
// recorded shas say whether the pin's three savers wrote one body or three.
//
// The BMP save is recorded whatever it answers: the first run measured it
// throwing `NullReferenceException`, which is `bitmap.Encode(SKEncodedImageFormat.Bmp,
// 100)` answering null and `data.SaveTo` dereferencing it — the Skia the pin
// builds against carries no BMP encoder, the encode-side twin of the missing
// TIFF decoder at D187. The throw is the measurement, so the guard the TIFF
// save carries above is not carried here; `encode probe` below is what tells
// the missing encoder from a broken call.
Oracle.Outcome bmpSave = Oracle.Save(bmp, ladderMap);
lines.Append("save BMP ladder ").Append(bmpSave.Described()).Append('\n');
if (bmpSave.Bytes is not null)
{
    lines.Append("save BMP ladder head ").Append(Oracle.Hex(bmpSave.Bytes, 16)).Append('\n');
    lines.Append("save BMP ladder decoded ").Append(Oracle.DecodeFacts(bmpSave.Bytes)).Append('\n');
}

Oracle.Outcome gifSave = Oracle.Save(gif, ladderMap);
lines.Append("save GIF ladder ").Append(gifSave.Described()).Append('\n');
if (gifSave.Bytes is null)
{
    Console.Error.WriteLine($"GIF.SaveStream wrote no bytes: {gifSave.Described()}");
    return 1;
}
lines.Append("save GIF ladder head ").Append(Oracle.Hex(gifSave.Bytes, 16)).Append('\n');
lines.Append("save GIF ladder decoded ").Append(Oracle.DecodeFacts(gifSave.Bytes)).Append('\n');

Oracle.Outcome pngSave = Oracle.Save(png, ladderMap);
lines.Append("save PNG ladder ").Append(pngSave.Described()).Append('\n');
if (pngSave.Bytes is null)
{
    Console.Error.WriteLine($"PNG.SaveStream wrote no bytes: {pngSave.Described()}");
    return 1;
}
lines.Append("save PNG ladder head ").Append(Oracle.Hex(pngSave.Bytes, 16)).Append('\n');
lines.Append("save PNG ladder decoded ").Append(Oracle.DecodeFacts(pngSave.Bytes)).Append('\n');

Oracle.Outcome jpegSave = Oracle.Save(jpeg, ladderMap);
lines.Append("save JPEG ladder ").Append(jpegSave.Described()).Append('\n');
if (jpegSave.Bytes is not null)
{
    lines.Append("save JPEG ladder head ").Append(Oracle.Hex(jpegSave.Bytes, 16)).Append('\n');
    lines.Append("save JPEG ladder decoded ").Append(Oracle.DecodeFacts(jpegSave.Bytes)).Append('\n');
}

// The same call from the directory the oracle's own assemblies live in, so the
// answer does not depend on which directory `dotnet run` happened to start in.
Directory.SetCurrentDirectory(AppContext.BaseDirectory);
Oracle.Outcome jpegSaveAtBase = Oracle.Save(jpeg, ladderMap);
lines.Append("save JPEG ladder at base ").Append(jpegSaveAtBase.Described()).Append('\n');

// The same save with the palette asset the pin's code names present, so the
// pinned path runs instead of throwing. The working directory is put back and
// the directory itself removed in a `finally`, so nothing after this reads a
// different one and no run leaves one behind: `CreateTempSubdirectory` does not
// clean up after itself, this task runs in CI and on hosts that stay up, and a
// throw out of the reflective `PaletteFacts` below would otherwise leave the
// process working directory inside the directory it is about to delete.
string originalCwd = Directory.GetCurrentDirectory();
// A directory of its own, so a run beside another on this host cannot collide
// and so the recorded working directory stays out of the fixture.
DirectoryInfo stripeDir = Directory.CreateTempSubdirectory("ferroan-terrain-image");
try
{
    File.WriteAllBytes(Path.Combine(stripeDir.FullName, "defaultstripe.png"), stripeBody);
    Directory.SetCurrentDirectory(stripeDir.FullName);
    Oracle.Outcome stripeSave = Oracle.Save(jpeg, ladderMap);
    lines.Append("save JPEG with stripe ").Append(stripeSave.Described()).Append('\n');
    if (stripeSave.Bytes is not null)
    {
        lines.Append("save JPEG with stripe head ").Append(Oracle.Hex(stripeSave.Bytes, 16)).Append('\n');
        lines.Append("save JPEG with stripe decoded ").Append(Oracle.DecodeFacts(stripeSave.Bytes)).Append('\n');
        // What "quality 90" (JPEG.cs 79) costs in the body: every quantisation
        // table the encoder wrote, in the order it wrote them. The comparison with
        // Ferroan's own table is exact, so a different quality cannot pass it.
        lines.Append("save JPEG with stripe quant tables ").Append(Oracle.QuantTables(stripeSave.Bytes)).Append('\n');
    }
    // The bitmap that save encoded, before the lossy encoder touched it.
    // `CreateBitmapFromMap` is `private static`, so it is reached by name through
    // the assembly the way `TIFF` is above. Its pixels are recorded as a digest and
    // eight cells rather than all 256, the shape the channel digests above use.
    lines.Append("palette bitmap ").Append(Oracle.PaletteFacts(ladderMap)).Append('\n');
}
finally
{
    Directory.SetCurrentDirectory(originalCwd);
    stripeDir.Delete(recursive: true);
}

// ---------------------------------------------------------------------------
// The loads. A real TIFF body, and the bytes the pin's own TIFF saver wrote.
// ---------------------------------------------------------------------------
lines.Append("load TIFF tiff-body ").Append(Oracle.Load(tiff, tiffBody)).Append('\n');
lines.Append("load TIFF pin-save ").Append(Oracle.Load(tiff, tiffSave.Bytes)).Append('\n');
lines.Append("decode TIFF tiff-body ").Append(Oracle.DecodeFacts(tiffBody)).Append('\n');
lines.Append("load JPEG pin-save ").Append(Oracle.Load(jpeg, tiffSave.Bytes)).Append('\n');
// The alpha question, answered by the pin's own reading rather than by a
// document: the pixels `GetPixel` returns for a known-alpha body, and the
// channel the TIFF loader makes from it.
lines.Append("decode translucent ").Append(Oracle.DecodeFacts(alphaBody)).Append('\n');
lines.Append("load TIFF translucent ").Append(Oracle.Load(tiff, alphaBody)).Append('\n');
// The same two over the 16x16 body, which the edge floor lets through, so the
// channel a translucent body makes is recorded and not only its pixels.
lines.Append("decode alpha-body ").Append(Oracle.DecodeSummary(alphaGrid)).Append('\n');
lines.Append("load TIFF alpha-body ").Append(Oracle.Load(tiff, alphaGrid)).Append('\n');

// The Q729 row's loads: the PNG loader over the bytes the pin's own PNG saver
// wrote above (the same file the save and the load are compared on), the GIF
// loader over the real GIF body, and the BMP loader over the BMP Ferroan's
// encoder committed, the pin's own BMP saver being dead. All three answer
// through `GenericSystemDrawing.LoadStream` 102-110 and `LoadBitmap` 112-130,
// the loaders the row cites at 741-743 inheriting them unchanged.
lines.Append("decode BMP ferroan-save ").Append(Oracle.DecodeSummary(bmpFerroan)).Append('\n');
lines.Append("load BMP ferroan-save ").Append(Oracle.Load(bmp, bmpFerroan)).Append('\n');
lines.Append("decode GIF gif-body ").Append(Oracle.DecodeSummary(gifBody)).Append('\n');
lines.Append("load GIF gif-body ").Append(Oracle.Load(gif, gifBody)).Append('\n');
lines.Append("load PNG pin-save ").Append(Oracle.Load(png, pngSave.Bytes)).Append('\n');

// ---------------------------------------------------------------------------
// The module paths: `LoadFromStream` 440-478 and `SaveToStream` 562-580.
// ---------------------------------------------------------------------------
var helpers = new SceneHelpers();

// A scene whose channel is the flat map. Both refusals leave the channel
// untouched, so one scene serves them and the saves.
Scene refusals = helpers.SetupScene("terrain-refusals", UUID.Random(), 1000, 1000);
refusals.Heightmap = Map("flat:100");
SceneHelpers.SetupSceneModules(refusals, new TerrainModule());
ITerrainModule refusalsTerrain = refusals.RequestModuleInterface<ITerrainModule>()
    ?? throw new InvalidOperationException("the scene registered no terrain module");

byte[] jpegBody = jpegSave.Bytes ?? tiffSave.Bytes;
lines.Append("module load .jpg ").Append(Oracle.ModuleLoad(refusalsTerrain, "terrain.jpg", jpegBody)).Append('\n');
lines.Append("module load .jpeg ").Append(Oracle.ModuleLoad(refusalsTerrain, "terrain.jpeg", jpegBody)).Append('\n');
lines.Append("module load .tif tiff-body ").Append(Oracle.ModuleLoad(refusalsTerrain, "terrain.tif", tiffBody)).Append('\n');
lines.Append("module load .xyz ").Append(Oracle.ModuleLoad(refusalsTerrain, "terrain.xyz", tiffBody)).Append('\n');

Oracle.Outcome moduleTiffSave = Oracle.ModuleSave(refusalsTerrain, "terrain.tif");
lines.Append("module save .tif ").Append(moduleTiffSave.Described()).Append('\n');
Oracle.Outcome moduleJpegSave = Oracle.ModuleSave(refusalsTerrain, "terrain.jpg");
lines.Append("module save .jpg ").Append(moduleJpegSave.Described()).Append('\n');
// The three extensions the Q729 row's table entries (TerrainModule.cs 741-743)
// register, through `SaveToStream`'s own dispatch over the flat scene.
Oracle.Outcome moduleBmpSave = Oracle.ModuleSave(refusalsTerrain, "terrain.bmp");
lines.Append("module save .bmp ").Append(moduleBmpSave.Described()).Append('\n');
Oracle.Outcome moduleGifSave = Oracle.ModuleSave(refusalsTerrain, "terrain.gif");
lines.Append("module save .gif ").Append(moduleGifSave.Described()).Append('\n');
Oracle.Outcome modulePngSave = Oracle.ModuleSave(refusalsTerrain, "terrain.png");
lines.Append("module save .png ").Append(modulePngSave.Described()).Append('\n');
lines.Append("module save .tif gate ").Append(Oracle.ModuleSaveGate(refusals, "terrain.tif", 1000f)).Append('\n');
lines.Append("module save .jpg gate ").Append(Oracle.ModuleSaveGate(refusals, "terrain.jpg", 1000f)).Append('\n');

// A second scene for the load that succeeds, so the merge is read off a channel
// nothing else has touched.
Scene loads = helpers.SetupScene("terrain-loads", UUID.Random(), 1001, 1000);
loads.Heightmap = Map("ladder");
SceneHelpers.SetupSceneModules(loads, new TerrainModule());
ITerrainModule loadsTerrain = loads.RequestModuleInterface<ITerrainModule>()
    ?? throw new InvalidOperationException("the scene registered no terrain module");
lines.Append("module load .tif pin-save ").Append(Oracle.ModuleLoad(loadsTerrain, "terrain.tif", tiffSave.Bytes)).Append('\n');
lines.Append("module channel after .tif load ").Append(Oracle.ChannelDigest(loads.Heightmap)).Append('\n');
lines.Append("module cells after .tif load ").Append(Oracle.SampleCells(loads.Heightmap)).Append('\n');
// The Q729 row's module loads, each read off the channel at once: the merge at
// zero displacement over a same-sized channel overwrites every cell
// (`TerrainChannel.Merge` 227-243), so the channel after a load is the channel
// the load made, and what the viewer receives from it. The GIF loads the real
// body, the PNG loads back the bytes the pin's own PNG saver wrote and the BMP
// the bytes Ferroan's encoder committed, the row's "the same file" across its
// load and its save as far as each format's pin side allows.
lines.Append("module load .bmp ").Append(Oracle.ModuleLoad(loadsTerrain, "terrain.bmp", bmpFerroan)).Append('\n');
lines.Append("module channel after .bmp load ").Append(Oracle.ChannelDigest(loads.Heightmap)).Append('\n');
lines.Append("module cells after .bmp load ").Append(Oracle.SampleCells(loads.Heightmap)).Append('\n');
lines.Append("module load .gif ").Append(Oracle.ModuleLoad(loadsTerrain, "terrain.gif", gifBody)).Append('\n');
lines.Append("module channel after .gif load ").Append(Oracle.ChannelDigest(loads.Heightmap)).Append('\n');
lines.Append("module cells after .gif load ").Append(Oracle.SampleCells(loads.Heightmap)).Append('\n');
lines.Append("module load .png ").Append(Oracle.ModuleLoad(loadsTerrain, "terrain.png", pngSave.Bytes)).Append('\n');
lines.Append("module channel after .png load ").Append(Oracle.ChannelDigest(loads.Heightmap)).Append('\n');
lines.Append("module cells after .png load ").Append(Oracle.SampleCells(loads.Heightmap)).Append('\n');

// ---------------------------------------------------------------------------
// Assemble.
// ---------------------------------------------------------------------------
byte[] encoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(lines.ToString());
string digest = Convert.ToHexString(SHA256.HashData(encoded)).ToLowerInvariant();
byte[] alphaPixels = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false)
    .GetBytes(Oracle.PixelDump(alphaGrid) + "\n");
Directory.CreateDirectory(directory);
string casesPath = Path.Combine(directory, "cases.txt");
string digestPath = Path.Combine(directory, "digest.txt");
string savePath = Path.Combine(directory, "tiff-save.png");
string pixelsPath = Path.Combine(directory, "alpha-pixels.txt");

// The pin's BMP save is dead (the `save BMP ladder` line), so the only BMP body
// in the directory is the input `bmp-ferroan-save.bmp` the run reads and never
// writes, and no second recording file is assembled for it.
if (action == "verify")
{
    foreach (string missing in new[] { casesPath, digestPath, savePath, pixelsPath })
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
        Console.Error.WriteLine($"terrain image fixture differs: {digest}");
        return 1;
    }
    byte[] storedSave = File.ReadAllBytes(savePath);
    if (!storedSave.AsSpan().SequenceEqual(tiffSave.Bytes))
    {
        Console.Error.WriteLine(
            $"tiff-save.png differs: {Oracle.Sha(tiffSave.Bytes)} against {storedSave.Length} stored bytes");
        return 1;
    }
    byte[] storedPixels = File.ReadAllBytes(pixelsPath);
    if (!storedPixels.AsSpan().SequenceEqual(alphaPixels))
    {
        Console.Error.WriteLine(
            $"alpha-pixels.txt differs: {Oracle.Sha(alphaPixels)} against {storedPixels.Length} stored bytes");
        return 1;
    }
}
else
{
    File.WriteAllBytes(casesPath, encoded);
    File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
    File.WriteAllBytes(savePath, tiffSave.Bytes);
    File.WriteAllBytes(pixelsPath, alphaPixels);
}

Console.Out.Write(lines.ToString());
return 0;

/// <summary>
/// The measurements that do not need a scene, and the three that do.
/// </summary>
static class Oracle
{
    /// The eighteen ladder values, in the order the fixture names them.
    public static readonly float[] Ladder =
    {
        0f, -1f, -100f, 0.25f, 0.5f, 1f, 63.5f, 64f, 100f, 127f, 127.5f, 128f, 200f, 254f, 255f, 511f, 512f, 1000f,
    };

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

    /// Eight cells read off the channel, so a reader can see the values and not
    /// only their digest. Culture-invariant, full round-trip precision.
    public static string SampleCells(ITerrainChannel channel)
    {
        int[] xs = { 0, 1, 5, 8, 15, 0, 7, 15 };
        int[] ys = { 0, 3, 8, 15, 15, 12, 4, 1 };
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

    /// Every pixel `SKBitmap.GetPixel` answers for a body, in logical RGBA row
    /// major order from the top left, as `R,G,B,A;` per pixel. This is the string
    /// `DecodeFacts` and `DecodeSummary` both digest.
    ///
    /// It is written out in full beside the fixture as `alpha-pixels.txt` rather
    /// than left inside `cases.txt`. The eight cells `DecodeSummary` names are a
    /// sample, and a sample cannot settle how Skia rounds: the alpha body gives
    /// every alpha value from 0 to 255 exactly once, so eight cells cover eight
    /// of the 256 and the round trip can differ at the other 248 without any of
    /// the eight moving. The whole body is what a reader can check a rule
    /// against.
    public static string PixelDump(byte[] body)
    {
        using var stream = new MemoryStream(body, writable: false);
        using SKBitmap? bitmap = SKBitmap.Decode(stream);
        if (bitmap is null)
            return "null";
        var pixels = new StringBuilder();
        for (int y = 0; y < bitmap.Height; y++)
        {
            for (int x = 0; x < bitmap.Width; x++)
            {
                SKColor pixel = bitmap.GetPixel(x, y);
                pixels.Append(pixel.Red).Append(',').Append(pixel.Green).Append(',')
                    .Append(pixel.Blue).Append(',').Append(pixel.Alpha).Append(';');
            }
        }
        return pixels.ToString();
    }

    /// What `SKBitmap.Decode` answered for a body: the size it chose, the colour
    /// and alpha types, and the pixels in logical RGBA row major from the top
    /// left, which is the order `crates/ferroan-modules/src/bitmap.rs` keeps.
    public static string DecodeFacts(byte[] body)
    {
        using var stream = new MemoryStream(body, writable: false);
        using SKBitmap bitmap = SKBitmap.Decode(stream);
        if (bitmap is null)
            return "null";
        if (bitmap.RowBytes != bitmap.Width * 4)
            return FormattableString.Invariant($"{bitmap.Width}x{bitmap.Height} unpacked");
        string pixels = PixelDump(body);
        return FormattableString.Invariant(
            $"{bitmap.Width}x{bitmap.Height} colortype {(int)bitmap.ColorType} alphatype {(int)bitmap.AlphaType} sha {Sha(Encoding.ASCII.GetBytes(pixels))} pixels {pixels}");
    }

    /// `DecodeFacts` over a body too large to dump whole: the size, the colour
    /// and alpha types, the digest of the same ASCII pixel string, and eight
    /// cells read off it. The digest covers every pixel, so nothing is lost by
    /// leaving the rest out of the fixture.
    public static string DecodeSummary(byte[] body)
    {
        using var stream = new MemoryStream(body, writable: false);
        using SKBitmap? bitmap = SKBitmap.Decode(stream);
        if (bitmap is null)
            return "null";
        if (bitmap.RowBytes != bitmap.Width * 4)
            return FormattableString.Invariant($"{bitmap.Width}x{bitmap.Height} unpacked");
        string pixels = PixelDump(body);
        int[] xs = { 0, 15, 15, 5, 8, 0, 7, 15 };
        int[] ys = { 0, 0, 15, 8, 15, 12, 4, 1 };
        var text = new StringBuilder();
        text.Append(FormattableString.Invariant(
            $"{bitmap.Width}x{bitmap.Height} colortype {(int)bitmap.ColorType} alphatype {(int)bitmap.AlphaType} sha {Sha(Encoding.ASCII.GetBytes(pixels))} cells"));
        for (int i = 0; i < xs.Length; i++)
        {
            SKColor pixel = bitmap.GetPixel(xs[i], ys[i]);
            text.Append(' ').Append(FormattableString.Invariant(
                $"({xs[i]},{ys[i]})={pixel.Red},{pixel.Green},{pixel.Blue},{pixel.Alpha}"));
        }
        return text.ToString();
    }

    /// Every quantisation table a JPEG body carries, in the order the body
    /// writes them: each `FF DB` segment's payload split into its 8-bit or
    /// 16-bit tables of 64 or 128 levels, hex encoded in the stored (zigzag)
    /// order. Entropy-coded data cannot contain `FF DB`, because a `FF` inside
    /// it is byte-stuffed, so a scan for the marker finds markers only.
    public static string QuantTables(byte[] jpeg)
    {
        var tables = new List<string>();
        int i = 0;
        while (i + 4 <= jpeg.Length)
        {
            if (jpeg[i] == 0xFF && jpeg[i + 1] == 0xDB)
            {
                int length = (jpeg[i + 2] << 8) | jpeg[i + 3];
                int end = i + 2 + length;
                if (length >= 2 && end <= jpeg.Length)
                {
                    int p = i + 4;
                    while (p < end)
                    {
                        int levels = (jpeg[p] >> 4) == 0 ? 64 : 128;
                        if (p + 1 + levels > end)
                            break;
                        tables.Add(FormattableString.Invariant(
                            $"id{jpeg[p] & 0x0F}:{Convert.ToHexString(jpeg[(p + 1)..(p + 1 + levels)]).ToLowerInvariant()}"));
                        p += 1 + levels;
                    }
                    i = end;
                    continue;
                }
            }
            i++;
        }
        return tables.Count == 0 ? "none" : string.Join(" ", tables);
    }

    /// What `JPEG.CreateBitmapFromMap` (187-216) returns for a channel, as a
    /// digest of its RGBA pixels in top-to-bottom row major order and eight
    /// cells read off it. The method is `private static`, so it is reached by
    /// name through the assembly, as `TIFF` is reached by name above.
    public static string PaletteFacts(ITerrainChannel channel)
    {
        MethodInfo create = typeof(JPEG)
            .GetMethod("CreateBitmapFromMap", BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("the pin carries no CreateBitmapFromMap");
        using SKBitmap? bitmap = (SKBitmap?)create.Invoke(null, new object[] { channel });
        if (bitmap is null)
            return "null";
        var rgba = new byte[bitmap.Width * bitmap.Height * 4];
        int n = 0;
        for (int y = 0; y < bitmap.Height; y++)
        {
            for (int x = 0; x < bitmap.Width; x++)
            {
                SKColor pixel = bitmap.GetPixel(x, y);
                rgba[n++] = pixel.Red;
                rgba[n++] = pixel.Green;
                rgba[n++] = pixel.Blue;
                rgba[n++] = pixel.Alpha;
            }
        }
        int[] xs = { 0, 1, 5, 8, 15, 0, 7, 15 };
        int[] ys = { 0, 3, 8, 15, 15, 12, 4, 1 };
        var text = new StringBuilder();
        text.Append(FormattableString.Invariant(
            $"{bitmap.Width}x{bitmap.Height} colortype {(int)bitmap.ColorType} alphatype {(int)bitmap.AlphaType} row-bytes {bitmap.RowBytes} sha {Sha(rgba)} cells"));
        for (int i = 0; i < xs.Length; i++)
        {
            SKColor pixel = bitmap.GetPixel(xs[i], ys[i]);
            text.Append(' ').Append(FormattableString.Invariant(
                $"({xs[i]},{ys[i]})={pixel.Red},{pixel.Green},{pixel.Blue},{pixel.Alpha}"));
        }
        return text.ToString();
    }

    /// What `GenericSystemDrawing.CreateGrayscaleBitmapFromMap` (269-304)
    /// returns for a channel, as a digest of its RGBA pixels in top-to-bottom
    /// row major order and eight cells read off it. The method is
    /// `protected static`, so it is reached by name through the assembly, as
    /// `TIFF` and `CreateBitmapFromMap` are. Every grayscale save — the TIFF,
    /// GIF, PNG and the dead BMP alike — encodes this bitmap, and it is the
    /// pin's half of the comparison `grayscale_rgba` in
    /// `crates/ferroan-scene/src/terrain_image.rs` is held to.
    public static string GrayscaleFacts(ITerrainChannel channel)
    {
        using SKBitmap bitmap = GrayscaleBitmap(channel);
        var rgba = new byte[bitmap.Width * bitmap.Height * 4];
        int n = 0;
        for (int y = 0; y < bitmap.Height; y++)
        {
            for (int x = 0; x < bitmap.Width; x++)
            {
                SKColor pixel = bitmap.GetPixel(x, y);
                rgba[n++] = pixel.Red;
                rgba[n++] = pixel.Green;
                rgba[n++] = pixel.Blue;
                rgba[n++] = pixel.Alpha;
            }
        }
        int[] xs = { 0, 1, 5, 8, 15, 0, 7, 15 };
        int[] ys = { 0, 3, 8, 15, 15, 12, 4, 1 };
        var text = new StringBuilder();
        text.Append(FormattableString.Invariant(
            $"{bitmap.Width}x{bitmap.Height} colortype {(int)bitmap.ColorType} alphatype {(int)bitmap.AlphaType} row-bytes {bitmap.RowBytes} sha {Sha(rgba)} cells"));
        for (int i = 0; i < xs.Length; i++)
        {
            SKColor pixel = bitmap.GetPixel(xs[i], ys[i]);
            text.Append(' ').Append(FormattableString.Invariant(
                $"({xs[i]},{ys[i]})={pixel.Red},{pixel.Green},{pixel.Blue},{pixel.Alpha}"));
        }
        return text.ToString();
    }

    /// Which `SKEncodedImageFormat` values the pin's Skia can encode at all,
    /// every enum member tried at quality 100 — the quality the pin's savers
    /// pass — over the grayscale bitmap of `channel`. Each answers `null`,
    /// `wrote N bytes <sha>` or `threw <Type>`. This is the encode-side twin of
    /// the D187 decode measurement, and it is what makes `save BMP ladder`'s
    /// `NullReferenceException` readable as the missing BMP encoder's: the
    /// probe answers `Bmp null` where `Png` writes a body.
    public static string EncodeProbe(ITerrainChannel channel)
    {
        using SKBitmap bitmap = GrayscaleBitmap(channel);
        var parts = new List<string>();
        foreach (SKEncodedImageFormat format in Enum.GetValues<SKEncodedImageFormat>())
        {
            string name = format.ToString();
            try
            {
                using SKData data = bitmap.Encode(format, 100);
                if (data is null)
                {
                    parts.Add($"{name} null");
                    continue;
                }
                using MemoryStream copy = new();
                data.AsStream().CopyTo(copy);
                byte[] bytes = copy.ToArray();
                parts.Add(FormattableString.Invariant($"{name} wrote {bytes.Length} bytes {Sha(bytes)}"));
            }
            catch (Exception error)
            {
                parts.Add(FormattableString.Invariant($"{name} threw {Describe(error)}"));
            }
        }
        return string.Join(" ", parts);
    }

    /// The grayscale bitmap, by name, because the builder is `protected static`.
    static SKBitmap GrayscaleBitmap(ITerrainChannel channel)
    {
        MethodInfo create = typeof(GenericSystemDrawing)
            .GetMethod("CreateGrayscaleBitmapFromMap", BindingFlags.NonPublic | BindingFlags.Static)
            ?? throw new InvalidOperationException("the pin carries no CreateGrayscaleBitmapFromMap");
        return (SKBitmap)create.Invoke(null, new object[] { channel })
            ?? throw new InvalidOperationException("CreateGrayscaleBitmapFromMap answered null");
    }

    /// `loader.SaveStream` over a channel: the bytes it wrote, or what it threw.
    public static Outcome Save(ITerrainLoader loader, ITerrainChannel channel)
    {
        using var stream = new MemoryStream();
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
        using var stream = new MemoryStream();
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

    /// `SaveToStream` on a channel whose maximum puts `SupportedHeight` at or
    /// below the gate, which is the branch at 568 that selects no loader. The
    /// scene's own channel is put back afterwards, so the next measurement reads
    /// the map it expects.
    public static string ModuleSaveGate(Scene scene, string filename, float maximum)
    {
        ITerrainModule terrain = scene.RequestModuleInterface<ITerrainModule>()!;
        ITerrainChannel before = scene.Heightmap;
        terrain.UndoTerrain(Filled(maximum));
        Outcome outcome = ModuleSave(terrain, filename);
        terrain.UndoTerrain(before);
        return outcome.Described();
    }

    /// A 16x16 channel every cell of which is `value`.
    public static TerrainChannel Filled(float value)
    {
        var channel = new TerrainChannel(16, 16);
        for (int x = 0; x < 16; x++)
        {
            for (int y = 0; y < 16; y++)
                channel[x, y] = value;
        }
        return channel;
    }

    public static string Describe(Exception error) =>
        FormattableString.Invariant($"{error.GetType().Name}: {error.Message}");
}