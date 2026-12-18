// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The OSD scalar forms the profiles wire layer writes and reads, in the eight
// arrays `Run` assembles: what `OSDParser.SerializeJsonString` and `OSD.AsString`
// make of a Real (`reals`), what `OSD.DeserializeMembers` puts in a `UUID` field
// when a request carries it as text (`uuid_text`), what the pin's reader boxes
// each `id` literal as and what `OSD.AsString` of it is (`json_id`), what
// `OSD.AsString` answers for each OSD type a body can carry (`osd_as_string`),
// what the reader and the writer make of the escape forms a string can carry
// (`string_bodies`), what the pin throws for each malformed body
// (`malformed_bodies`), what its decoder makes of each of the four byte orders a
// request can arrive in (`decoder_bodies`), and what the ten `ContainsKey`
// handlers' `(OSDMap)json["params"]` cast throws for each variant a request can
// carry plus the two no body carries (`cast_errors`). OpenMetaverse is a NuGet
// assembly with no source in the pin, so this is the only way to read that
// behaviour other than by running it, the way `members` reads the member forms.
// stdout is one JSON object.
//
// Every value is a literal in this file, so the run is deterministic and needs
// no database, no server and no stdin. A Real is recorded by its IEEE-754 bits
// rather than by a decimal text: `-0.0`, `NaN` and the subnormals have no JSON
// number that round trips to them, and the bits are what the Rust side rebuilds
// the value from. Each answer is `{ok, value}` or the `{ok, error, message}` a
// throw became, the shape `conv` and `dump` already record, so a spelling the
// pin refuses is a refusal in the fixture and not the end of the run.

using System.Globalization;
using System.IO;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;

static class ScalarCases
{
    /// The reals the wire layer can be handed: the version `2.0` a request
    /// carries, the whole and fractional values around it, both ends of .NET's
    /// general-format exponent window, the extremes `double.Parse` saturates to,
    /// and the one tie `crates/ferroan-llsd/README.md` records.
    static readonly (string Label, double Value)[] Reals =
    {
        ("0", 0.0),
        ("-0", -0.0),
        ("1", 1.0),
        ("2", 2.0),
        ("-3", -3.0),
        ("0.5", 0.5),
        ("2.5", 2.5),
        ("-2.5", -2.5),
        ("1/3", 1.0 / 3.0),
        ("999999999999999", 999999999999999.0),
        ("1e14", 1e14),
        ("1e15", 1e15),
        ("1e16", 1e16),
        // The upper end of the general-format window: each of these decides
        // whether 1e17..1e19 is fixed or exponential, which the two formatters
        // below do not have to agree on.
        ("1e17", 1e17),
        ("1e18", 1e18),
        ("1e19", 1e19),
        ("1e-3", 1e-3),
        ("1e-4", 1e-4),
        ("1e-5", 1e-5),
        ("1e-6", 1e-6),
        ("1e20", 1e20),
        ("1e-20", 1e-20),
        ("1234567890123456", 1234567890123456.0),
        ("12345678901234567", 12345678901234567.0),
        ("123456789012345678", 123456789012345678.0),
        ("0.70682525634765625", 0.70682525634765625),
        ("double.Epsilon", double.Epsilon),
        ("double.MaxValue", double.MaxValue),
        ("double.MinValue", double.MinValue),
        ("NaN", double.NaN),
        ("Infinity", double.PositiveInfinity),
        ("-Infinity", double.NegativeInfinity),
    };

