// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The pinned CoreJ2K cold decode of the sculpt JPEG 2000 streams Q140 (P3.10b)
// compares against pnj2k. README.md beside this file names the commands, the
// pin, the package pair and the verdict rule; xtask/src/sculpt_j2k.rs drives
// this program, does the pnj2k side and writes or checks the fixture.
//
// The decode path is Meshmerizer.cs verbatim, and that file is byte-identical
// at Pin9 41f18f983b and Pin10 7dbaf74dd6: the decoder configuration is
// `new J2KDecoderConfiguration().WithHighestResolution()` (81-82), the
// cold-cache branch (`if (idata == null)`, 669) calls
// `J2kImage.FromBytes(primShape.SculptData, decoderConfig)` (679) and
// `j2k?.As<SKBitmap>()` (680), and the pixels are read with
// `GetPixel(x, y).Red/Green/Blue` exactly as SculptMap.cs 108-116 reads them.
// The cached-sculpt branch at 655-667, which reads a decoded PNG off disk, is
// the branch this program does not take: every decode here is cold, from the
// compressed bytes.
//
// `presets` also writes the three codestreams the pin does not ship. They are
// CoreJ2K's encode of the repository's standard 64x64 sculpt pattern, the same
// pattern tools/jolt-config-oracle/SculptOracle.cs 130-144 and the
// crates/ferroan-physics/src/sculpt.rs test image use, under the encoder presets
// the row's lossless and lossy streams are named after. xtask/src/sculpt_j2k.rs
// rebuilds that pattern and checks the digest printed here, so the two sides
// start from one bitmap and only the decoder differs.
//
// `decode` reads codestream files the caller names and writes one RGBA hex plane
// per file, so the pin's own stock textures can be compared without copying any
// of them into this repository. Nothing is written beside the output directory.

using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using CoreJ2K;
using CoreJ2K.Configuration;
using CoreJ2K.Util;
using SkiaSharp;

namespace Ferroan.SculptJ2kOracle;

internal static class Program
{
    /// The pattern's width and height: the size the row's sculpt streams are
    /// encoded at, and the size a 64x64 sculpt map reads without resizing.
    private const int Width = 64;
    private const int Height = 64;

    /// A bound on one input codestream, checked before the file is read, and
    /// named after the limit id `sculpt-j2k.codestream-bytes`, which the Rust
    /// side of the same run holds in `docs/limits/`. The pin's largest stock
    /// texture is 45,583 bytes; this is a refusal ceiling for a hand-run tool
    /// and not a product limit — no viewer, network or database input reaches
    /// it.
    private const long MaxInputBytes = 64L * 1024 * 1024;

    /// The largest canvas one codestream may declare, in samples, mirroring
    /// `sculpt-j2k.canvas-samples` on the Rust side of the same run. Both planes
    /// below are sized from the decoded image's own dimensions, and the product
    /// of two int dimensions overflows silently, so a codestream inside the
    /// compressed ceiling could otherwise ask for a bitmap far larger than that
    /// ceiling suggests, or wrap to a small one and write past it. This process
    /// cannot report through `ferroan_diag`, which is a Rust crate, so the
    /// refusal names the id instead.
    private const long MaxCanvasSamples = 4096L * 4096L;

    private static int Main(string[] args)
    {
        if (args.Length < 2
            || (args[0] != "presets" && args[0] != "decode" && args[0] != "refusals"))
        {
            Console.Error.WriteLine("usage: SculptJ2kOracle presets <output-directory>");
            Console.Error.WriteLine(
                "       SculptJ2kOracle decode <output-directory> <codestream-file>...");
            Console.Error.WriteLine(
                "       SculptJ2kOracle refusals <output-directory> <case-file>...");
            return 2;
        }

        string outDir = args[1];
        try
        {
            Directory.CreateDirectory(outDir);
            return args[0] switch
            {
                "presets" => Presets(outDir),
                "decode" => Decode(outDir, args[2..]),
                _ => Refusals(outDir, args[2..]),
            };
        }
        catch (Exception e)
        {
            Console.Error.WriteLine($"sculpt-j2k-oracle: {e.GetType().Name}: {e.Message}");
            return 1;
        }
    }

