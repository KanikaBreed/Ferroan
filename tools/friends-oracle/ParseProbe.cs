// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Records the Int64 fold the pinned PostgreSQL parameter builder answers for a
// `bigint` cell, which is the value TB281's fix binds (D175):
// `OpenSim.Data.PGSQL.PGSQLManager.CreateParameterValue(object, string)` at
// Pin10 `Source/OpenSim.Data.PGSQL/PGSQLManager.cs` 200-243, whose `bigint`
// branch 218-222 calls `long.TryParse` of the cell's text and returns the
// parsed `Int64` — zero when the text does not parse.
//
// The file it writes, `fixtures/friends/dotnet-parse.json`, is the source of
// every expected value in `crates/ferroan-services/src/dotnet.rs`'s
// `int64_parse_takes_the_range_and_the_same_edges` and in the PostgreSQL
// regions store's bind fold. `cargo xtask friends parse-generate` rewrites it
// and `cargo xtask friends parse-verify` re-runs the pin and compares the
// whole file, so no reader copies an answer out of a document.
//
// That ladder is `internal`, so the probe reaches the pin's own compiled
// method by reflection and fails the run when the method is missing or when it
// answers anything but an `Int64`. A probe that quietly fell back to calling
// `long.TryParse` itself would record Ferroan's own assumption about the pin
// instead of the pin's answer.
//
// The spellings are the shapes a `bigint` cell of the version 10 `regions`
// table carries: the five handle columns' text, padded, signed, past the range,
// grouped, and interleaved with the whitespace and NUL characters .NET's
// integer parsers accept or refuse. Each one is asked under both cultures the
// store can run under, and the run fails when the two disagree, because the
// port answers one value.

using System.Globalization;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Unicode;
using OpenSim.Data.PGSQL;

static class ParseProbe
{
    /// A sentinel no successful parse of these spellings answers, so a failed
    /// parse that left its out parameter untouched would show up as this.
    const long Untouched = -12345;

    /// The two cultures the recording answers each spelling under, in the order
    /// the file keeps them: the invariant culture, whose `Name` is the empty
    /// string, and the one the pin installs.
    static readonly CultureInfo[] Cultures =
    {
        CultureInfo.InvariantCulture,
        // `Culture.cs` 84 builds it with `useUserOverride: false` and
        // `SetCurrentCulture` installs it on the process, so a store runs under
        // en-US and never under a user override.
        new CultureInfo("en-US", false),
    };

    static readonly string[] CultureLabels = ["InvariantCulture", "en-US"];

    /// One spelling per line, in the order the recording keeps. Every entry is
    /// a shape the `bigint` ladder can be asked about; the labels name the
    /// shape, so a failure says which one moved. Every character outside ASCII
    /// is written as its escape, so this file holds no invisible byte.
    static readonly (string Label, string Input)[] Spellings =
    {
        ("plain", "4398046513152"),
        ("space-padded", " 4398046513152 "),
        ("tab-nl-padded", "\t4398046513152\n"),
        ("plus", "+4398046513152"),
        ("minus", "-4398046513152"),
        ("minus-zero", "-0"),
        ("i64-max", "9223372036854775807"),
        ("two-pow-63", "9223372036854775808"),
        ("i64-min", "-9223372036854775808"),
        ("i64-min-minus-one", "-9223372036854775809"),
        ("empty", ""),
        ("garbage", "not-a-number"),
        ("grouped", "1,000"),
        ("decimal-point", "4398046513152.0"),
        ("hex", "0x10"),
        ("exponent", "1E3"),
        ("trailing-nul", "4398046513152\u0000"),
        ("space-then-nul", "4398046513152 \u0000"),
        ("leading-nul", "\u00004398046513152"),
        ("nul-then-space", "4398046513152\u0000 "),
        ("nbsp-leading", "\u00A04398046513152"),
        ("nbsp-trailing", "4398046513152\u00A0"),
        ("double-nul", "4398046513152\u0000\u0000"),
        ("nul-vtab", "4398046513152\u0000\u000B"),
        ("vtab-nul", "4398046513152\u000B\u0000"),
        ("double-sign", "  +4398046513152"),
        ("nel-trailing", "4398046513152\u0085"),
        ("underscore", "1_000"),
        ("five-nuls", "5\u0000\u0000\u0000\u0000\u0000"),
    };

