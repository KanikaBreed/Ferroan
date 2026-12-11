// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using SkiaSharp;
using Nini.Config;
using OpenSim.Region.CoreModules.Scripting.VectorRender;

namespace Ferroan.VectorRenderOracle;

/// <summary>
/// What the pinned <c>VectorRenderModule</c> does with a draw list and its extra
/// parameters, recorded for <c>crates/ferroan-modules</c> (Q602, P5.61).
///
/// <para>
/// The recording is the pin's own code at the revision in
/// <c>docs/REFERENCES.md</c>: <c>Draw</c> (290-489) through its public entry
/// point <c>ConvertData</c> (135-138), which is what gives the clamped
/// <c>Size</c> and <c>IsReuseable</c> without reproducing anything; the private
/// static <c>ParseColor</c> (190-203) and the private static field
/// <c>s_namedColors</c> (213-216), reached by reflection; the private
/// <c>parseIntParam</c> (491-506), reached by reflection; and the private
/// <c>GDIDraw</c> (558-933), reached by reflection over a canvas this program
/// builds.
/// </para>
///
/// <para>
/// <strong>What is reproduced, and why.</strong> <c>Draw</c> builds its
/// <c>SKBitmap</c> and <c>SKCanvas</c> at 442-453 and disposes them at 485-487,
/// and the only bytes that leave the method are the J2K codestream (469), so
/// the pre-encode bitmap is not observable from a return value. This program
/// therefore rebuilds 442-454 itself: the bitmap at the size the pin reports,
/// the clear of 439-453, and the private <c>GDIDraw</c>. The clear colour is
/// the pin's, because <c>bgColor</c> comes from the reflected <c>ParseColor</c>
/// and the clear runs in <c>SKCanvas</c>. The <em>alpha</em> clamp (363-384) has
/// no accessor, no static and no method to invoke — <c>parseIntParam</c> is the
/// only reachable piece of it and returns the raw parse, not the clamp — so the
/// clamp arithmetic is transcribed here, line for line from 363-384, and the
/// transcription is recorded with every case as <c>harness</c>. One thing keeps
/// that from being a round trip: the transcribed width and height are checked
/// against the size the pin's own <c>ConvertData</c> returned
/// (<c>parse_crosscheck</c>, and the recording fails when they disagree). The
/// transcribed alpha is checked against the port's own twice over: the replay's
/// walk test compares its parsed alpha and background colour with the recorded
/// <c>harness</c> values for every case it walks, and <c>DrawBitmap</c> builds
/// the clear colour from this transcription while the replay rebuilds its own
/// from the port's, so the bitmap's digest agreeing is both that
/// <c>SKCanvas.Clear</c> reproduces <c>tiny_skia</c>'s fill for whatever colour
/// each side computed and that the two transcriptions of 363-384 agree. Neither
/// is checked against the pin: the clamp has no pin-side observable in this
/// row, the only carrier of the alpha being the J2K codestream at 469.
/// </para>
///
/// <para>
/// The revision is bound to the sources instead of passed through:
/// <see cref="ReferenceMismatch"/> requires the <c>--revision</c> argument, the
/// pin <c>docs/REFERENCES.md</c> records and the <c>HEAD</c> of the checkout
/// <c>FerroanRef</c> names — the root baked into this assembly at build time —
/// to be one and the same revision, and the root to be absolute.
/// </para>
///
/// <para>
/// The font is the one both sides name, and the file is committed beside the
/// fixture. The pin resolves a font by family name
/// (<c>m_fontName</c> at 99, read from <c>[VectorRender] font_name</c> at 227,
/// then <c>SKTypeface.FromFamilyName</c> at 583), and its default is
/// <c>Arial</c>, which this host does not have. The manager's instruction of
/// 10 December 2026 is that both sides use DejaVu Sans, and that the pin's side
/// is set through the configuration key rather than by writing the field, so
/// every module here is built by <c>Initialise</c> over an INI source whose
/// <c>[VectorRender]</c> section names that family. The family the module holds
/// afterwards is recorded beside <c>fonts/DejaVuSans.ttf</c> under the fixture
/// directory, the typeface built from that file, and the file's SHA-256 and
/// size, so the Rust side opens the same file and the recording carries the
/// proof that 227 answered. What the host's fontconfig resolves for a family
/// is a fact about the host and not about the pin, so no part of the recording
/// is read from it; the culture is forced to the invariant one at the top of
/// <see cref="Main"/> for the same reason, and D184 records the divergence the
/// forcing keeps out of the recording.
/// </para>
/// </summary>
static class Program
{
    const string Fixture = "draw.json";

    /// <summary>The font family both sides name (the manager's answer of 10 December 2026).</summary>
    const string FontFamily = "DejaVu Sans";

    /// <summary>
    /// The committed file under <c>fixtures/vector-render/fonts</c> that
    /// carries that family. The recording names this file and its digest
    /// rather than whatever the host's fontconfig resolves, so the recording
    /// is the same on every host.
    /// </summary>
    const string FontFile = "DejaVuSans.ttf";

    /// <summary>
    /// The largest bitmap whose pixels are recorded in full. Above it only the
    /// SHA-256 of the raw rows is recorded, because a 2048-edge case is a clamp
    /// test and its bitmap is the clear colour.
    /// </summary>
    const int FullPixelLimit = 4096;