    /// <summary>
    /// Encode the pattern under the three presets, cold-decode each codestream
    /// and write the codestreams, the CoreJ2K planes and a summary.
    /// </summary>
    private static int Presets(string outDir)
    {
        using SKBitmap pattern = Pattern();
        byte[] source = RgbOf(pattern);
        Console.WriteLine($"pattern {Width}x{Height}");
        Console.WriteLine($"pattern_rgb_sha256 {Sha256(source)}");

        var presets = new (string Name, CompleteEncoderConfigurationBuilder Builder)[]
        {
            ("lossless", new CompleteEncoderConfigurationBuilder().ForLossless()),
            ("balanced", new CompleteEncoderConfigurationBuilder().ForBalanced()),
            ("highquality", new CompleteEncoderConfigurationBuilder().ForHighQuality()),
        };

        // The decoder configuration is Meshmerizer.cs 81-82 verbatim, and one
        // instance serves every stream the way the module's one field does.
        J2KDecoderConfiguration decoderConfig = new J2KDecoderConfiguration()
            .WithHighestResolution();

        StringBuilder summary = new();
        summary.Append("format 1\n");
        summary.Append("source Meshmerizer.cs 81-82 669 679-680\n");
        summary.Append("source SculptMap.cs 108-116\n");
        summary.Append(CultureInfo.InvariantCulture, $"pattern {Width}x{Height}\n");
        // xtask/src/sculpt_j2k.rs rebuilds this pattern and reads the digest
        // back, so a run cannot compare two different bitmaps.
        summary.Append("pattern_rgb_sha256 ").Append(Sha256(source)).Append('\n');

        foreach ((string name, CompleteEncoderConfigurationBuilder builder) in presets)
        {
            byte[] encoded = builder.Encode(pattern);
            File.WriteAllBytes(Path.Combine(outDir, name + ".jp2"), encoded);

            DecodeResult decoded = ColdDecode(encoded, decoderConfig, name);
            File.WriteAllText(
                Path.Combine(outDir, name + ".cs.rgba.hex"),
                ToHex(decoded.Plane) + "\n");

            byte[] rgb = Rgb(decoded.Plane);
            byte[] rawRgb = RawToRgb(decoded.Raw, decoded.RawComponents);
            string planeSha = Sha256(rgb);
            string rawSha = Sha256(rawRgb);
            int diffFromSource = 0;
            for (int i = 0; i < rgb.Length; i++)
            {
                if (rgb[i] != source[i])
                {
                    diffFromSource++;
                }
            }

            Console.WriteLine($"{name} bytes {encoded.Length} components {decoded.Components}");
            Console.WriteLine($"{name} codestream_sha256 {Sha256(encoded)}");
            Console.WriteLine($"{name} first4 {First4(encoded)}");
            Console.WriteLine($"{name} bitmap {decoded.Bitmap} {decoded.AlphaType}");
            Console.WriteLine($"{name} plane_sha256 {planeSha}");
            Console.WriteLine($"{name} samples {rgb.Length}");

            summary.Append("case ").Append(name).Append('\n');
            summary.Append("file ").Append(name).Append(".jp2\n");
            summary.Append("bytes ").Append(encoded.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
            summary.Append("codestream_sha256 ").Append(Sha256(encoded)).Append('\n');
            summary.Append("first4 ").Append(First4(encoded)).Append('\n');
            summary.Append("bitmap ").Append(decoded.Bitmap).Append(' ').Append(decoded.AlphaType).Append('\n');
            summary.Append("components ").Append(decoded.Components.ToString(CultureInfo.InvariantCulture)).Append('\n');
            summary.Append("alpha_not_255 ").Append(decoded.AlphaNot255.ToString(CultureInfo.InvariantCulture)).Append('\n');
            summary.Append("samples ").Append(rgb.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
            summary.Append("plane_sha256 ").Append(planeSha).Append('\n');
            summary.Append("raw_sha256 ").Append(rawSha).Append('\n');
            summary.Append("plane_equals_raw ").Append(planeSha == rawSha ? "true" : "false").Append('\n');
            summary.Append("diff_from_source ").Append(diffFromSource.ToString(CultureInfo.InvariantCulture)).Append('\n');
        }

        string summaryPath = Path.Combine(outDir, "presets.txt");
        File.WriteAllText(summaryPath, summary.ToString());
        Console.WriteLine($"wrote {summaryPath}");
        return 0;
    }

    /// <summary>
    /// Cold-decode each named codestream and write its RGBA plane, recording a
    /// per-file failure instead of stopping the run.
    /// </summary>
    private static int Decode(string outDir, string[] inputs)
    {
        J2KDecoderConfiguration decoderConfig = new J2KDecoderConfiguration()
            .WithHighestResolution();
        int failed = 0;
        foreach (string path in inputs)
        {
            string name = Path.GetFileName(path);
            try
            {
                FileInfo info = new(path);
                if (!info.Exists)
                {
                    throw new FileNotFoundException("no such file", path);
                }
                if (info.Length > MaxInputBytes)
                {
                    throw new IOException(
                        $"{info.Length} bytes is over the {MaxInputBytes} byte ceiling (sculpt-j2k.codestream-bytes)");
                }

                byte[] encoded = File.ReadAllBytes(path);
                DecodeResult decoded = ColdDecode(encoded, decoderConfig, name);
                File.WriteAllText(
                    Path.Combine(outDir, name + ".cs.rgba.hex"),
                    ToHex(decoded.Plane) + "\n");
                Console.WriteLine(
                    $"{name} bytes {encoded.Length} {decoded.Width}x{decoded.Height} components {decoded.Components} alpha_not_255 {decoded.AlphaNot255} plane_sha256 {Sha256(Rgb(decoded.Plane))}");
            }
            catch (Exception e)
            {
                failed++;
                Console.WriteLine($"{name}: FAIL {e.GetType().Name}: {e.Message}");
            }
        }

        Console.Error.WriteLine($"done, {failed} failures of {inputs.Length}");
        return failed == 0 ? 0 : 1;
    }

    /// <summary>
    /// Run the canvas probe over each input and record what it answered, decoding
    /// nothing. The committed cases under `fixtures/sculpt-j2k/probe-cases/` are
    /// the witness that the refusal path is reached and the accept path is not:
    /// four declare a canvas over the ceiling or a zero canvas, and one declares a
    /// 64x64 canvas the probe must let through. `xtask/src/sculpt_j2k.rs` compares
    /// the report this writes with the committed expectation, so a probe that
    /// stopped refusing, or one that started refusing everything, fails the run
    /// instead of passing quietly.
    /// </summary>
    private static int Refusals(string outDir, string[] inputs)
    {
        StringBuilder report = new();
        foreach (string path in inputs)
        {
            string name = Path.GetFileName(path);
            string outcome;
            try
            {
                FileInfo info = new(path);
                if (info.Length > MaxInputBytes)
                {
                    throw new InvalidDataException(
                        $"{name}: {info.Length} bytes is over the {MaxInputBytes} byte ceiling (sculpt-j2k.codestream-bytes)");
                }

                byte[] encoded = File.ReadAllBytes(path);
                (long width, long height) = RequireDeclaredCanvas(encoded, name);
                outcome = $"passed\t{width}x{height}";
            }
            catch (Exception e)
            {
                // Every refusal is recorded with its type and its message, so the
                // committed expectation pins which refusal each case earns and a
                // case refused for the wrong reason does not match it.
                outcome = $"refused\t{e.GetType().Name}: {e.Message}";
            }

            report.Append(name).Append('\t').Append(outcome).Append('\n');
        }

        File.WriteAllText(Path.Combine(outDir, "refusals.txt"), report.ToString());
        Console.Write(report.ToString());
        return 0;
    }

    /// <summary>
    /// The decode Meshmerizer.cs 669-684 performs on a cold cache and the pixel
    /// read SculptMap.cs 108-116 performs on the result: one RGBA plane, row
    /// major. It also reads the decoder's own interleaved samples from a second
    /// decode, so the caller can check the bitmap conversion changed nothing.
    /// </summary>
    private static DecodeResult ColdDecode(
        byte[] encoded,
        J2KDecoderConfiguration decoderConfig,
        string name)
    {
        // The declared canvas is bounded before anything decodes it. The bound
        // lives in one method the `refusals` step runs as well, so the committed
        // cases witness this path and not a copy of it.
        RequireDeclaredCanvas(encoded, name);

        // Meshmerizer.cs 679 writes `var j2k = J2kImage.FromBytes(...)`; the
        // static type it infers is InterleavedImage, which is what carries
        // `As<SKBitmap>()`, `NumberOfComponents`, `GetPixel` and `BitDepths`.
        InterleavedImage j2k = J2kImage.FromBytes(encoded, decoderConfig)
            ?? throw new InvalidOperationException($"{name}: the decode gave null");
        using SKBitmap idata = j2k.As<SKBitmap>()
            ?? throw new InvalidOperationException($"{name}: As<SKBitmap> gave null");
        if (idata.ColorType != SKColorType.Rgba8888 && idata.ColorType != SKColorType.Rgb888x)
        {
            throw new InvalidOperationException(
                $"{name}: unexpected bitmap colour type {idata.ColorType}");
        }

        int width = idata.Width;
        int height = idata.Height;
        // The canvas is bounded before either plane is allocated, and the sample
        // count is carried as a long so the product cannot overflow silently:
        // both dimensions come from the codestream's own declaration, and a
        // codestream inside the compressed ceiling can declare a canvas far
        // larger than that ceiling suggests.
        long samples = (long)width * height;
        if (samples == 0 || samples > MaxCanvasSamples)
        {
            throw new InvalidDataException(
                $"{name}: the codestream declares {width}x{height} ({samples} samples), over the {MaxCanvasSamples} a plane may declare (sculpt-j2k.canvas-samples)");
        }
        byte[] plane = new byte[checked((int)(samples * 4))];
        int ndx = 0;
        int alphaNot255 = 0;
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                SKColor c = idata.GetPixel(x, y);
                plane[ndx++] = c.Red;
                plane[ndx++] = c.Green;
                plane[ndx++] = c.Blue;
                plane[ndx++] = c.Alpha;
                if (c.Alpha != 255)
                {
                    alphaNot255++;
                }
            }
        }

        using InterleavedImage rawImage = J2kImage.FromBytes(encoded, decoderConfig)
            ?? throw new InvalidOperationException($"{name}: the raw decode gave null");
        int rawComponents = rawImage.NumberOfComponents;
        if (rawComponents < 1 || rawComponents > 4)
        {
            throw new InvalidOperationException(
                $"{name}: {rawComponents} components, outside 1 to 4");
        }
        byte[] raw = new byte[checked((int)(samples * rawComponents))];
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                int[] pixels = rawImage.GetPixel(x, y);
                if (pixels.Length < rawComponents)
                {
                    throw new InvalidOperationException(
                        $"{name}: the raw decode gave {pixels.Length} of {rawComponents} components");
                }
                for (int c = 0; c < rawComponents; c++)
                {
                    raw[(y * width + x) * rawComponents + c] = (byte)pixels[c];
                }
            }
        }

        Console.WriteLine(
            $"{name} raw_components {rawComponents} bitdepths {string.Join(",", rawImage.BitDepths)}");
        return new DecodeResult
        {
            Plane = plane,
            Raw = raw,
            RawComponents = rawComponents,
            Components = j2k.NumberOfComponents,
            AlphaNot255 = alphaNot255,
            Width = width,
            Height = height,
            Bitmap = idata.ColorType.ToString(),
            AlphaType = idata.AlphaType.ToString(),
        };
    }

    private sealed class DecodeResult
    {
        public required byte[] Plane { get; init; }

        public required byte[] Raw { get; init; }

        public required int RawComponents { get; init; }

        public required int Components { get; init; }

        public required int AlphaNot255 { get; init; }

        public required int Width { get; init; }

        public required int Height { get; init; }

        public required string Bitmap { get; init; }

        public required string AlphaType { get; init; }
    }

    /// <summary>
    /// The repository's standard 64x64 sculpt pattern, as
    /// tools/jolt-config-oracle/SculptOracle.cs 130-144 builds it.
    /// </summary>
    private static SKBitmap Pattern()
    {
        SKBitmap bitmap = new(Width, Height, SKColorType.Rgba8888, SKAlphaType.Opaque);
        for (int y = 0; y < Height; y++)
        {
            for (int x = 0; x < Width; x++)
            {
                byte r = (byte)((x * 17 + y * 3) & 255);
                byte g = (byte)((y * 13 + 40) & 255);
                byte b = (byte)((x * 5 + y * 7 + 9) & 255);
                bitmap.SetPixel(x, y, new SKColor(r, g, b, 255));
            }
        }
        return bitmap;
    }

    private static byte[] RgbOf(SKBitmap bitmap)
    {
        byte[] rgb = new byte[bitmap.Width * bitmap.Height * 3];
        int ndx = 0;
        for (int y = 0; y < bitmap.Height; y++)
        {
            for (int x = 0; x < bitmap.Width; x++)
            {
                SKColor c = bitmap.GetPixel(x, y);
                rgb[ndx++] = c.Red;
                rgb[ndx++] = c.Green;
                rgb[ndx++] = c.Blue;
            }
        }
        return rgb;
    }

    /// <summary>Drop the alpha of an interleaved RGBA plane, keeping R, G, B.</summary>
    private static byte[] Rgb(byte[] rgba) => DropAlpha(rgba);

    private static byte[] RawToRgb(byte[] raw, int components)
    {
        if (components == 3)
        {
            return raw;
        }
        if (components != 4)
        {
            throw new InvalidOperationException($"{components} components, not 3 or 4");
        }
        return DropAlpha(raw);
    }

    private static byte[] DropAlpha(byte[] interleaved)
    {
        byte[] rgb = new byte[interleaved.Length / 4 * 3];
        for (int i = 0; i < rgb.Length; i++)
        {
            rgb[i] = interleaved[i / 3 * 4 + i % 3];
        }
        return rgb;
    }

    /// <summary>
    /// The canvas a codestream declares, against its ceiling, refused before any
    /// decoder allocates. The check below the decode bounds the tool's own two
    /// planes, but by then CoreJ2K has already allocated whatever the codestream
    /// declared, and a stream inside the 64 MiB input ceiling can declare a
    /// canvas far larger than that ceiling suggests: JPEG 2000 dimensions are
    /// 32-bit, so a few hundred bytes of header can declare a gigapixel image.
    /// The Rust side of the same run probes and checks before it parses; this
    /// puts the C# side in the same order, so the ceiling limits the decoder's
    /// allocation and not only the planes this program holds.
    /// </summary>
    /// <remarks>
    /// Two tests, in this order, and the split is about overflow: a dimension is
    /// 32-bit unsigned, so two of them can multiply past a long, and the product
    /// is only taken out once both dimensions are known to sit under the ceiling,
    /// where it cannot. The first branch therefore refuses a zero canvas and an
    /// over-long dimension without multiplying, and the second refuses a canvas
    /// whose area is over the ceiling with a true count.
    /// </remarks>
    private static (long Width, long Height) RequireDeclaredCanvas(byte[] data, string name)
    {
        (long declaredWidth, long declaredHeight) = DeclaredCanvas(data, name);
        if (declaredWidth == 0
            || declaredHeight == 0
            || declaredWidth > MaxCanvasSamples
            || declaredHeight > MaxCanvasSamples)
        {
            throw new InvalidDataException(
                $"{name}: the codestream declares {declaredWidth}x{declaredHeight}, a zero canvas or one side over the {MaxCanvasSamples} samples a plane may declare (sculpt-j2k.canvas-samples)");
        }

        long declaredSamples = declaredWidth * declaredHeight;
        if (declaredSamples > MaxCanvasSamples)
        {
            throw new InvalidDataException(
                $"{name}: the codestream declares {declaredWidth}x{declaredHeight} ({declaredSamples} samples), over the {MaxCanvasSamples} a plane may declare (sculpt-j2k.canvas-samples)");
        }

        return (declaredWidth, declaredHeight);
    }

    /// <summary>
    /// The canvas a codestream declares, read out of its SIZ marker segment and
    /// nothing else, so the ceiling can be applied before a decoder allocates.
    /// Both numbers come from the input, so every read is bounds-checked and
    /// anything unexpected is refused rather than guessed at.
    /// </summary>
    /// <remarks>
    /// The walk covers the two shapes this tool actually sees: the three preset
    /// files the oracle itself encodes are JP2 containers whose codestream sits
    /// in a `jp2c` box, and the pin's stock textures are bare codestreams that
    /// start with SOC. A marker segment other than SOC carries its length right
    /// after the marker, so the walk can step over it without decoding it.
    /// </remarks>
    private static (long Width, long Height) DeclaredCanvas(byte[] data, string name)
    {
        int position = CodestreamStart(data, name);
        while (position + 2 <= data.Length)
        {
            if (data[position] != 0xFF)
            {
                throw new InvalidDataException(
                    $"{name}: the byte at {position} is not 0xFF, so this is not a JPEG 2000 codestream");
            }

            byte marker = data[position + 1];
            // SOC carries no length; the first segment follows it.
            if (marker == 0x4F)
            {
                position += 2;
                continue;
            }

            if (position + 4 > data.Length)
            {
                throw new InvalidDataException(
                    $"{name}: the marker segment header at {position} runs past the end of the input");
            }

            long length = ReadBE16(data, position + 2);
            if (length < 2 || length > data.Length - position - 2)
            {
                throw new InvalidDataException(
                    $"{name}: the segment at {position} declares {length} bytes, which does not fit the input");
            }

            if (marker == 0x51)
            {
                // SIZ: Lsiz, then Rsiz, then Xsiz and Ysiz, each four bytes big
                // endian, so Xsiz starts six bytes past the marker and Ysiz ten.
                if (length < 12 || position + 14 > data.Length)
                {
                    throw new InvalidDataException(
                        $"{name}: the SIZ segment at {position} declares {length} bytes, too few to hold a canvas");
                }

                return (ReadBE32(data, position + 6), ReadBE32(data, position + 10));
            }

            position += (int)(2 + length);
        }

        throw new InvalidDataException(
            $"{name}: no SIZ marker segment before the end of the input, so the canvas it declares is unknown");
    }

    /// <summary>
    /// Where the codestream starts: past the `jp2c` box of a JP2 file, or at byte
    /// zero when the input is a bare codestream. Only box headers are walked, and
    /// a box whose declared length runs past the input is refused rather than
    /// followed.
    /// </summary>
    private static int CodestreamStart(byte[] data, string name)
    {
        // The JP2 signature box: length 12, type "jP  ", then four hash bytes.
        if (data.Length < 12
            || data[0] != 0x00
            || data[1] != 0x00
            || data[2] != 0x00
            || data[3] != 0x0C
            || data[4] != 0x6A
            || data[5] != 0x50
            || data[6] != 0x20
            || data[7] != 0x20)
        {
            return 0;
        }

        int position = 12;
        while (position + 8 <= data.Length)
        {
            long length = ReadBE32(data, position);
            if (length == 1)
            {
                throw new InvalidDataException(
                    $"{name}: the JP2 box at {position} uses the 64-bit length, which this probe does not walk");
            }

            if (length == 0)
            {
                // A zero length runs the box to the end of the file.
                length = data.Length - position;
            }

            if (length < 8 || length > data.Length - position)
            {
                throw new InvalidDataException(
                    $"{name}: the JP2 box at {position} declares {length} bytes, which cannot fit the input");
            }

            if (data[position + 4] == (byte)'j'
                && data[position + 5] == (byte)'p'
                && data[position + 6] == (byte)'2'
                && data[position + 7] == (byte)'c')
            {
                return position + 8;
            }

            position += (int)length;
        }

        throw new InvalidDataException(
            $"{name}: a JP2 file with no jp2c box, so there is no codestream to bound");
    }

    private static long ReadBE16(byte[] data, int offset) =>
        ((long)data[offset] << 8) | data[offset + 1];

    private static long ReadBE32(byte[] data, int offset) =>
        ((long)data[offset] << 24)
        | ((long)data[offset + 1] << 16)
        | ((long)data[offset + 2] << 8)
        | data[offset + 3];

    private static string Sha256(byte[] data) => Convert.ToHexString(SHA256.HashData(data));

    private static string First4(byte[] data) =>
        BitConverter.ToString(data, 0, 4).Replace("-", "", StringComparison.Ordinal);

    private static string ToHex(byte[] data) => Convert.ToHexString(data).ToLowerInvariant();
}