    public static int Run(string action, string directory, string revision)
    {
        // Printed, not recorded: the file is compared byte for byte on every
        // run, and a patch-level runtime difference must not rewrite it.
        Console.WriteLine(
            $"runtime {RuntimeInformation.FrameworkDescription} ({Environment.Version})");

        var ladder = typeof(PGSQLManager).GetMethod(
            "CreateParameterValue",
            BindingFlags.NonPublic | BindingFlags.Static,
            binder: null,
            types: new[] { typeof(object), typeof(string) },
            modifiers: null);
        if (ladder is null)
        {
            Console.Error.WriteLine(
                "PGSQLManager.CreateParameterValue(object, string) is not in the pin's "
                + "OpenSim.Data.PGSQL assembly; the ladder moved and the recording stops here");
            return 1;
        }

        Console.WriteLine(
            $"ladder {typeof(PGSQLManager).FullName}.{ladder.Name}("
            + "object, string) with field type \"bigint\"");

        var cases = new List<object>();
        foreach (var (label, input) in Spellings)
        {
            var answers = new Answer[Cultures.Length];
            for (var index = 0; index < Cultures.Length; index++)
            {
                answers[index] = AnswerOf(input, Cultures[index], ladder);
            }

            // The port answers one value per spelling, so the recording has to
            // carry one: a culture that changed an answer stops the run rather
            // than being recorded as a second opinion.
            if (answers[0] != answers[1])
            {
                Console.Error.WriteLine(
                    $"the two cultures disagree on {label}: {answers[0]} and {answers[1]}");
                return 1;
            }

            // The two blocks are written under the fixed keys `invariant` and
            // `en_us`, in the order `CultureLabels` names them.
            var blocks = new object[Cultures.Length];
            for (var index = 0; index < blocks.Length; index++)
            {
                blocks[index] = Block(answers[index]);
            }

            cases.Add(new
            {
                label,
                spelling = input,
                // The spelling as code points, so the file's escapes are not
                // the only record of what was asked. The Rust reader rebuilds
                // the string from these and compares it with the spelling.
                codepoints = CodePoints(input),
                answers = new
                {
                    invariant = blocks[0],
                    en_us = blocks[1],
                },
            });
            Console.WriteLine($"{label,-20} {Show(input),-28} {answers[0]}");
        }

        string json = JsonSerializer.Serialize(
                new { revision, cultures = CultureLabels, ladder = Ladder(ladder), cases },
                new JsonSerializerOptions
                {
                    WriteIndented = true,
                    NewLine = "\n",
                    // Every non-ASCII character escapes, so a committed
                    // recording holds no invisible byte and reads the same in
                    // every editor.
                    Encoder = JavaScriptEncoder.Create(UnicodeRanges.BasicLatin),
                })
            + "\n";
        string path = Path.Combine(directory, "dotnet-parse.json");
        if (action == "parse-generate")
        {
            Directory.CreateDirectory(directory);
            File.WriteAllText(path, json);
            Console.WriteLine($"wrote {path} ({cases.Count} spellings)");
            return 0;
        }

        if (action != "parse-verify")
        {
            Console.Error.WriteLine($"unknown action {action}");
            return 2;
        }

        if (!File.Exists(path))
        {
            Console.Error.WriteLine($"missing {path}; run cargo xtask friends parse-generate");
            return 1;
        }

        if (File.ReadAllText(path) != json)
        {
            Console.Error.WriteLine(
                "the committed dotnet-parse.json differs from what the pin answers");
            return 1;
        }

        Console.WriteLine($"{path} matches what the pin answers at {revision}");
        return 0;
    }

    /// What the pinned runtime and the pin's own ladder answer for one
    /// spelling under one culture.
    readonly record struct Answer(bool Ok, long Value, string PinnedType, long PinnedValue);

    static Answer AnswerOf(string input, CultureInfo culture, MethodInfo ladder)
    {
        CultureInfo.CurrentCulture = culture;
        CultureInfo.DefaultThreadCurrentCulture = culture;
        long parsed = Untouched;
        var ok = long.TryParse(input, out parsed);
        var pinned = ladder.Invoke(null, new object[] { input, "bigint" });
        if (pinned is not long pinnedValue)
        {
            throw new InvalidOperationException(
                $"the pin's bigint ladder answered {pinned?.GetType().Name ?? "null"} for "
                + $"\"{Show(input)}\", not an Int64");
        }

        // A failed parse leaves the out parameter at zero, and
        // `CreateParameterValue` returns the boxed out parameter, so the
        // ladder's answer is zero too.
        if (!ok && parsed != 0)
        {
            throw new InvalidOperationException(
                $"a failed parse of \"{Show(input)}\" left its out parameter at {parsed}");
        }

        var expected = ok ? parsed : 0;
        if (pinnedValue != expected)
        {
            throw new InvalidOperationException(
                $"the pin's bigint ladder answered {pinnedValue} where long.TryParse "
                + $"answers {expected} for \"{Show(input)}\"");
        }

        return new Answer(ok, expected, pinned.GetType().FullName ?? pinned.GetType().Name, pinnedValue);
    }

    static object Block(Answer answer) => new
    {
        ok = answer.Ok,
        value = answer.Value,
        pinned_type = answer.PinnedType,
        pinned_value = answer.PinnedValue,
    };

    /// The ladder's signature as recorded, so a reader can tell which method
    /// the file came from without opening the pin.
    static object Ladder(MethodInfo ladder) => new
    {
        type = typeof(PGSQLManager).FullName,
        method = ladder.Name,
        parameter_types = ladder
            .GetParameters()
            .Select(parameter => parameter.ParameterType.FullName)
            .ToArray(),
        field_type = "bigint",
    };

    /// The spelling as Unicode scalar values, surrogate pairs counted once.
    static int[] CodePoints(string input)
    {
        var points = new List<int>();
        for (var index = 0; index < input.Length;)
        {
            var point = char.ConvertToUtf32(input, index);
            points.Add(point);
            index += char.IsHighSurrogate((char)point) ? 2 : 1;
        }

        return points.ToArray();
    }

    /// A spelling with every character the recording escapes written as its
    /// escape, for the run log.
    static string Show(string input)
    {
        var text = new StringBuilder();
        foreach (var point in CodePoints(input))
        {
            text.Append(point switch
            {
                10 => "\\n",
                9 => "\\t",
                13 => "\\r",
                11 => "\\v",
                0 => "\\0",
                < 0x20 or 0x7F or 0x85 or 0xA0 => $"\\u{point:x4}",
                _ => char.ConvertFromUtf32(point),
            });
        }

        return text.ToString();
    }
}