    static int Main(string[] args)
    {
        // The recording is defined at the invariant culture, and the culture is
        // forced here rather than inherited from the caller's shell. `Draw`
        // lowercases the extra parameters at 304 and `parseIntParam` parses at
        // 495 under CultureInfo.CurrentCulture, and D184 measures the answers
        // parting there: under en-US `WİDTH:16` folds to `width:16` and is
        // honoured, and under the invariant culture U+0130 is left alone and
        // the case answers the 256 default. The fixture is the invariant
        // recording, so forcing the culture is what makes the same commit
        // verify under an en-US shell, under a POSIX shell and on the CI
        // runner alike, instead of recording whatever locale the host had.
        // This answers D184's open question: the oracle names the culture it
        // runs under rather than recording the empty one the host happened to
        // have.
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.DefaultThreadCurrentUICulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentUICulture = CultureInfo.InvariantCulture;

        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: VectorRenderOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }

        string mismatch = ReferenceMismatch(args[3]);
        if (mismatch != null)
        {
            Console.Error.WriteLine("vector-render: " + mismatch);
            return 2;
        }

        string path = Path.GetFullPath(Path.Combine(args[1], Fixture));
        Dictionary<string, object> fixture;
        try
        {
            fixture = Build(args[3], args[1]);
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("vector-render: " + error);
            return 1;
        }
        string json = JsonSerializer.Serialize(fixture, new JsonSerializerOptions { WriteIndented = true })
            .ReplaceLineEndings("\n") + "\n";

        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"vector-render: missing fixture {path}");
                return 1;
            }
            if (File.ReadAllText(path).ReplaceLineEndings("\n") != json)
            {
                Console.Error.WriteLine("vector-render: fixture differs from the pinned observation");
                return 1;
            }
        }

        Console.WriteLine(
            $"vector-render: {((List<object>)fixture["cases"]).Count} draw cases, "
            + $"{((List<object>)fixture["int_params"]).Count} integer reads and "
            + $"{((List<object>)fixture["colour_cases"]).Count} colour reads {args[0]} passed");
        return 0;
    }

    // ------------------------------------------------------- revision binding

    /// <summary>
    /// Why the revision the caller named is not the one this observation was
    /// built from, or <see langword="null"/> when it is.
    /// </summary>
    static string ReferenceMismatch(string revision)
    {
        string root = typeof(Program).Assembly
            .GetCustomAttributes<AssemblyMetadataAttribute>()
            .FirstOrDefault(attribute => attribute.Key == "FerroanRef")?.Value;
        if (string.IsNullOrEmpty(root))
        {
            return "the assembly carries no FerroanRef metadata; build it from the project, not a copied output";
        }
        if (!Path.IsPathFullyQualified(root))
        {
            return $"the reference root {root} is not an absolute path";
        }
        string pin;
        try
        {
            pin = ReferencePins.Revision("OpenSim-Tranquillity");
        }
        catch (Exception error)
        {
            return error.Message;
        }
        if (revision != pin)
        {
            return $"--revision {revision} is not the pin docs/REFERENCES.md records for OpenSim-Tranquillity, {pin}";
        }
        string checkout = Path.Combine(root, "OpenSim-Tranquillity");
        if (!Directory.Exists(checkout))
        {
            return $"the reference root names no OpenSim-Tranquillity checkout at {checkout}";
        }
        string head = Git(checkout, "rev-parse", "HEAD");
        if (head == null)
        {
            return $"could not read the revision of {checkout}";
        }
        return head == pin
            ? null
            : $"{checkout} is at {head}, so the sources compiled are not the pin {pin} this fixture would be labelled with";
    }

    static string Git(string directory, params string[] arguments)
    {
        try
        {
            var start = new ProcessStartInfo("git", arguments)
            {
                WorkingDirectory = directory,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                UseShellExecute = false,
            };
            using var process = Process.Start(start);
            if (process == null)
            {
                return null;
            }
            string output = process.StandardOutput.ReadToEnd();
            process.WaitForExit();
            return process.ExitCode == 0 ? output.Trim() : null;
        }
        catch (Exception)
        {
            return null;
        }
    }

    // ------------------------------------------------------------- the fixture

    /// <summary>One draw case: the draw list and the extra parameters a script would pass.</summary>
    sealed record Case(string Name, string Data, string Extra);

    static Dictionary<string, object> Build(string revision, string directory)
    {
        var module = NewModule();
        var parseIntParam = PrivateMethod(typeof(VectorRenderModule), "parseIntParam", typeof(string));
        var parseColor = PrivateMethod(typeof(VectorRenderModule), "ParseColor", typeof(string), typeof(SKColor));
        var gdiDraw = PrivateMethod(typeof(VectorRenderModule), "GDIDraw",
            typeof(string), typeof(SKCanvas), typeof(char), typeof(bool).MakeByRefType());
        if (!gdiDraw.IsPrivate)
        {
            throw new InvalidOperationException("GDIDraw is no longer private; the recording path changed");
        }

        var fixture = new Dictionary<string, object>
        {
            ["pin"] = revision,
            ["sources"] = new List<string>
            {
                "Source/OpenSim.Region.CoreModules/Scripting/VectorRender/VectorRenderModule.cs",
                "Source/OpenSim.Region.CoreModules/Scripting/DynamicTexture/DynamicTexture.cs",
            },
            ["culture"] = CultureInfo.CurrentCulture.Name,
            ["font"] = FontRecord(module, directory),
            ["formats"] = FormatRecords(Path.Combine(directory, "formats")),
            ["int_params"] = IntParams(parseIntParam),
            ["named_colors"] = NamedColors(),
            ["colour_cases"] = ColourCases(parseColor),
            ["cases"] = Cases(module, parseIntParam, parseColor, gdiDraw),
        };
        return fixture;
    }

    /// <summary>
    /// The ten files under <c>fixtures/vector-render/formats</c>, decoded by the
    /// pin's own <c>SKImage.FromEncodedData</c> (1020).
    ///
    /// <para>
    /// Six are the inputs <c>crates/ferroan-modules/src/draw/image.rs</c> decodes
    /// and four are the negative controls D187's measurement used: a PNG cut in
    /// half, a text file, a hand-built baseline TIFF and a hand-built WBMP body.
    /// The six were written by <c>image</c> 0.25.10's own encoders, so a
    /// Ferroan-only test over them round trips the crate under test; this is the
    /// observation that test is compared against, and the four negatives are what
    /// prove it can answer no. <c>color_type</c> and <c>alpha_type</c> are
    /// recorded because Skia holds <c>Bgra8888</c> and reports <c>Opaque</c> for
    /// the two formats whose decoder carries no alpha channel, so the Rust side
    /// states the order it converts from rather than assuming one.
    /// </para>
    /// </summary>
    static List<object> FormatRecords(string directory)
    {
        if (!Directory.Exists(directory))
        {
            throw new InvalidOperationException($"no format inputs under {directory}");
        }
        var records = new List<object>();
        string[] files = Directory.GetFiles(directory, "*.bin");
        Array.Sort(files, StringComparer.Ordinal);
        foreach (string file in files)
        {
            byte[] bytes = File.ReadAllBytes(file);
            string name = Path.GetFileNameWithoutExtension(file);
            var record = new Dictionary<string, object>
            {
                ["name"] = name,
                ["bytes"] = bytes.Length,
                ["sha256"] = Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant(),
            };
            using (SKImage image = SKImage.FromEncodedData(bytes))
            {
                if (image is null)
                {
                    record["decoded"] = null;
                    records.Add(record);
                    continue;
                }
                using SKBitmap bitmap = SKBitmap.FromImage(image);
                byte[] pixels = bitmap.Bytes;
                int rowBytes = bitmap.RowBytes;
                if (rowBytes != bitmap.Width * 4 || pixels.Length != rowBytes * bitmap.Height)
                {
                    throw new InvalidOperationException(
                        $"{name}: the decoded bitmap is {bitmap.Width}x{bitmap.Height} "
                        + $"with a {rowBytes}-byte row and {pixels.Length} bytes");
                }
                record["decoded"] = $"{bitmap.Width}x{bitmap.Height}";
                record["color_type"] = bitmap.ColorType.ToString();
                record["alpha_type"] = bitmap.AlphaType.ToString();
                record["row_bytes"] = rowBytes;
                record["pixels"] = Convert.ToBase64String(pixels);
            }
            records.Add(record);
        }
        return records;
    }

    /// <summary>
    /// A module whose font came through the pin's own configuration read.
    ///
    /// <para>
    /// The manager's instruction of 10 December 2026 is that the pin's side is
    /// set through <c>[VectorRender] font_name</c> — the key <c>Initialise</c>
    /// reads at 227 — and not by writing the field, so this builds an INI
    /// source over one section and calls <c>Initialise</c>. That also builds the
    /// outbound URL filter at 233 from the same source; with no <c>[Network]</c>
    /// section that filter takes the shipped default blacklist
    /// (<c>OutboundUrlFilter.cs</c> 137-139) and looks no host up, because the
    /// exception list is empty and the refresh interval therefore never fires.
    /// </para>
    /// </summary>
    static VectorRenderModule NewModule()
    {
        var module = new VectorRenderModule();
        var source = new IniConfigSource(
            new StringReader($"[VectorRender]\nfont_name = {FontFamily}\n"));
        module.Initialise(source);
        return module;
    }

    /// <summary>
    /// The family the module holds after <c>Initialise</c> ran. This is the
    /// proof that 227 answered rather than the field being poked: a module that
    /// never ran <c>Initialise</c>, or an INI whose section or key did not
    /// match, still holds <c>Arial</c> from 99.
    /// </summary>
    static string ModuleFamily(VectorRenderModule module)
    {
        var field = typeof(VectorRenderModule).GetField("m_fontName", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("VectorRenderModule has no m_fontName");
        return (string)field.GetValue(module);
    }

    static MethodInfo PrivateMethod(Type type, string name, params Type[] parameters)
    {
        return type.GetMethod(name, BindingFlags.Instance | BindingFlags.Static | BindingFlags.NonPublic,
                binder: null, types: parameters, modifiers: null)
            ?? throw new InvalidOperationException($"{type.Name}.{name}({string.Join(", ", parameters.Select(p => p.Name))}) was not found");
    }

    /// <summary>
    /// The font record: the family both sides name, the family the module holds
    /// after the pin's own configuration read answered, and the committed file
    /// beside the fixture that carries the family, with the typeface built from
    /// that file and the file's SHA-256 and size.
    ///
    /// <para>
    /// The file is read from the fixture directory, not from fontconfig: what
    /// a host's fontconfig resolves for a family is a fact about the host and
    /// not about the pin, and a recording that carried it named an absolute
    /// host path no other host's font directory can match, over a font state
    /// the repository does not control. The committed file is the one file
    /// both sides can name, the typeface is built from it, so the recorded
    /// family is a property of the file and not of the machine, and the Rust
    /// replay opens the same file and compares the digest it records. The
    /// first-pass review of 11 December 2026 is what settled this: with the
    /// culture forced at the top of <see cref="Main"/> and the file committed,
    /// nothing in the recording is read from the host.
    /// </para>
    /// </summary>
    static Dictionary<string, object> FontRecord(VectorRenderModule module, string directory)
    {
        var record = new Dictionary<string, object>
        {
            ["family"] = FontFamily,
            ["module_family"] = ModuleFamily(module),
        };
        string committed = Path.Combine(directory, "fonts", FontFile);
        if (!File.Exists(committed))
        {
            throw new InvalidOperationException(
                $"the committed font {committed} is missing; the recording names the file both sides use");
        }
        byte[] bytes = File.ReadAllBytes(committed);
        // The collection index overload with index 0: DejaVuSans.ttf is one
        // face, not a TrueType collection.
        using (var typeface = SKTypeface.FromFile(committed, 0))
        {
            string family = typeface?.FamilyName;
            if (family != FontFamily)
            {
                throw new InvalidOperationException(
                    $"the committed font reports the family {family ?? "<null>"}, not {FontFamily}");
            }
            record["typeface_family"] = family;
        }
        record["path"] = $"fonts/{FontFile}";
        record["sha256"] = Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant();
        record["size_bytes"] = bytes.Length;
        return record;
    }

    /// <summary>
    /// <c>parseIntParam</c> (491-506) over the spellings the parameter strings
    /// reach: the decimal forms, the signs, the separators and whitespace .NET
    /// refuses, the empty string, and the overflow that throws rather than
    /// formatting. The pin answers <c>-1</c> for every one of those it refuses.
    /// </summary>
    static List<object> IntParams(MethodInfo parseIntParam)
    {
        string[] texts =
        [
            "256", "0", "1", "-1", "-0", "+7", "0007", " 7 ", "\t7", "7 ", " 7",
            "7\n",
            // The narrow set's remaining three code points. The recording had
            // U+0009, U+000A and U+0020 and never U+000B-U+000D, so the
            // assertions `crates/ferroan-modules/src/draw/dotnet.rs` makes for
            // U+000B and U+000C rested on another crate's probe; with these
            // three, every code point `Convert.ToInt32` allows is recorded.
            "\u000b" + "7", "\u000c" + "7", "\u000d" + "7",
            "7\0", "7 \0", "\07", "", " ", "abc", "1.5", "1e3", "0x10", "1,024",
            "1_000", "+", "-", "--1", "2147483647", "2147483648", "-2147483648", "-2147483649",
            "99999999999999999999", "５", "１２", "7.0",
            // The whitespace `Convert.ToInt32` refuses and `string.Trim`
            // removes. Every character here is already probed in
            // `crates/ferroan-services/src/dotnet.rs`'s own test on the .NET 10
            // the pin ships, so the pin's answer is known before regeneration.
            "\u0085" + "7", "\u00a0" + "7", "7" + "\u00a0",
            "\u2007" + "7", "\u2028" + "7", "\u3000" + "7",
            "\ufeff" + "7", "\u200b" + "7", "\u00a07\u00a0",
            // A NUL is accepted only at the end and only after whitespace, so
            // whitespace after a NUL refuses the text. The recorded set had
            // "7\0" and "7 \0", both ending in a NUL, and so did not pin the
            // order the two are stripped in.
            "7\0 ", "7\0\t", "\0 ", "\t\0 7", "\u00a0\0 7",
        ];
        var module = NewModule();
        var list = new List<object>();
        foreach (string text in texts)
        {
            object result;
            try
            {
                result = parseIntParam.Invoke(module, [text]);
            }
            catch (TargetInvocationException error)
            {
                result = "threw: " + error.InnerException?.GetType().Name;
            }
            list.Add(new Dictionary<string, object> { ["text"] = text, ["result"] = result });
        }
        return list;
    }

    /// <summary>
    /// The dictionary <c>s_namedColors</c> (213-216) builds: every public static
    /// <c>SKColor</c> field of <c>SKColors</c>, keyed by name and compared
    /// ignoring case. The module reflects over it at run time, so this reads the
    /// same dictionary rather than rebuilding the list.
    /// </summary>
    static Dictionary<string, object> NamedColors()
    {
        var field = typeof(VectorRenderModule)
            .GetField("s_namedColors", BindingFlags.Static | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("VectorRenderModule has no s_namedColors");
        var table = field.GetValue(null)
            as System.Collections.IDictionary
            ?? throw new InvalidOperationException("s_namedColors is not a dictionary");
        var record = new Dictionary<string, object>();
        foreach (System.Collections.DictionaryEntry entry in table)
        {
            var color = (SKColor)entry.Value;
            record[(string)entry.Key] = Hex(color);
        }
        return record;
    }

    /// <summary>
    /// <c>ParseColor</c> (190-203) over the values a <c>bgcolor</c> or a
    /// <c>PenColour</c> can carry: hex in both widths, the high-bit forms that
    /// wrap, a named colour, an unknown name, the empty string and the
    /// whitespace around one. Both defaults are recorded, because the
    /// <c>bgcolor</c> branch passes <c>SKColors.White</c> (394) and
    /// <c>PenColour</c> passes <c>SKColors.Black</c> (914).
    /// </summary>
    static List<object> ColourCases(MethodInfo parseColor)
    {
        string[] values =
        [
            "FF0000", "ff0000", "FFFF0000", "80FF0000", "FFFFFFFF", "00000000", "80000000",
            "FFFFFFFFF", "100000000", "-FF", "+FF", "0x10", "", " ", "  red  ", "red", "RED",
            "RebeccaPurple", "Transparent", "NotAColour", "White", "white", "0",
            "ff\0", "00000000ff", "7fffffff", "0000000",
            // `ParseColor` reads hex at 193 under `NumberStyles.HexNumber`,
            // whose whitespace is the narrow set, and reads the name at 199 with
            // `value.Trim()`, whose is the wide one. A value that is whitespace
            // only outside the six therefore fails the hex read, is trimmed to a
            // bare `ff` or `red`, misses the dictionary and answers the default.
            // U+FEFF and U+200B are left out: whether `Char.IsWhiteSpace` counts
            // them decides the name path and nothing here probes it.
            "\u00a0" + "ff", "ff" + "\u00a0", "\u2007" + "ff",
            // The hex route's allowed side. The colour reads above carry
            // narrow-set whitespace only around a name, and wide-set
            // whitespace around hex digits, so no read puts a narrow-set
            // whitespace in front of hex digits; the U+000B hex assertion
            // `crates/ferroan-modules/src/draw/dotnet.rs` makes rested on
            // another crate's probe. This is the pin's answer for that edge.
            "\u000b" + "ff",
            "\u3000" + "red", "red" + "\u3000",
            // The same question on the name path, which is `value.Trim()` at
            // 199: a value carrying U+FEFF or U+200B around a name answers Red
            // if `Char.IsWhiteSpace` counts them and the default if it does not.
            "\u0085" + "red", "red" + "\u0085",
            "\uFEFF" + "red", "red" + "\uFEFF",
            "\u200B" + "red", "red" + "\u200B",
            // The two non-ASCII names `crates/ferroan-modules/src/draw/named_colours.rs`
            // asserts. Recording them is what turns those two assertions from
            // expectations into a comparison: `StringComparer.OrdinalIgnoreCase`
            // over `s_namedColors` answers neither, while a fold through
            // `char::to_uppercase` sends U+0131 to U+0049 and U+017F to U+0053
            // and would match both Indigo and Snow, which the dictionary holds.
            "\u0131" + "ndigo", "\u017F" + "now",
        ];
        SKColor[] defaults = [SKColors.White, SKColors.Black];
        var list = new List<object>();
        foreach (string value in values)
        {
            foreach (SKColor defaultColor in defaults)
            {
                object result;
                try
                {
                    result = Hex((SKColor)parseColor.Invoke(null, [value, defaultColor]));
                }
                catch (TargetInvocationException error)
                {
                    result = "threw: " + error.InnerException?.GetType().Name;
                }
                list.Add(new Dictionary<string, object>
                {
                    ["value"] = value,
                    ["default"] = Hex(defaultColor),
                    ["color"] = result,
                });
            }
        }
        return list;
    }

    /// <summary>
    /// A colour as <c>new SKColor((uint)hex)</c> (390) spells it: 0xAARRGGBB
    /// with straight, not premultiplied, components.
    /// </summary>
    static string Hex(SKColor color) => "0x"
        + (((uint)color.Alpha << 24) | ((uint)color.Red << 16) | ((uint)color.Green << 8) | color.Blue)
            .ToString("X8");

    /// <summary>
    /// The draw cases. Every one runs the pin's public <c>ConvertData</c>, which
    /// is <c>Draw</c> (135-138), and then the rebuilt 442-454 over the same
    /// module, so the size in <c>pin</c> and the size in <c>harness</c> come
    /// from two different routes and have to agree.
    /// </summary>
    static List<object> Cases(VectorRenderModule module, MethodInfo parseIntParam,
        MethodInfo parseColor, MethodInfo gdiDraw)
    {
        Case[] cases =
        [
            // The defaults, and the whitespace and case forms of them.
            new("default", "", ""),
            new("default_whitespace", "", "   "),
            new("uppercase", "", "WIDTH:16"),
            // U+0130, the one Latin code point whose lowercase is a special
            // casing rule rather than a simple mapping: .NET's `string.ToLower`
            // maps it code point by code point and cannot change the length,
            // while Rust's `str::to_lowercase` expands it to U+0069 U+0307.
            // Whether the pin folds it to `i` and so honours `WİDTH:16` is a
            // question about 304, and the recording answers it.
            new("latin_cap_i_with_dot", "", "W\u0130DTH:16"),
            new("spaces_around", "", "  width:16 , height:12  "),
            new("empty_pairs", "", ",,"),
            new("unknown_key", "", "foo:bar"),
            new("colon_only", "", ":16"),
            // The width and height clamps, at and past both edges.
            new("width_only", "", "width:64"),
            new("height_only", "", "height:32"),
            new("both", "", "width:16,height:12"),
            new("width_min", "", "width:1"),
            new("width_zero", "", "width:0"),
            new("width_negative", "", "width:-5"),
            new("width_max", "", "width:2048"),
            new("width_over", "", "width:5000"),
            new("height_over", "", "height:99999"),
            new("width_not_a_number", "", "width:abc"),
            new("width_empty_value", "", "width:"),
            new("width_three_parts", "", "width:16:8"),
            new("width_leading_zeroes", "", "width:0016"),
            new("width_signed", "", "width:+16"),
            new("width_grouped", "", "width:1,024"),
            // The alpha clamp, including the no-alpha-component form.
            new("alpha_half", "", "alpha:128"),
            // The rest of the range the clamp lets through, so the clear is
            // measured over more than three alphas. Each clears at a different
            // premultiply rounding, and three carry a non-opaque background,
            // which 439-440 resolves to the background's own alpha.
            new("alpha_one", "", "alpha:1"),
            new("alpha_one_translucent_bg", "", "alpha:1,bgcolor:80FF0000"),
            new("alpha_127", "", "alpha:127"),
            new("alpha_129", "", "alpha:129"),
            new("alpha_200", "", "alpha:200"),
            new("alpha_200_translucent_bg", "", "alpha:200,bgcolor:4000FF80"),
            new("alpha_254", "", "alpha:254"),
            new("alpha_254_translucent_bg", "", "alpha:254,bgcolor:FF00FF00"),
            // `string.Trim` at 304 is `Char.IsWhiteSpace`, and whether that
            // counts U+FEFF and U+200B decides whether a pair carrying them is
            // read at all. The pin's public `ConvertData` size makes it
            // observable: a trimmed `width:16` answers 16 and an untrimmed one
            // answers 256, because the pair no longer starts with "width" and the
            // walk skips it. U+0085 is in Unicode's White_Space property, so it
            // is the control that says the harness works at all.
            new("nel_pair", "", "\u0085" + "width:16"),
            new("feff_pair", "", "\uFEFF" + "width:16"),
            new("zwsp_pair", "", "\u200B" + "width:16"),
            new("feff_pair_trailing", "", "width:16" + "\uFEFF"),
            new("feff_both_edges", "", "\uFEFF" + "width:16,height:12" + "\uFEFF"),
            // The control separators U+001C-U+001F and U+180E are the family an
            // older .NET Framework reading of `Char.IsWhiteSpace` counted beyond
            // Unicode's White_Space property. Measured on .NET 10.0.114, the
            // runtime the pin ships: `IsWhiteSpace` answers false for each and
            // `Trim` leaves it, so the port's written-out set is the property and
            // these three answer the 256 default like the U+FEFF and U+200B
            // pairs. The cases are here so a future pin-side change to the
            // predicate turns the recording red instead of passing silently;
            // docs/found/Q602.md carries the measurement.
            new("file_sep_pair", "", "\u001C" + "width:16"),
            new("unit_sep_pair", "", "\u001F" + "width:16"),
            new("mongolian_sep_pair", "", "\u180E" + "width:16"),
            new("alpha_zero", "", "alpha:0"),
            new("alpha_negative", "", "alpha:-5"),
            new("alpha_over", "", "alpha:300"),
            new("alpha_not_a_number", "", "alpha:abc"),
            new("alpha_false", "", "alpha:false"),
            new("alpha_false_upper", "", "alpha:FALSE"),
            new("alpha_false_translucent_bg", "", "alpha:false,bgcolor:80FF0000"),
            new("alpha_false_opaque_bg", "", "alpha:false,bgcolor:FFFF0000"),
            new("setalpha", "", "setalpha"),
            new("setalpha_upper", "", "SETALPHA"),
            // The background colour, by hex, by name and by an unknown name.
            new("bgcolor_hex", "", "bgcolor:FF0000"),
            new("bgcolor_hex_full", "", "bgcolor:FFFF0000"),
            new("bgcolor_name", "", "bgcolor:red"),
            new("bgcolor_name_upper", "", "bgcolor:RED"),
            new("bgcolor_unknown_name", "", "bgcolor:notacolor"),
            new("bgcolour_name", "", "bgcolour:blue"),
            new("bgcolor_empty", "", "bgcolor:"),
            // The legacy forms: a bare integer, and its two clamps.
            new("legacy_512", "", "512"),
            new("legacy_low", "", "50"),
            new("legacy_high", "", "5000"),
            new("legacy_128", "", "128"),
            new("legacy_1024", "", "1024"),
            new("legacy_zero", "", "0"),
            new("legacy_then_width", "", "512,width:16"),
            new("width_then_legacy", "", "width:16,512"),
            // The data delimiter, and the empty value the pin throws on.
            new("altdatadelim_pipe", "", "altdatadelim:|"),
            new("altdatadelim_empty", "", "altdatadelim:"),
            // The sentinel is -1 on both routes, so a parameter that parses to
            // it is a parameter the pin ignores rather than one it clamps.
            new("width_minus_one", "", "width:-1"),
            new("height_minus_one", "", "height:-1"),
            new("alpha_minus_one", "", "alpha:-1"),
            new("width_plus_zero", "", "width:+0"),
            new("height_inner_spaces", "", "height: 12 "),
            // Both edges one past the clamp, so a wrong bound cannot pass.
            new("width_2049", "", "width:2049"),
            new("height_2049", "", "height:2049"),
            new("alpha_255", "", "alpha:255"),
            new("alpha_256", "", "alpha:256"),
            new("alpha_minus_256", "", "alpha:-256"),
            new("legacy_127", "", "127"),
            new("legacy_129", "", "129"),
            // The hex read's own edges, through the bgcolor branch.
            new("bgcolor_nine_digits", "", "bgcolor:FFFFFFFFF"),
            new("bgcolor_trailing_nul", "", "bgcolor:ff\0"),
            // A delimiter outside ASCII. The pin reads `value.ToCharArray()[0]`,
            // the first UTF-16 code unit, which for a BMP character is the
            // character; the port reads the first `char`, and the two agree only
            // inside the BMP. A delimiter outside it is not recorded, because
            // the port would have to refuse a lone surrogate the pin stores.
            new("altdatadelim_accented", "", "altdatadelim:é"),
            // The delimiter through the walk's own ToLower, which under the
            // forced invariant culture is TextInfo.ToLower: a per-code-unit
            // simple mapping with no context. U+0130 is the only code point
            // whose simple lowercase is not one code point and the invariant
            // culture leaves it alone (D184 measures it), and a Sigma in a final
            // position stays σ, where Rust's full special casing would answer the
            // final sigma ς. Both are delimiters the pin stores at 398 and the
            // port must store unchanged; the second review fix of 11 December
            // 2026 is what made the two rules agree here.
            new("altdatadelim_dotted_i", "", "altdatadelim:İ"),
            new("altdatadelim_sigma", "", "altdatadelim:Σ"),
            // A draw list that reaches GDIDraw but draws nothing, so the bitmap
            // is the clear alone and the delimiter is still exercised.
            new("draw_move_to", "MoveTo 4,4", ""),
            new("draw_move_to_pipe_delim", "MoveTo 4,4", "altdatadelim:|"),
            new("draw_nothing", "   ", ""),
        ];

        var list = new List<object>();
        foreach (Case entry in cases)
        {
            list.Add(RunCase(module, entry, parseIntParam, parseColor, gdiDraw));
        }
        return list;
    }

    static Dictionary<string, object> RunCase(VectorRenderModule module, Case entry,
        MethodInfo parseIntParam, MethodInfo parseColor, MethodInfo gdiDraw)
    {
        var record = new Dictionary<string, object>
        {
            ["name"] = entry.Name,
            ["data"] = entry.Data,
            ["extra"] = entry.Extra,
        };

        // The pin's own entry point: Draw through ConvertData (135-138).
        var pin = new Dictionary<string, object>();
        try
        {
            var texture = module.ConvertData(entry.Data, entry.Extra);
            pin["size"] = new Dictionary<string, object>
            {
                ["width"] = texture.Size.Width,
                ["height"] = texture.Size.Height,
            };
            pin["reuseable"] = texture.IsReuseable;
            pin["j2k_bytes"] = texture.Data?.Length ?? 0;
        }
        catch (TargetInvocationException error)
        {
            pin["error"] = error.InnerException?.GetType().Name ?? error.GetType().Name;
        }
        catch (Exception error)
        {
            pin["error"] = error.GetType().Name;
        }
        record["pin"] = pin;

        // The rebuilt 442-454 over a canvas this program owns.
        Harness harness;
        Dictionary<string, object> bitmap = null;
        try
        {
            harness = Parse(entry.Extra, parseIntParam, parseColor);
            if (pin.TryGetValue("size", out object size) && size is Dictionary<string, object> box)
            {
                harness.CrosscheckWidth = (int)box["width"];
                harness.CrosscheckHeight = (int)box["height"];
            }
            bitmap = DrawBitmap(module, entry.Data, harness, gdiDraw);
        }
        catch (TargetInvocationException error)
        {
            harness = null;
            record["harness"] = new Dictionary<string, object>
            {
                ["error"] = error.InnerException?.GetType().Name ?? error.GetType().Name,
            };
        }
        catch (Exception error)
        {
            harness = null;
            record["harness"] = new Dictionary<string, object>
            {
                ["error"] = error.GetType().Name,
            };
        }
        if (harness != null)
        {
            record["harness"] = new Dictionary<string, object>
            {
                ["width"] = harness.Width,
                ["height"] = harness.Height,
                ["alpha"] = harness.Alpha,
                ["bg_color"] = Hex(harness.BgColor),
                ["alt_data_delim"] = harness.AltDataDelim.ToString(),
            };
            if (harness.CrosscheckWidth != int.MinValue)
            {
                // The transcription's own width and height against the size the
                // pin's ConvertData returned. The recording is wrong, not the
                // port, when this is false.
                ((Dictionary<string, object>)record["harness"])["parse_crosscheck"] =
                    harness.CrosscheckWidth == harness.Width
                    && harness.CrosscheckHeight == harness.Height;
            }
            record["bitmap"] = bitmap;
        }
        return record;
    }

    /// <summary>
    /// The transcription of <c>Draw</c>'s parameter walk (294-429) and of the
    /// alpha adjustment at 439-440. The width and height are checked against the
    /// size the pin's <c>ConvertData</c> returned; the alpha clamp has no pin
    /// code to call and is the one piece reproduced here.
    /// </summary>
    sealed class Harness
    {
        public int Width = 256;
        public int Height = 256;
        public int Alpha = 255;
        public SKColor BgColor = SKColors.White;
        public char AltDataDelim = ';';
        public int CrosscheckWidth = int.MinValue;
        public int CrosscheckHeight = int.MinValue;
    }

    static Harness Parse(string extraParams, MethodInfo parseIntParam, MethodInfo parseColor)
    {
        var module = NewModule();
        var harness = new Harness();
        extraParams = extraParams.Trim();
        extraParams = extraParams.ToLower();

        foreach (string pair in extraParams.Split([',']))
        {
            string[] nvp = pair.Split([':']);
            string name = nvp[0] != null ? nvp[0].Trim() : "";
            string value = nvp.Length == 2 ? nvp[1].Trim() : "";

            switch (name)
            {
                case "width":
                {
                    int temp = IntParam(module, parseIntParam, value);
                    if (temp != -1)
                    {
                        harness.Width = temp < 1 ? 1 : (temp > 2048 ? 2048 : temp);
                    }
                    break;
                }
                case "height":
                {
                    int temp = IntParam(module, parseIntParam, value);
                    if (temp != -1)
                    {
                        harness.Height = temp < 1 ? 1 : (temp > 2048 ? 2048 : temp);
                    }
                    break;
                }
                case "alpha":
                {
                    int temp = IntParam(module, parseIntParam, value);
                    if (temp != -1)
                    {
                        harness.Alpha = temp < 0 ? 0 : (temp > 255 ? 255 : temp);
                    }
                    else if (value.ToLower() == "false")
                    {
                        harness.Alpha = 256;
                    }
                    break;
                }
                case "bgcolor":
                case "bgcolour":
                    harness.BgColor = (SKColor)parseColor.Invoke(null, [value, SKColors.White]);
                    break;
                case "altdatadelim":
                    harness.AltDataDelim = value.ToCharArray()[0];
                    break;
                case "":
                    break;
                default:
                    if (name == "setalpha")
                    {
                        harness.Alpha = 0;
                    }
                    else
                    {
                        int temp = IntParam(module, parseIntParam, name);
                        if (temp != -1)
                        {
                            if (temp > 1024)
                            {
                                temp = 1024;
                            }
                            if (temp < 128)
                            {
                                temp = 128;
                            }
                            harness.Width = temp;
                            harness.Height = temp;
                        }
                    }
                    break;
            }
        }

        if (harness.Alpha == 256 && harness.BgColor.Alpha != 255)
        {
            harness.Alpha = harness.BgColor.Alpha;
        }
        return harness;
    }

    static int IntParam(VectorRenderModule module, MethodInfo parseIntParam, string value)
    {
        try
        {
            return (int)parseIntParam.Invoke(module, [value]);
        }
        catch (TargetInvocationException)
        {
            return -1;
        }
    }

    /// <summary>
    /// <c>Draw</c>'s 442-454 and 454: the bitmap at the size the parse reports,
    /// the clear, and the private <c>GDIDraw</c>. The pixels are read back as
    /// the raw rows the bitmap holds.
    /// </summary>
    static Dictionary<string, object> DrawBitmap(VectorRenderModule module, string data,
        Harness harness, MethodInfo gdiDraw)
    {
        int width = harness.Width;
        int height = harness.Height;
        if (width < 1 || height < 1 || width > 2048 || height > 2048)
        {
            throw new InvalidOperationException($"the parse reported {width}x{height}, outside the bitmap range");
        }

        using var bitmap = new SKBitmap(width, height, SKColorType.Rgba8888, SKAlphaType.Premul);
        using var canvas = new SKCanvas(bitmap);
        if (harness.Alpha == 256)
        {
            canvas.Clear(harness.BgColor);
        }
        else
        {
            canvas.Clear(new SKColor(harness.BgColor.Red, harness.BgColor.Green, harness.BgColor.Blue,
                (byte)harness.Alpha));
        }

        var arguments = new object[] { data, canvas, harness.AltDataDelim, null };
        gdiDraw.Invoke(module, arguments);
        bool reuseable = (bool)arguments[3];

        int rowBytes = bitmap.RowBytes;
        if (rowBytes != width * 4)
        {
            throw new InvalidOperationException($"the bitmap's row is {rowBytes} bytes, not {width * 4}");
        }
        byte[] bytes = bitmap.Bytes;
        if (bytes.Length != rowBytes * height)
        {
            throw new InvalidOperationException($"the bitmap holds {bytes.Length} bytes, not {rowBytes * height}");
        }

        var record = new Dictionary<string, object>
        {
            ["width"] = width,
            ["height"] = height,
            ["row_bytes"] = rowBytes,
            ["reuseable"] = reuseable,
            ["sha256"] = Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant(),
            ["pixels"] = (long)width * height <= FullPixelLimit ? Convert.ToBase64String(bytes) : null,
        };
        return record;
    }
}