    /// The texts a request can carry where a `UUID` field is expected: the
    /// dashed, simple and braced spellings, the `urn:uuid:` prefix, an uppercase
    /// dashed one, each one character too long or too short, a non-hex digit,
    /// the empty string, junk and two padded forms.
    static readonly string[] UuidTexts =
    {
        "11111111-1111-4111-8111-111111111111",
        "11111111111111111111111111111111",
        // The simple spelling one digit too many and one too few: `TryParse`
        // needs exactly thirty-two and the constructor takes the first
        // thirty-two, so these two decide between the two readers.
        "111111111111411181111111111111111",
        "1111111111114111811111111111111",
        "{11111111-1111-4111-8111-111111111111}",
        "urn:uuid:11111111-1111-4111-8111-111111111111",
        "AABBCCDD-EEFF-4111-8111-111111111111",
        "11111111-1111-4111-8111-111111111111x",
        "x11111111-1111-4111-8111-11111111111",
        "11111111-1111-4111-8111-11111111111",
        "11111111-1111-4111-8111-1111111111111",
        "11111111-1111-4111-8111-11111111111g",
        "1111111-1111-4111-8111-111111111111",
        "",
        "not-a-uuid",
        "  11111111-1111-4111-8111-111111111111  ",
        " 11111111-1111-4111-8111-111111111111",
        "11111111-1111-4111-8111-111111111111 ",
        // The simple spelling with digits that are not the same in every
        // position, which is what decides the byte order rather than only the
        // length, and the same text padded at both ends.
        "0102030405060708090a0b0c0d0e0f10",
        "  0102030405060708090a0b0c0d0e0f10  ",
        // What counts as whitespace at each end, and a NUL, which .NET's
        // `bool.TryParse` trims and a UUID text may or may not.
        "\t11111111-1111-4111-8111-111111111111",
        "11111111-1111-4111-8111-111111111111\n",
        "\u000011111111-1111-4111-8111-111111111111",
        "11111111-1111-4111-8111-111111111111\u0000",
        "11111111-1111-4111-8111-11111111111111",
        // Thirty-two hex digits in a 36-character body whose hyphens are not at
        // indexes 8, 13, 18 and 23, and a trailing hyphen: what decides whether
        // the reader drops every hyphen or reads the two fixed forms.
        // `crates/ferroan-services/src/dotnet.rs`'s `parse_uuid` is the second
        // of those two readings, so the record has to choose between them.
        "1-11111111-1114-1118-111111111111111",
        "111111111-1114-1118-1111-11111111111",
        "1111111-1111-1411-1811-1111111111111",
        "11111111-1111-4111-8111-111111111111-",
        // The tail after a whole body: a tab and two spaces, against the one
        // space and the newline and the NUL above.
        "11111111-1111-4111-8111-111111111111\t",
        "11111111-1111-4111-8111-111111111111  ",
    };

    /// The `id` literals the wire layer's end-to-end test sends, and the one
    /// `fixtures/profiles/service.json` already records: its "number past long"
    /// step is `9223372036854775808` inside `params`, answered 500 with no body.
    /// `HandleJsonRpcRequests` (BaseHttpServer.cs 1431-1439) calls
    /// `OSDParser.DeserializeJson` inside a `try` that catches only
    /// `LitJson.JsonException`, so that step says the reader's throw there was
    /// some other type and escaped to the 500. Recording the same question for
    /// each literal is what decides whether a number past `double`'s range
    /// reaches the reply as an infinity or never reaches it at all.
    static readonly string[] IdLiterals =
    {
        "2.0",
        "1e15",
        "1e16",
        "1e17",
        "1e-5",
        "0.5",
        "-0.0",
        "1e400",
        "9223372036854775808",
        // The `id` forms that are not a number, because `HandleJsonRpcRequests`
        // copies `val.AsString()` whatever the value turned out to be: a
        // boolean, an integer and a string all reach the reply through that one
        // call, and the port's model of it is per OSD type.
        "true",
        "false",
        "7",
        "\"2.0\"",
        // The three forms `Osd::as_string` answers with its catch-all arm, which
        // is a reading rather than a measurement until this array says otherwise.
        "null",
        "{}",
        "[]",
    };

