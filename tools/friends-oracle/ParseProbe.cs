// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Records the integer folds the pinned PostgreSQL parameter builder answers for
// a cell, which is the value TB281's fix binds (D175):
// `OpenSim.Data.PGSQL.PGSQLManager.CreateParameterValue(object, string)` at
// Pin10 `Source/OpenSim.Data.PGSQL/PGSQLManager.cs` 200-243, whose `bigint`
// branch 218-222 calls `long.TryParse` of the cell's text and returns the
// parsed `Int64` — zero when the text does not parse — and whose `integer`
// branch 213-217 does the same with `int.TryParse` and an `Int32`. The version
// 10 `regions` table carries both: `regionHandle` and the four override handles
// are `bigint`, and `serverPort`, the three coordinates, the two server ports,
// `access`, the two extents, `flags` and `last_seen` are `integer`.
//
// The file it writes, `fixtures/friends/dotnet-parse.json`, is the source of
// every expected value in `crates/ferroan-services/src/dotnet.rs`'s
// `int64_parse_takes_the_range_and_the_same_edges`, in the PostgreSQL regions
// store's bind fold, and in that fold's `integer` assertions.
// `cargo xtask friends parse-generate` rewrites it and `cargo xtask friends
// parse-verify` re-runs the pin and compares the whole file, so no reader
// copies an answer out of a document.
//
// That ladder is `internal`, so the probe reaches the pin's own compiled
// method by reflection and fails the run when the method is missing or when it
// answers anything but the branch's own integer type. A probe that quietly fell
// back to calling `long.TryParse` itself would record Ferroan's own assumption
// about the pin instead of the pin's answer.
//
// The spellings are the shapes a cell of the version 10 `regions` table
// carries: the handle columns' text, padded, signed, past the range, grouped,
// and interleaved with the whitespace and NUL characters .NET's integer
// parsers accept or refuse. Each one is asked under both cultures the store can
// run under, and the run fails when the two disagree, because the port answers
// one value. The `integer` list carries in-range values as well as the refusals:
// past the `Int32` range the two parsers answer the same, so an edge character
// around an out-of-range value proves nothing about the trim set.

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

    /// The two field types the recording covers, in the order the file keeps
    /// them, and the two cultures each is answered under, in the order the file
    /// keeps them: the invariant culture, whose `Name` is the empty string, and
    /// the one the pin installs.
    static readonly (string FieldType, string Key)[] FieldTypes =
    {
        ("bigint", "cases"),
        ("integer", "integer_cases"),
    };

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

    /// The `integer` branch's spellings, the same shapes around a value inside
    /// the `Int32` range. The range is the point: `4398046513152` is past it, so
    /// a fold that trimmed what the pin refuses still answers zero and the two
    /// cannot be told apart. Each label names the shape and the character that
    /// makes it an edge, so a failure says which one moved.
    static readonly (string Label, string Input)[] IntegerSpellings =
    {
        ("plain", "8002"),
        ("space-padded", " 8002 "),
        ("tab-nl-padded-plus", "\t+7\n"),
        ("minus", "-5"),
        ("garbage", "not-a-number"),
        ("empty", ""),
        ("grouped", "1,000"),
        ("past-the-i32-range", "99999999999"),
        ("nbsp-leading", "\u00A08002"),
        ("nbsp-trailing", "8002\u00A0"),
        ("nel-leading", "\u00858002"),
        ("figure-space-trailing", "8002\u2007"),
        ("file-separator-leading", "\u001C8002"),
        ("unit-separator-trailing", "8002\u001F"),
        ("trailing-nul", "8002\u0000"),
        ("double-nul", "8002\u0000\u0000"),
        ("space-then-nul", "8002 \u0000"),
        ("nul-then-space", "8002\u0000 "),
        ("nul-then-tab", "8002\u0000\t"),
        ("leading-nul", "\u00008002"),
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
            $"ladder {typeof(PGSQLManager).FullName}.{ladder.Name}(object, string) with field "
            + "types \"bigint\" and \"integer\"");

        // The two blocks are written under the fixed keys `cases` and
        // `integer_cases`, the first for the `bigint` branch and the second for
        // the `integer` one, each holding the cultures in `CultureLabels` order.
        var recorded = 0;
        var blocks = new Dictionary<string, List<object>>();
        foreach (var (fieldType, key) in FieldTypes)
        {
            var spellings = fieldType == "integer" ? IntegerSpellings : Spellings;
            var cases = new List<object>();
            foreach (var (label, input) in spellings)
            {
                var answers = new Answer[Cultures.Length];
                for (var index = 0; index < Cultures.Length; index++)
                {
                    answers[index] = AnswerOf(input, Cultures[index], ladder, fieldType);
                }

                // The port answers one value per spelling, so the recording has
                // to carry one: a culture that changed an answer stops the run
                // rather than being recorded as a second opinion.
                if (answers[0] != answers[1])
                {
                    Console.Error.WriteLine(
                        $"the two cultures disagree on {fieldType}/{label}: "
                        + $"{answers[0]} and {answers[1]}");
                    return 1;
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
                        invariant = Block(answers[0]),
                        en_us = Block(answers[1]),
                    },
                });
                Console.WriteLine(
                    $"{fieldType}/{label,-24} {Show(input),-28} {answers[0]}");
            }

            Console.WriteLine($"{fieldType}: {cases.Count} spellings recorded");
            blocks[key] = cases;
            recorded += cases.Count;
        }

        var document = new Dictionary<string, object>
        {
            ["revision"] = revision,
            ["cultures"] = CultureLabels,
            ["ladder"] = Ladder(ladder),
            ["cases"] = blocks["cases"],
            ["integer_cases"] = blocks["integer_cases"],
        };

        string json = JsonSerializer.Serialize(
                document,
                new JsonSerializerOptions
                {
                    WriteIndented = true,
                    // The keys are written in the order above, so a regenerated
                    // file differs from the committed one only where an answer
                    // did, and never where a dictionary reordered them.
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
            Console.WriteLine($"wrote {path} ({recorded} cases)");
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
    /// spelling under one culture, through the field type's own branch.
    readonly record struct Answer(bool Ok, long Value, string PinnedType, long PinnedValue);

    static Answer AnswerOf(string input, CultureInfo culture, MethodInfo ladder, string fieldType)
    {
        CultureInfo.CurrentCulture = culture;
        CultureInfo.DefaultThreadCurrentCulture = culture;

        // The branch's own parser, not a stand-in: `integer` folds through
        // `int.TryParse` (213-217) and `bigint` through `long.TryParse`
        // (218-222), and the two disagree past the `Int32` range.
        bool ok;
        long parsed;
        if (fieldType == "integer")
        {
            // The sentinel is a `long` because the `bigint` branch's is; an
            // `int` out parameter takes it only through a cast, and the value
            // is one neither parser can answer.
            int intParsed = (int)Untouched;
            ok = int.TryParse(input, out intParsed);
            parsed = intParsed;
        }
        else
        {
            long longParsed = Untouched;
            ok = long.TryParse(input, out longParsed);
            parsed = longParsed;
        }

        var pinned = ladder.Invoke(null, new object[] { input, fieldType });
        long pinnedValue = fieldType switch
        {
            "integer" => pinned is int intValue ? intValue : Wrong(pinned, input, "Int32", fieldType),
            "bigint" => pinned is long longValue ? longValue : Wrong(pinned, input, "Int64", fieldType),
            _ => throw new InvalidOperationException($"unknown field type {fieldType}"),
        };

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
                $"the pin's {fieldType} ladder answered {pinnedValue} where the runtime's "
                + $"parser answers {expected} for \"{Show(input)}\"");
        }

        return new Answer(ok, expected, pinned.GetType().FullName ?? pinned.GetType().Name, pinnedValue);
    }

    static long Wrong(object pinned, string input, string wanted, string fieldType)
    {
        throw new InvalidOperationException(
            $"the pin's {fieldType} ladder answered {pinned?.GetType().Name ?? "null"} for "
            + $"\"{Show(input)}\", not a {wanted}");
    }

    static object Block(Answer answer) => new
    {
        ok = answer.Ok,
        value = answer.Value,
        pinned_type = answer.PinnedType,
        pinned_value = answer.PinnedValue,
    };

    /// The ladder's signature as recorded, so a reader can tell which method
    /// and which branches the file came from without opening the pin.
    static object Ladder(MethodInfo ladder) => new
    {
        type = typeof(PGSQLManager).FullName,
        method = ladder.Name,
        parameter_types = ladder
            .GetParameters()
            .Select(parameter => parameter.ParameterType.FullName)
            .ToArray(),
        field_types = FieldTypes.Select(entry => entry.FieldType).ToArray(),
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
                < 0x20 or 0x7F or 0x85 or 0xA0 or 0x2007 => $"\\u{point:x4}",
                _ => char.ConvertFromUtf32(point),
            });
        }

        return text.ToString();
    }
}