    /// `OSD.AsString` of each OSD type a body can carry, recorded beside the
    /// text `DeserializeMembers` coerces it into for a `string` field. The two
    /// are different calls — one is the value's own string form, the other is
    /// what a field assignment ends up holding — and `wire/value.rs`'s `as_string`
    /// models the first while `wire/members.rs`'s `text_of` models the second, so
    /// the record has to say both.
    static readonly (string Label, OSD Value)[] AsStringForms = new[]
    {
        ("true", OSD.FromBoolean(true)),
        ("false", OSD.FromBoolean(false)),
        ("1", OSD.FromInteger(1)),
        ("-1", OSD.FromInteger(-1)),
        ("2147483647", OSD.FromInteger(int.MaxValue)),
        ("-2147483648", OSD.FromInteger(int.MinValue)),
        ("2.0", OSD.FromReal(2.0)),
        ("0.0", OSD.FromReal(0.0)),
        ("1e30", OSD.FromReal(1e30)),
        ("NaN", OSD.FromReal(double.NaN)),
        ("Infinity", OSD.FromReal(double.PositiveInfinity)),
        ("text", OSD.FromString("text")),
        ("", OSD.FromString("")),
    };

    /// The `u`-escape forms a request body can carry inside a string. The port's
    /// reader documents each one as "the one character its code point names" and
    /// says a surrogate pair is not rejoined; a .NET `string` holds UTF-16 code
    /// units and so can hold a broken half, while a Rust `char` cannot, which is
    /// exactly the case that decides whether the two agree.
    ///
    /// Every escape below is built from its code point's number and from
    /// `Backslash`, because a literal backslash-u sequence written into this file
    /// is read by the tooling that edits it as the character it names rather than
    /// as the six characters the wire carries. The raw emoji and the replacement
    /// character are the controls: they say what the reader does with a non-ASCII
    /// byte and with U+FFFD itself.
    const char Backslash = (char)92;

    /// The escape text for one or more code points.
    static string Escaped(params int[] codePoints)
    {
        var text = new StringBuilder();
        foreach (int code in codePoints)
        {
            text.Append(Backslash).Append('u').Append(code.ToString("x4"));
        }
        return text.ToString();
    }

    /// A request body whose `v` member is the given text.
    static string BodyOf(string text) => "{\"v\":\"" + text + "\"}";

    static readonly (string Label, string Body)[] StringBodies =
    {
        ("paired emoji", BodyOf(Escaped(0xD83D, 0xDE00))),
        ("paired emoji twice", BodyOf(Escaped(0xD83D, 0xDE00, 0xD83D, 0xDE00))),
        ("paired after text", BodyOf("a" + Escaped(0xD83D, 0xDE00) + "b")),
        ("lone high", BodyOf(Escaped(0xD83D))),
        ("lone low", BodyOf(Escaped(0xDE00))),
        ("high then BMP", BodyOf(Escaped(0xD83D) + "A")),
        ("low then high", BodyOf(Escaped(0xDE00, 0xD83D))),
        ("non-character", BodyOf(Escaped(0xFFFF))),
        ("replacement", BodyOf(Escaped(0xFFFD))),
        ("nul", BodyOf(Escaped(0x0000))),
        ("raw emoji", BodyOf(char.ConvertFromUtf32(0x1F600))),
        // The BMP controls for the same question at one code unit: whether the
        // writer escapes a non-ASCII character or leaves it, raw in the body and
        // as an escape in it alike.
        ("raw accent", BodyOf(char.ConvertFromUtf32(0x00E9))),
        ("raw cjk", BodyOf(char.ConvertFromUtf32(0x4E2D))),
        ("accent as escape", BodyOf(Escaped(0x00E9))),
        ("cjk as escape", BodyOf(Escaped(0x4E2D))),
        // The two boundaries of the escape rule and one C0 control whose hex
        // carries a letter, which is what decides the digit case: 0x7F is the
        // last character below 0x80 and 0x80 the first above it, and 0x1F is a
        // control with no short form whose text is F.
        ("del escape", BodyOf(Escaped(0x007F))),
        ("x80 escape", BodyOf(Escaped(0x0080))),
        ("control 1F", BodyOf(Escaped(0x001F))),
        ("raw del", BodyOf(char.ConvertFromUtf32(0x007F))),
        ("raw x80", BodyOf(char.ConvertFromUtf32(0x0080))),
        ("slash", BodyOf("/")),
        // The five controls with a short form, and the two characters the
        // writer must escape whatever else it does. Both are built from code
        // points so this file carries no literal quote or backslash for the
        // tooling that edits it to read as something else.
        ("tab", BodyOf(Escaped(0x0009))),
        ("newline", BodyOf(Escaped(0x000A))),
        ("carriage return", BodyOf(Escaped(0x000D))),
        ("backspace", BodyOf(Escaped(0x0008))),
        ("form feed", BodyOf(Escaped(0x000C))),
        ("quote", BodyOf(char.ConvertFromUtf32(92) + char.ConvertFromUtf32(34))),
        ("backslash", BodyOf(char.ConvertFromUtf32(92) + char.ConvertFromUtf32(92))),
        ("space", BodyOf(" ")),
        ("exclamation", BodyOf("!")),
        ("tilde", BodyOf(char.ConvertFromUtf32(0x007E))),
    };

    /// The same question at the byte decoder rather than at the escape reader.
    /// A body whose BOM names UTF-16 or UTF-32 is decoded by the `StreamReader`
    /// under `DeserializeJson`, and an astral character arrives there as two code
    /// units and not as two escapes, so `wire/parse.rs`'s `decode` is a second
    /// place a pair can be lost. Each row is the inner text of a `{"v":...}`
    /// body; the codec is 0 for UTF-16LE, 1 for UTF-16BE, 2 for UTF-32LE, 3 for
    /// UTF-8 with a BOM and 4 for UTF-8 without one.
    static readonly (string Label, string Text, int Codec)[] DecoderBodies =
    {
        ("paired emoji, UTF-16LE", char.ConvertFromUtf32(0x1F600), 0),
        ("paired emoji, UTF-16BE", char.ConvertFromUtf32(0x1F600), 1),
        ("paired emoji, UTF-32LE", char.ConvertFromUtf32(0x1F600), 2),
        ("accent, UTF-16LE", char.ConvertFromUtf32(0x00E9), 0),
        ("nul, UTF-16LE", char.ConvertFromUtf32(0x0000), 0),
        ("plain, UTF-16LE", "abc", 0),
        // The two controls for the BOM rows: a UTF-8 body with the BOM a viewer
        // may prefix it with, and the same body without one. The first decides
        // whether the reader honours a BOM at all, the second is what the
        // `string_bodies` rows already answer.
        ("plain, UTF-8 with BOM", "abc", 3),
        ("plain, UTF-8 no BOM", "abc", 4),
        ("paired emoji, UTF-8 with BOM", char.ConvertFromUtf32(0x1F600), 3),
    };

    /// A body encoded with the BOM that names the codec, so the reader under
    /// `DeserializeJson` picks it up the way it picks up a viewer's.
    static byte[] Encode(string text, int codec)
    {
        Encoding encoding = codec switch
        {
            1 => new UnicodeEncoding(bigEndian: true, byteOrderMark: true),
            2 => new UTF32Encoding(bigEndian: false, byteOrderMark: true),
            3 => new UTF8Encoding(encoderShouldEmitUTF8Identifier: true),
            4 => new UTF8Encoding(encoderShouldEmitUTF8Identifier: false),
            _ => new UnicodeEncoding(bigEndian: false, byteOrderMark: true),
        };
        // `GetBytes` does not write the preamble; only `GetPreamble` carries the
        // mark. A body built from `GetBytes` alone is a BOM-less body, and the
        // first run of this array was exactly that — every "with BOM" row came
        // back without one, and codec 3 and codec 4 produced the same bytes.
        byte[] body = encoding.GetBytes("{\"v\":\"" + text + "\"}");
        byte[] mark = encoding.GetPreamble();
        byte[] whole = new byte[mark.Length + body.Length];
        Buffer.BlockCopy(mark, 0, whole, 0, mark.Length);
        Buffer.BlockCopy(body, 0, whole, mark.Length, body.Length);
        return whole;
    }

    /// The bodies `HandleJsonRpcRequests` answers `-32604` for. The capture
    /// records exactly one of them, so the port sends one fixed text for every
    /// malformed body and no fixture said whether the pin does the same. Each row
    /// is the thrown type's full name, its message, and whether the type is the
    /// one the catch clause names — matched by walking the base chain, as
    /// `JsonId` does, so the oracle needs no compile-time dependency on the
    /// lexer.
    static readonly (string Label, string Body)[] MalformedBodies =
    {
        ("the capture's", @"{""jsonrpc"":""2.0"",""id"":"),
        ("unterminated object", @"{""a"""),
        ("missing value", @"{""a"":}"),
        ("trailing comma", @"{""a"":1,}"),
        ("leading zero", @"{""a"":01}"),
        ("leading dot", @"{""a"":.5}"),
        ("bad exponent", @"{""a"":1e}"),
        ("plus sign", @"{""a"":+1}"),
        ("hex literal", @"{""a"":0x10}"),
        ("overflowing real", @"{""a"":1e999}"),
        ("unterminated string", @"{""a"":""x}"),
        ("bad escape", "{\"a\":\"" + Backslash + "q\"}"),
        ("unterminated array", @"[1,2"),
        ("bad literal", @"tru"),
        ("empty body", ""),
        ("junk", @"nope"),
        ("two documents", @"{""a"":1}{""b"":2}"),
    };

    /// The `(OSDMap)json["params"]` cast the ten `ContainsKey` handlers make,
    /// as the bodies a request can carry: a `params` that is present but not a
    /// map throws the `InvalidCastException` the handler's C# counterpart lets
    /// reach `BaseHttpServer`'s catch, and the message is the pinned
    /// OpenMetaverse 1.2.9's own for each variant. Each row carries
    /// `params_literal`, the JSON text of the member, so an end-to-end test can
    /// put the same value in a whole request envelope. The UUID form and the
    /// map the cast accepts are not bodies and are added by `CastErrorRows`.
    /// `TrustCases` posts these same six bodies to the pin's own server, so
    /// the two records cannot drift: the literals live here and only here.
    internal static readonly (string Label, string Body)[] CastBodies =
    {
        ("array", @"{""params"":[1,2]}"),
        ("string", @"{""params"":""text""}"),
        ("integer", @"{""params"":7}"),
        ("real", @"{""params"":7.5}"),
        ("boolean", @"{""params"":true}"),
        ("null", @"{""params"":null}"),
    };

    public static int Run()
    {
        var json = new JsonObject
        {
            ["reals"] = RealRows(),
            ["uuid_text"] = UuidText(),
            ["json_id"] = JsonId(),
            ["osd_as_string"] = AsStringRows(),
            ["string_bodies"] = StringBodyRows(),
            ["malformed_bodies"] = MalformedRows(),
            ["decoder_bodies"] = DecoderRows(),
            ["cast_errors"] = CastErrorRows(),
        };
        Console.WriteLine(json.ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
        return 0;
    }

    /// What the pin's reader makes of each string body, recorded three ways
    /// because one of them is not enough: `units` is what the .NET string holds,
    /// `utf8_hex` is what .NET puts on the wire for it and `serialized_hex` is
    /// what the writer gives back. All three are hex so a lone surrogate cannot
    /// break the record's own encoding.
    static JsonArray StringBodyRows()
    {
        var rows = new JsonArray();
        foreach ((string label, string body) in StringBodies)
        {
            var row = new JsonObject { ["label"] = label, ["body"] = body };
            try
            {
                using var stream = new MemoryStream(Encoding.UTF8.GetBytes(body));
                OSDMap map = (OSDMap)OSDParser.DeserializeJson(stream);
                string text = map["v"].AsString();
                row["ok"] = true;
                row["type"] = map["v"].Type.ToString();
                row["units"] = Units(text);
                row["utf8_hex"] = Convert.ToHexString(Encoding.UTF8.GetBytes(text));
                row["serialized_hex"] = Convert.ToHexString(
                    Encoding.UTF8.GetBytes(OSDParser.SerializeJsonString(map)));
            }
            catch (Exception error)
            {
                row["ok"] = false;
                row["error"] = error.GetType().FullName;
                row["message"] = error.Message;
            }
            rows.Add(row);
        }
        return rows;
    }

    /// What the pin throws for each malformed body, and the message the handler
    /// would copy into the reply.
    static JsonArray MalformedRows()
    {
        var rows = new JsonArray();
        foreach ((string label, string body) in MalformedBodies)
        {
            var row = new JsonObject { ["label"] = label, ["body"] = body };
            try
            {
                using var stream = new MemoryStream(Encoding.UTF8.GetBytes(body));
                OSDMap map = (OSDMap)OSDParser.DeserializeJson(stream);
                row["ok"] = true;
                row["serialized_hex"] = Convert.ToHexString(
                    Encoding.UTF8.GetBytes(OSDParser.SerializeJsonString(map)));
            }
            catch (Exception error)
            {
                row["ok"] = false;
                row["error"] = error.GetType().FullName;
                row["message"] = error.Message;
                row["json_exception"] = IsJsonException(error);
            }
            rows.Add(row);
        }
        return rows;
    }

    /// What `(OSDMap)json["params"]` does for each variant: the six bodies
    /// above, each read through the pin's own reader exactly as a handler sees
    /// it, then the UUID form built in code because no JSON body carries one,
    /// and the map the cast accepts. `cast_params` in
    /// `crates/ferroan-services/src/profiles/handlers.rs` answers each row's
    /// text verbatim, and the handler wraps the throw in the server's
    /// `[BASE HTTP SERVER]:` form (BaseHttpServer.cs 1471-1477).
    static JsonArray CastErrorRows()
    {
        var rows = new JsonArray();
        foreach ((string label, string body) in CastBodies)
        {
            // The member's own JSON text, what a request envelope carries: the
            // body minus its wrapper on both ends.
            string literal = body["{\"params\":".Length..^1];
            rows.Add(CastRow(label, literal, () =>
            {
                using var stream = new MemoryStream(Encoding.UTF8.GetBytes(body));
                OSDMap map = (OSDMap)OSDParser.DeserializeJson(stream);
                return (OSDMap)map["params"];
            }));
        }
        rows.Add(CastRow("uuid", null, () => (OSDMap)OSD.FromUUID(UUID.Zero)));
        rows.Add(CastRow("map", null, () => (OSDMap)new OSDMap()));
        return rows;
    }

    /// One cast, in the `{ok, value}` / `{ok, error, message}` shape the rest
    /// of this file records throws in. The success row carries the map's member
    /// count, which is what tells the accepted cast apart from a read that
    /// produced nothing.
    static JsonObject CastRow(string label, string literal, Func<OSDMap> cast)
    {
        var row = new JsonObject { ["label"] = label };
        if (literal is not null)
        {
            row["params_literal"] = literal;
        }
        try
        {
            row["ok"] = true;
            row["count"] = cast().Count;
        }
        catch (Exception error)
        {
            row["ok"] = false;
            row["error"] = error.GetType().Name;
            row["message"] = error.Message;
        }
        return row;
    }

    /// What the pin's reader makes of each BOM-encoded body, recorded the same
    /// three ways as `string_bodies`.
    static JsonArray DecoderRows()
    {
        var rows = new JsonArray();
        foreach ((string label, string text, int codec) in DecoderBodies)
        {
            var row = new JsonObject
            {
                ["label"] = label,
                ["codec"] = codec,
                // The bytes the pin read, so a test drives the same body rather
                // than re-encoding the text and hoping it agrees.
                ["body_hex"] = Convert.ToHexString(Encode(text, codec)),
            };
            try
            {
                using var stream = new MemoryStream(Encode(text, codec));
                OSDMap map = (OSDMap)OSDParser.DeserializeJson(stream);
                string value = map["v"].AsString();
                row["ok"] = true;
                row["type"] = map["v"].Type.ToString();
                row["units"] = Units(value);
                row["utf8_hex"] = Convert.ToHexString(Encoding.UTF8.GetBytes(value));
                row["serialized_hex"] = Convert.ToHexString(
                    Encoding.UTF8.GetBytes(OSDParser.SerializeJsonString(map)));
            }
            catch (Exception error)
            {
                row["ok"] = false;
                row["error"] = error.GetType().FullName;
                row["message"] = error.Message;
            }
            rows.Add(row);
        }
        return rows;
    }

    /// The UTF-16 code units of a .NET string, which is what it can hold that a
    /// Rust `char` cannot.
    static JsonArray Units(string text)
    {
        var units = new JsonArray();
        foreach (char unit in text)
        {
            units.Add((int)unit);
        }
        return units;
    }

    /// Whether the throw is a `LitJson.JsonException`, the one type
    /// `HandleJsonRpcRequests` catches.
    static bool IsJsonException(Exception error)
    {
        for (Type type = error.GetType(); type is not null; type = type.BaseType)
        {
            if (type.FullName == "LitJson.JsonException")
            {
                return true;
            }
        }
        return false;
    }

    /// `OSD.AsString` of each form, and the JSON the same value writes as.
    static JsonArray AsStringRows()
    {
        var rows = new JsonArray();
        foreach ((string label, OSD value) in AsStringForms)
        {
            var row = new JsonObject
            {
                ["label"] = label,
                ["type"] = value.Type.ToString(),
                ["as_string"] = Guard(() => value.AsString()),
                ["json"] = Guard(() => OSDParser.SerializeJsonString(value)),
            };
            if (value.Type == OSDType.Real)
            {
                // `NaN` and the infinities have no JSON number that round trips
                // to them, so the value is carried by its bits.
                row["bits"] = BitConverter.DoubleToInt64Bits(value.AsReal()).ToString("x16");
            }
            rows.Add(row);
        }
        return rows;
    }

    /// What the pin's own reader makes of each body, and whether the throw it
    /// raises is the one `HandleJsonRpcRequests` catches. A body it reads answers
    /// 200 with the `id`'s `AsString`; a `LitJson.JsonException` is caught and
    /// answered `-32604` with the message; any other throw escapes to the 500
    /// with no body, which is the shape the capture records.
    static JsonArray JsonId()
    {
        var rows = new JsonArray();
        foreach (string literal in IdLiterals)
        {
            string body = "{\"jsonrpc\":\"2.0\",\"id\":" + literal + ",\"method\":\"no_such\"}";
            var row = new JsonObject { ["literal"] = literal, ["body"] = body };
            try
            {
                using var stream = new MemoryStream(Encoding.UTF8.GetBytes(body));
                OSDMap map = (OSDMap)OSDParser.DeserializeJson(stream);
                OSD id = map["id"];
                row["ok"] = true;
                row["id_type"] = id.Type.ToString();
                row["as_string"] = id.AsString();
                // The reply's opening for this id, written by the pin's own
                // serializer. The handler copies `AsString` into
                // `JsonRpcResponse.Id`, whose setter is
                // `Reply["id"] = OSD.FromString(value)`, so the reply carries the
                // *text* as a string and not the value the body boxed: a Real id
                // goes out quoted, a boolean id goes out as `"1"`, and an id whose
                // `AsString` is empty is dropped from the map entirely. The map's
                // own serialization is what the end-to-end test compares against,
                // because a non-ASCII `AsString` is escaped there rather than
                // written raw.
                row["id_json"] = Guard(() =>
                {
                    var reply = new OSDMap();
                    reply["id"] = OSD.FromString(id.AsString());
                    return OSDParser.SerializeJsonString(reply);
                });
            }
            catch (Exception error)
            {
                row["ok"] = false;
                row["error"] = error.GetType().FullName;
                row["message"] = error.Message;
                // The catch clause names `LitJson.JsonException`, so the type is
                // matched by name up the chain rather than referenced: the
                // oracle then needs no compile-time dependency on the lexer.
                bool jsonException = false;
                for (Type type = error.GetType(); type is not null; type = type.BaseType)
                    jsonException |= type.FullName == "LitJson.JsonException";
                row["json_exception"] = jsonException;
            }
            rows.Add(row);
        }
        return rows;
    }

    static JsonArray RealRows()
    {
        var rows = new JsonArray();
        foreach ((string label, double value) in Reals)
        {
            var row = new JsonObject
            {
                ["label"] = label,
                // The bits, so the Rust side rebuilds the same f64 and so a
                // negative zero survives the record.
                ["bits"] = BitConverter.DoubleToInt64Bits(value).ToString("x16"),
                ["as_string"] = Guard(() => OSD.FromReal(value).AsString()),
                ["json"] = Guard(() => OSDParser.SerializeJsonString(OSD.FromReal(value))),
                // The two .NET texts the port's doc comment names, recorded
                // beside the OSD answers so a divergence from the OSD writer can
                // be told apart from a reading of the wrong target.
                ["to_string_invariant"] = Guard(() => value.ToString(CultureInfo.InvariantCulture)),
                ["to_string_g_invariant"] = Guard(() => value.ToString("G", CultureInfo.InvariantCulture)),
            };
            rows.Add(row);
        }
        return rows;
    }

    static JsonArray UuidText()
    {
        var rows = new JsonArray();
        foreach (string text in UuidTexts)
        {
            var row = new JsonObject
            {
                ["input"] = text,
                // What the store's own conversion probe answers, which is the
                // rule the wire layer's doc comment cites.
                ["try_parse"] = Guard(() =>
                {
                    bool ok = UUID.TryParse(text, out UUID value);
                    return new JsonObject { ["ok"] = ok, ["value"] = ok ? value.ToString() : null };
                }),
                ["new_uuid"] = Guard(() => new JsonObject
                {
                    ["ok"] = true,
                    ["value"] = new UUID(text).ToString(),
                }),
                // What the wire layer actually does with it: a request body
                // carries a UUID field as a JSON string, so the map holds an
                // OSDString and `DeserializeMembers` is what reads it in.
                ["field"] = Guard(() =>
                {
                    var map = new OSDMap();
                    map["ClassifiedId"] = OSD.FromString(text);
                    object instance = new UserClassifiedAdd();
                    OSD.DeserializeMembers(ref instance, map);
                    return ((UserClassifiedAdd)instance).ClassifiedId.ToString();
                }),
            };
            rows.Add(row);
        }
        return rows;
    }

    /// One answer or the throw that replaced it. A plain string becomes
    /// `{ok: true, value}`, so every recorded field has the one shape.
    static JsonObject Guard(Func<string> body)
    {
        try
        {
            return new JsonObject { ["ok"] = true, ["value"] = body() };
        }
        catch (Exception error)
        {
            return Guarded(error);
        }
    }

    static JsonObject Guard(Func<JsonObject> body)
    {
        try
        {
            return body();
        }
        catch (Exception error)
        {
            return Guarded(error);
        }
    }

    static JsonObject Guarded(Exception error) => new()
    {
        ["ok"] = false,
        ["error"] = error.GetType().Name,
        ["message"] = error.Message,
    };
}