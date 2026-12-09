// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Nini oracle for the Ferroan library reader (Q400).
//
// Runs the pinned stack — Nini 0.9.2.16's XmlConfigSource and OpenMetaverse
// 1.2.9's Utils on .NET 10.0.14 — over the constructed library documents
// and the .NET name and encoding tables, and records every verdict. The
// Rust side compares its library reader against the recorded verdicts:
// crates/ferroan-region/tests/library_review.rs and the name-table test in
// crates/ferroan-services/src/library.rs read fixtures/nini/round.txt.
//
// It writes fixtures/nini/round.txt; ordinary `cargo xtask check` does not
// run it. See README.md.

using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;

static class NiniOracle
{
    static string TempDir = Path.Combine(Path.GetTempPath(), "nini-oracle-" + Guid.NewGuid().ToString("N"));

    static int Main(string[] args)
    {
        if (args.Length != 1)
        {
            Console.Error.WriteLine("usage: NiniOracle <output-directory>");
            return 1;
        }
        // The fixture records this exact stack: the name table and the
        // encoding registry are the runtime's and the package's, and a
        // later runtime could move either.
        string runtime = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
        if (!runtime.Contains("10.0.14", StringComparison.Ordinal))
        {
            Console.Error.WriteLine("runtime " + runtime + "; the fixture records .NET 10.0.14");
            return 1;
        }
        string nini = typeof(XmlConfigSource).Assembly.GetName().Version?.ToString() ?? "?";
        if (nini != "0.9.2.16")
        {
            Console.Error.WriteLine("nini " + nini + "; the fixture records 0.9.2.16");
            return 1;
        }
        string openmetaverse = typeof(OpenMetaverse.Utils).Assembly.GetName().Version?.ToString() ?? "?";

        Directory.CreateDirectory(args[0]);
        string roundPath = Path.Combine(args[0], "round.txt");
        Directory.CreateDirectory(TempDir);
        TextWriter original = Console.Out;
        // The replacement-fallback UTF-8, not File.CreateText's exception
        // fallback: the pinned reader hands a stray lone surrogate back in
        // a value now and then, and the console replaced it with U+FFFD on
        // the way out, so the recorded rounds carry U+FFFD there. The
        // fixture keeps that byte shape.
        using var round = new StreamWriter(
            File.Open(roundPath, FileMode.Create, FileAccess.Write, FileShare.Read),
            new UTF8Encoding(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: false));
        Console.SetOut(new TeeWriter(original, round));
        int status;
        try
        {
            Console.WriteLine($"env runtime={runtime} nini={nini} openmetaverse={openmetaverse}");
            NiniCases();
            Console.WriteLine("=== OpenMetaverse Utils ===");
            ChatCases();
            Console.WriteLine("=== review round 6: FIX 1..4 cases ===");
            ReviewFixCases();
            Console.WriteLine("=== review round 7: encoding-name sweep ===");
            EncodingSweep();
            Console.WriteLine("=== review round 8: XML name production sweep ===");
            NameSweep();
            Console.WriteLine("=== review round 9: encoding registry and decode ===");
            RegistryDump();
            Console.WriteLine("=== review round 10: name-table reflection scan ===");
            TableScan();
            Console.WriteLine("=== review round 11: name-check functions and odd encodings ===");
            NameFuncScan();
            OddEncodings();
            Console.WriteLine("=== review round 12: CharProperties table dump ===");
            TableDump();
            Console.WriteLine("=== review round 13: strict-vs-lenient utf-8 and colon names ===");
            Utf8Strictness();
            Console.WriteLine("=== review round 14: registry keys and remaining edges ===");
            RegistryKeys();
            EdgeCases();
            Console.WriteLine("=== review round 15: DTD subset shapes ===");
            DtdCases();
            Console.WriteLine("=== review round 16: external DTDs and value edges ===");
            DtdEdges();
            Console.WriteLine("=== review round 17: colon entity references ===");
            ColonRefs();
            Console.WriteLine("=== review round 18: subset keyword strictness ===");
            SubsetEdges();
            Console.WriteLine("=== review round 19: name table dump and reader verify ===");
            NameTableRound();
            Console.WriteLine("=== review round 20: encoding alias table ===");
            AliasTableRound();
            Console.WriteLine("=== review round 21: attribute count bound ===");
            AttrBoundRound();
            Console.WriteLine("=== review round 22: numeric reference code points ===");
            NumRefCodes();
            status = 0;
        }
        catch (Exception exception)
        {
            Console.WriteLine($"ORACLE FAILURE {exception.GetType().Name}: {exception.Message}");
            status = 1;
        }
        finally
        {
            Console.SetOut(original);
            Directory.Delete(TempDir, true);
        }
        Console.Error.WriteLine($"wrote {roundPath}");
        return status;
    }

    // --- round 19: the reader's name table, swept and verified ---

    // The round-8 boundary points, shared with the name sweep and the
    // reader verification below.
    static readonly uint[] NameSweepPoints =
    {
        0x00B6, 0x00B7, 0x00B8, 0x00BF, 0x00C0, 0x00D6, 0x00D7, 0x00D8, 0x00F6, 0x00F7,
        0x00F8, 0x00FF, 0x0100, 0x0131, 0x02B0, 0x0300, 0x036F, 0x0370, 0x037D, 0x0387,
        0x0670, 0x0900, 0x200B, 0x2028, 0x3007, 0x3021, 0xE000, 0xF8FF, 0xFEFF, 0x10000,
        0x10FFFD, 0x20000,
    };

    static void NameTableRound()
    {
        // Touch the XML stack so System.Private.Xml is loaded before the
        // assembly scan.
        ReaderVerdict("<Nini/>");
        var xmlAssembly = AppDomain.CurrentDomain.GetAssemblies()
            .First(a => a.GetName().Name == "System.Private.Xml");
        var charType = xmlAssembly.GetType("System.Xml.XmlCharType");
        var convertType = xmlAssembly.GetType("System.Xml.XmlConvert");

        // The table Ferroan carries: the reader's own name productions,
        // swept over every UTF-16 code unit.
        var xml4eStart = Sweep(CharFn(charType, "IsStartNCNameCharXml4e"));
        var xml4eChar = Sweep(CharFn(charType, "IsNameCharXml4e"));
        Console.WriteLine($"nametable start: {string.Join(" ", Ranges(xml4eStart))}");
        Console.WriteLine($"nametable char: {string.Join(" ", Ranges(xml4eChar))}");

        // The look-alike functions, compared to the table above. The
        // XmlConvert pair is the trap the second-pass review flagged: its
        // continuation function is the NCName production and refuses the
        // colon the reader's table carries inside 0030-003A.
        var singleStart = Sweep(CharFn(charType, "IsStartNCNameSingleChar"));
        var singleChar = Sweep(CharFn(charType, "IsNameSingleChar"));
        var convertStart = Sweep(StringFn(convertType, "IsStartNCNameChar"));
        var convertChar = Sweep(StringFn(convertType, "IsNCNameChar"));
        Console.WriteLine($"candiff xml4e single: {Diff(xml4eStart, xml4eChar, singleStart, singleChar)}");
        Console.WriteLine($"candiff xml4e convert: {Diff(xml4eStart, xml4eChar, convertStart, convertChar)}");

        // The reader itself at every boundary point, start, continuation
        // and attribute-name position: the swept functions must agree with
        // the document verdicts everywhere.
        int mismatches = 0;
        foreach (uint point in NameSweepPoints)
        {
            string ch = char.ConvertFromUtf32((int)point);
            foreach (var (pos, doc, useStart) in new[]
            {
                ("name-start", "<Nini><" + ch + "ab/></Nini>", true),
                ("name-cont", "<Nini><a" + ch + "b/></Nini>", false),
                ("attr-start", "<Nini><Foo " + ch + "ab=\"1\"/></Nini>", true),
            })
            {
                string reader = ReaderVerdict(doc);
                // A code point above U+FFFF reaches the reader as a
                // surrogate pair; the table carries no property for a
                // unit above the BMP, so the function cannot accept it.
                bool fn = point <= 0xFFFF
                    && (useStart ? xml4eStart[(uint)ch[0]] : xml4eChar[(uint)ch[0]]);
                bool match = (reader == "ok") == fn;
                if (!match)
                {
                    mismatches++;
                }
                Console.WriteLine(
                    $"verify {pos}-{point:X} reader={reader} xml4e={(fn ? "ok" : "refused")} match={(match ? "yes" : "NO")}");
            }
        }
        Console.WriteLine($"verify mismatches: {mismatches}");
    }

    static bool[] Sweep(Func<char, bool> fn)
    {
        var table = new bool[0x10000];
        for (uint unit = 0; unit < 0x10000; unit++)
        {
            table[unit] = Safe(fn, (char)unit);
        }
        return table;
    }

    static string Diff(bool[] aStart, bool[] aChar, bool[] bStart, bool[] bChar) =>
        $"start: {(TablesEqual(aStart, bStart) ? "identical" : TableDiff(aStart, bStart))}; "
        + $"char: {(TablesEqual(aChar, bChar) ? "identical" : TableDiff(aChar, bChar))}";

    static bool TablesEqual(bool[] a, bool[] b)
    {
        for (int unit = 0; unit < 0x10000; unit++)
        {
            if (a[unit] != b[unit]) return false;
        }
        return true;
    }

    static string TableDiff(bool[] a, bool[] b)
    {
        for (int unit = 0; unit < 0x10000; unit++)
        {
            if (a[unit] != b[unit])
                return $"first-diff {unit:X4} (xml4e={(a[unit] ? "yes" : "no")}, other={(b[unit] ? "yes" : "no")})";
        }
        return "no difference";
    }

    static Func<char, bool> CharFn(Type type, string name)
    {
        var method = type.GetMethod(name, BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static);
        if (method == null) throw new MissingMethodException(type.FullName + "::" + name);
        return c => (bool)method.Invoke(null, new object[] { c });
    }

    static Func<char, bool> StringFn(Type type, string name)
    {
        var method = type.GetMethod(name, BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static);
        if (method == null) throw new MissingMethodException(type.FullName + "::" + name);
        var param = method.GetParameters()[0].ParameterType;
        if (param == typeof(string))
            return c => (bool)method.Invoke(null, new object[] { c.ToString() });
        if (param == typeof(char))
            return c => (bool)method.Invoke(null, new object[] { c });
        throw new NotSupportedException(param.FullName);
    }

    static bool Safe(Func<char, bool> fn, char c)
    {
        try
        {
            return fn(c);
        }
        catch (TargetInvocationException)
        {
            return false;
        }
    }

    static string ReaderVerdict(string doc)
    {
        string path = Path.Combine(TempDir, "verify.xml");
        File.WriteAllText(path, doc);
        try
        {
            var source = new XmlConfigSource(path);
            return "ok";
        }
        catch (Exception)
        {
            return "refused";
        }
    }

    static List<string> Ranges(bool[] table)
    {
        var ranges = new List<string>();
        int start = -1;
        for (int i = 0; i <= 0x10000; i++)
        {
            bool set = i < 0x10000 && table[i];
            if (set && start < 0) start = i;
            if (!set && start >= 0)
            {
                ranges.Add(start == i - 1 ? start.ToString("X4") : $"{start:X4}-{i - 1:X4}");
                start = -1;
            }
        }
        return ranges;
    }

    // --- round 20: the encoding alias table, one machine-readable line ---

    static void AliasTableRound()
    {
        // The verdict the pin's reader gives a document whose declaration
        // names each candidate, over an eight-bit and a wide document. The
        // enc8-*/encw-*/odd-* cases above carry the same verdicts under
        // the escaped ids the tests cite; these lines carry the names.
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>";
        foreach (string name in AliasNames.Concat(OddNames).Distinct())
        {
            if (name.Length == 0) continue;
            string xml = "<?xml version=\"1.0\" encoding=\"" + name + "\"?>" + doc;
            AliasCase(name, "8bit", Encoding.UTF8.GetBytes(xml));
            byte[] wide = Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(xml)).ToArray();
            AliasCase(name, "wide", wide);
        }
    }

    static void AliasCase(string name, string layout, byte[] bytes)
    {
        string path = Path.Combine(TempDir, "alias.xml");
        File.WriteAllBytes(path, bytes);
        try
        {
            XmlConfigSource source = new XmlConfigSource(path);
            var parts = new List<string>();
            foreach (IConfig config in source.Configs)
            {
                var keys = new List<string>();
                foreach (string key in config.GetKeys())
                    keys.Add(key + ":" + EscapeForText(config.Get(key)));
                parts.Add(EscapeForText(config.Name) + "=" + string.Join(",", keys));
            }
            Console.WriteLine($"alias|{name}|{layout}|OK [{string.Join("; ", parts)}] (count {source.Configs.Count})");
        }
        catch (Exception exception)
        {
            Console.WriteLine(
                $"alias|{name}|{layout}|REFUSED|{exception.GetType().Name}: {exception.Message.Split('\n')[0]}");
        }
    }

    // --- round 21: the attribute count bound ---

    static void AttrBoundRound()
    {
        // The pin's reader has no attribute-count bound: a tag carrying
        // 300 distinct attributes loads. Ferroan refuses past
        // library.element-attrs (docs/LIMITS.md); the names are distinct
        // because a repeated name is refused however few (probe: dup-attr).
        foreach (int count in new[] { 100, 300 })
        {
            var doc = new StringBuilder("<Nini");
            for (int i = 0; i < count; i++)
                doc.Append($" a{i}=\"\"");
            doc.Append("><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>");
            NiniCase($"attrs-{count}-distinct", Encoding.UTF8.GetBytes(doc.ToString()));
        }
    }

    // --- round 22: what the reader contributes for numeric references ---

    static void NumRefCodes()
    {
        // The code points the reader hands back for the numeric-reference
        // cases the round-1 rounds printed lossily. A lone surrogate
        // arrives as the surrogate itself and an over-range reference as
        // two U+DC00 units; NUL arrives as NUL; an adjacent high/low pair
        // arrives as the pair, one scalar outside the BMP. Ferroan cannot
        // carry a lone surrogate in a Rust string and substitutes U+FFFD
        // (docs/found/Q400.md); the pair a Rust string can carry is the
        // open divergence recorded there.
        var cases = new (string Label, string Doc)[]
        {
            ("lone-high", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#xD800;\"/></Section></Nini>"),
            ("over-range", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#x110000;\"/></Section></Nini>"),
            ("nul", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#0;\"/></Section></Nini>"),
            ("pair", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#xD83D;&#xDE00;\"/></Section></Nini>"),
            ("pair-reversed", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#xDE00;&#xD83D;\"/></Section></Nini>"),
            ("pair-split", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#xD83D;x&#xDE00;\"/></Section></Nini>"),
            ("max", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#x10FFFF;\"/></Section></Nini>"),
            ("d7ff", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#xD7FF;\"/></Section></Nini>"),
            ("e000", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#xE000;\"/></Section></Nini>"),
        };
        foreach (var (label, doc) in cases)
        {
            string path = Path.Combine(TempDir, "numref.xml");
            File.WriteAllText(path, doc);
            try
            {
                XmlConfigSource source = new XmlConfigSource(path);
                foreach (IConfig config in source.Configs)
                    foreach (string key in config.GetKeys())
                    {
                        string value = config.Get(key);
                        string codes = string.Join(",", value.Select(c => "U+" + ((int)c).ToString("X4")));
                        Console.WriteLine($"numref-codes {label}: [{codes}]");
                    }
            }
            catch (Exception exception)
            {
                Console.WriteLine(
                    $"numref-codes {label}: EXCEPTION {exception.GetType().Name}: {exception.Message.Split('\n')[0]}");
            }
        }
    }

    sealed class TeeWriter : TextWriter
    {
        private readonly TextWriter _first;
        private readonly TextWriter _second;

        public TeeWriter(TextWriter first, TextWriter second)
        {
            _first = first;
            _second = second;
        }

        public override void Write(char value)
        {
            _first.Write(value);
            _second.Write(value);
        }

        public override void Write(string value)
        {
            _first.Write(value);
            _second.Write(value);
        }

        public override System.Text.Encoding Encoding => System.Text.Encoding.UTF8;
    }

    static void ColonRefs()
    {
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
        NiniCase("colon-ref-undeclared-attr", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"x\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&a:b;\"/></Section></Nini>"));
        NiniCase("colon-ref-declared-text", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY a:b \"1\">]><Nini><Ignored>&a:b;</Ignored>" + doc.Substring(6) ));
        NiniCase("colon-ref-declared-attr-simple", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY a:b \"1\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&a:b;\"/></Section></Nini>"));
        NiniCase("colon-ref-numeric-attr", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"x\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#65;\"/></Section></Nini>"));
    }

    static void SubsetEdges()
    {
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
        string use = "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>";
        NiniCase("dtd-unknown-kw", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!FOO bar>]>" + doc));
        NiniCase("dtd-entity-lower", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!entity e \"429\">]>" + use));
        NiniCase("dtd-element-lower", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!element Nini (Section+)>]>" + doc));
        NiniCase("dtd-comment-only-subset", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!-- c -->]>" + doc));
        NiniCase("dtd-empty-subset", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini []>" + doc));
        NiniCase("dtd-ext-and-subset", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini SYSTEM \"library.dtd\" [<!ENTITY e \"429\">]>" + use));
        NiniCase("dtd-entity-system-unquoted", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e SYSTEM x>]>" + use));
        NiniCase("dtd-entity-public-one-id", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e PUBLIC \"pub\">]>" + use));
        NiniCase("dtd-attlist-lower-ok", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ATTLIST Nini name CDATA #IMPLIED>]>" + doc));
        NiniCase("dtd-entity-then-junk", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"429\">junk]>" + doc));
        NiniCase("dtd-entity-value-gt", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"a>b\">]>" + use));
        NiniCase("dtd-numeric-ref-in-value", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"&#x34;&#x32;&#x39;\">]>" + use));
        NiniCase("dtd-entity-external-text-nested", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY x SYSTEM \"ext.txt\"><!ENTITY e \"&x;429\">]><Nini><Section Name=\"S\">&e;<Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
    }

    static void NiniCase(string id, byte[] bytes)
    {
        string path = Path.Combine(TempDir, id + ".xml");
        File.WriteAllBytes(path, bytes);
        Console.WriteLine($"--- {id} ---");
        try
        {
            XmlConfigSource source = new XmlConfigSource(path);
            foreach (IConfig config in source.Configs)
            {
                foreach (string key in config.GetKeys())
                    Console.WriteLine($"[{config.Name}] {key} = {Digest(EscapeForText(config.Get(key)))}");
                if (config.GetKeys().Length == 0)
                    Console.WriteLine($"[{config.Name}] (no keys)");
            }
            if (source.Configs.Count == 0)
                Console.WriteLine("(no configs)");
        }
        catch (Exception exception)
        {
            Console.WriteLine($"EXCEPTION {exception.GetType().Name}: {exception.Message}");
        }
    }

    // A value over 256 characters is recorded as its head, its length and
    // its SHA-256: the wide-expansion probe would otherwise print two
    // megabytes of x's into the fixture.
    static string Digest(string value)
    {
        if (value.Length <= 256)
            return value;
        byte[] hash = SHA256.HashData(Encoding.UTF8.GetBytes(value));
        return $"{value[..64]}...[{value.Length} chars, sha256 {Convert.ToHexString(hash).ToLowerInvariant()}]";
    }

    // Characters with no readable text form are escaped as `\uXXXX` text
    // so the fixture stays plain text and records what the reader
    // returned: a lone surrogate has no UTF-8 form — the console and
    // every byte encoding replaced it with U+FFFD on the way out, and the
    // round-1 transcription read that as the reader's own value (probe:
    // the numref-codes round) — and a NUL, which the pin contributes for
    // `&#0;` and the F002 bytes, would make the whole file binary to git
    // and grep.
    static string EscapeForText(string value)
    {
        if (!value.Any(c => char.IsSurrogate(c) || c == '\0'))
            return value;
        var sb = new StringBuilder(value.Length);
        foreach (char c in value)
        {
            if (char.IsSurrogate(c) || c == '\0')
                sb.Append($"\\u{(int)c:X4}");
            else
                sb.Append(c);
        }
        return sb.ToString();
    }

    static void NiniCases()
    {
        string wellFormed = "<Nini>\n" +
            "  <Section Name=\"OpenSim Standard Library\">\n" +
            "    <Key Name=\"RootVersion\" Value=\"429\"/>\n" +
            "  </Section>\n" +
            "  <Section Name=\"Textures Library\">\n" +
            "    <Key Name=\"foldersFile\" Value=\"folders.xml\"/>\n" +
            "    <Key Name=\"itemsFile\" Value=\"items.xml\"/>\n" +
            "  </Section>\n" +
            "</Nini>\n";
        NiniCase("well-formed", Encoding.UTF8.GetBytes(wellFormed));

        // FIX 1: complete sections, missing closing document tag.
        NiniCase("missing-close", Encoding.UTF8.GetBytes("<Nini>\n" +
            "  <Section Name=\"OpenSim Standard Library\">\n" +
            "    <Key Name=\"RootVersion\" Value=\"429\"/>\n" +
            "  </Section>\n"));

        // FIX 2: a Key-like element name after the real root version.
        NiniCase("key-acute", Encoding.UTF8.GetBytes("<Nini>\n" +
            "  <Section Name=\"S\">\n" +
            "    <Key Name=\"RootVersion\" Value=\"429\"/>\n" +
            "    <Keyé Name=\"RootVersion\" Value=\"7\"/>\n" +
            "  </Section>\n" +
            "</Nini>\n"));

        // FIX 2: UTF-16 LE with BOM copy of the well-formed file.
        NiniCase("utf16le-bom", Encoding.Unicode.GetPreamble()
            .Concat(Encoding.Unicode.GetBytes(wellFormed)).ToArray());

        // UTF-16 BE with BOM.
        NiniCase("utf16be-bom", Encoding.BigEndianUnicode.GetPreamble()
            .Concat(Encoding.BigEndianUnicode.GetBytes(wellFormed)).ToArray());

        // UTF-8 with BOM.
        NiniCase("utf8-bom", Encoding.UTF8.GetPreamble()
            .Concat(Encoding.UTF8.GetBytes(wellFormed)).ToArray());

        // Element name case.
        NiniCase("upper-case", Encoding.UTF8.GetBytes("<NINI>\n<SECTION NAME=\"S\"><KEY NAME=\"RootVersion\" VALUE=\"429\"/></SECTION>\n</NINI>\n"));
        NiniCase("lower-case", Encoding.UTF8.GetBytes("<nini>\n<section name=\"s\"><key name=\"RootVersion\" value=\"429\"/></section>\n</nini>\n"));

        // Attribute name case.
        NiniCase("attr-lower", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key name=\"RootVersion\" value=\"429\"/></Section></Nini>"));
        NiniCase("attr-upper", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key NAME=\"RootVersion\" VALUE=\"429\"/></Section></Nini>"));

        // Duplicate keys in one section.
        NiniCase("duplicate-keys", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"RootVersion\" Value=\"7\"/></Section></Nini>"));

        // Entities in quoted attribute values.
        NiniCase("entities", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S&amp;T\"><Key Name=\"foldersFile\" Value=\"a&amp;b\"/><Key Name=\"q\" Value=\"x&quot;y\"/></Section></Nini>"));

        // Lowercase section element under a correct root.
        NiniCase("lower-section", Encoding.UTF8.GetBytes("<Nini><section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></section></Nini>"));

        // A longer element name that starts with Section.
        NiniCase("section-extra", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><SectionExtra Name=\"E\"><Key Name=\"x\" Value=\"1\"/></SectionExtra></Nini>"));

        // An extra attribute on a Key.
        NiniCase("key-extra-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\" Extra=\"1\"/></Section></Nini>"));

        // No BOM, no declaration, plain UTF-8.
        NiniCase("utf8-no-bom", Encoding.UTF8.GetBytes(wellFormed));

        // Key element with a name continuation character.
        NiniCase("key-acute-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Keyé Name=\"Other\" Value=\"1\"/></Section></Nini>"));

        // Well-formed XML that is not a Nini library.
        NiniCase("foreign-root", Encoding.UTF8.GetBytes("<foo><bar/></foo>"));

        // encoding declaration, no BOM.
        NiniCase("decl-utf16-no-bom", Encoding.UTF8.GetBytes("<?xml version=\"1.0\" encoding=\"utf-16\"?>\n<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // Mismatched closing tag.
        NiniCase("mismatched-close", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></SectionX></Nini>"));

        // Unclosed Key element.
        NiniCase("unclosed-key", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"></Section></Nini>"));

        // Comment inside a section, and a comment outside.
        NiniCase("comments", Encoding.UTF8.GetBytes("<!-- lead --><Nini><Section Name=\"S\"><!-- inner --><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini><!-- tail -->"));

        // Unterminated comment.
        NiniCase("unterminated-comment", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><!-- open"));

        // Empty file.
        NiniCase("empty", Array.Empty<byte>());

        // Only a declaration.
        NiniCase("decl-only", Encoding.UTF8.GetBytes("<?xml version=\"1.0\"?>"));

        // Section without a Name attribute.
        NiniCase("section-no-name", Encoding.UTF8.GetBytes("<Nini><Section><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // Key without Value.
        NiniCase("key-no-value", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\"/></Section></Nini>"));

        // Key without Name.
        NiniCase("key-no-name", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Value=\"429\"/></Section></Nini>"));

        // Nested sections.
        NiniCase("nested-sections", Encoding.UTF8.GetBytes("<Nini><Section Name=\"Outer\"><Section Name=\"Inner\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Section></Nini>"));

        // Two root elements.
        NiniCase("two-roots", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini><Nini/>"));

        // Text between sections.
        NiniCase("text-nodes", Encoding.UTF8.GetBytes("<Nini>loose text<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section>tail</Nini>"));

        // CDATA in a value.
        NiniCase("cdata", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"foldersFile\" Value=\"<![CDATA[a&b]]>\"/></Section></Nini>"));

        // Single-quoted attributes.
        NiniCase("single-quotes", Encoding.UTF8.GetBytes("<Nini><Section Name='S'><Key Name='RootVersion' Value='429'/></Section></Nini>"));

        // Unquoted attribute.
        NiniCase("unquoted-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=S><Key Name=RootVersion Value=429/></Section></Nini>"));

        // Raw control byte in text (invalid XML 1.0).
        NiniCase("control-byte", new byte[] { 0x3C, 0x4E, 0x69, 0x6E, 0x69, 0x3E, 0x1, 0x3C, 0x2F, 0x4E, 0x69, 0x6E, 0x69, 0x3E });

        // Bare ampersand in a value (invalid XML).
        NiniCase("bare-amp", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"foldersFile\" Value=\"a&b\"/></Section></Nini>"));

        // Invalid UTF-8 bytes.
        NiniCase("invalid-utf8", new byte[] { 0x3C, 0x4E, 0x69, 0x6E, 0x69, 0x3E, 0xC3, 0x28, 0x3C, 0x2F, 0x4E, 0x69, 0x6E, 0x69, 0x3E });

        // UTF-16 LE without BOM, with an encoding declaration.
        byte[] decl = Encoding.ASCII.GetBytes("<?xml version=\"1.0\" encoding=\"utf-16le\"?>\n");
        NiniCase("utf16le-decl-no-bom", decl.Concat(Encoding.Unicode.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>")).ToArray());

        // Odd UTF-16 length (truncated surrogate pair / half code unit).
        NiniCase("utf16le-odd", Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>")).Concat(new byte[] { 0x41 }).ToArray());

        // Stray lone surrogate in UTF-16.
        NiniCase("utf16le-lone-surrogate", Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>\uD800")).ToArray());

        // --- second round: parser-surface edges ---

        // A prefixed Section name.
        NiniCase("prefixed-section", Encoding.UTF8.GetBytes("<Nini xmlns:foo=\"http://x\"><foo:Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></foo:Section></Nini>"));

        // Double dash inside a comment.
        NiniCase("comment-double-dash", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><!-- a -- b --><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // DOCTYPE without and with an internal subset.
        NiniCase("doctype", Encoding.UTF8.GetBytes("<!DOCTYPE Nini><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("doctype-subset", Encoding.UTF8.GetBytes("<!DOCTYPE Nini [<!ENTITY e \"x\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // Whitespace before the declaration.
        NiniCase("space-before-decl", Encoding.UTF8.GetBytes(" <?xml version=\"1.0\"?><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // LE BOM with a BE declaration.
        NiniCase("bom-decl-mismatch", Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes("<?xml version=\"1.0\" encoding=\"utf-16be\"?><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>")).ToArray());

        // Text after the root element.
        NiniCase("text-after-root", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>trailing"));
        NiniCase("space-after-root", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini> \t\n"));

        // Duplicate attribute in one tag.
        NiniCase("dup-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\" Name=\"T\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // Upper-case Key under a correct root.
        NiniCase("upper-key", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><KEY Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // An encoding name .NET Core has no built-in provider for.
        NiniCase("decl-cp1252-ascii", Encoding.UTF8.GetBytes("<?xml version=\"1.0\" encoding=\"windows-1252\"?><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // A non-declaration PI at the start and a plain PI.
        NiniCase("plain-pi", Encoding.UTF8.GetBytes("<?php echo '<?xml version=\"1.0\"?>' ?><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // BOM-less UTF-16LE content, no declaration: null-pattern sniffing.
        NiniCase("utf16le-no-bom-nodecl", Encoding.Unicode.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // BOM-less UTF-16BE content, no declaration.
        NiniCase("utf16be-no-bom-nodecl", Encoding.BigEndianUnicode.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // Declared ISO-8859-1 with a high byte (the 0312 review's case).
        NiniCase("decl-latin1-high", Encoding.Latin1.GetBytes("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><Nini><Section Name=\"Café\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // A > inside a quoted attribute value.
        NiniCase("gt-in-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"a>b\"/></Section></Nini>"));

        // Self-closing Section and Key.
        NiniCase("self-closing", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section><Section Name=\"T\"/></Nini>"));

        // A Key with children.
        NiniCase("key-with-children", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"><sub x=\"1\">text</sub></Key><Key Name=\"itemsFile\" Value=\"items.xml\"/></Section></Nini>"));

        // --- third round: entities, PIs, after-root, normalization ---

        string doc = "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
        NiniCase("numref-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&#50;&#x41;\"/></Section></Nini>"));
        NiniCase("numref-zero", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&#0;\"/></Section></Nini>"));
        NiniCase("numref-surrogate", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&#xD800;\"/></Section></Nini>"));
        NiniCase("numref-huge", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&#x110000;\"/></Section></Nini>"));
        NiniCase("undefined-entity-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&foo;\"/></Section></Nini>"));
        NiniCase("undefined-entity-text", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\">&foo;<Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("predef-in-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&lt;&gt;&amp;&apos;&quot;\"/></Section></Nini>"));
        NiniCase("entity-in-key-name", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"a&amp;b\" Value=\"429\"/></Section></Nini>"));
        NiniCase("key-at-root", Encoding.UTF8.GetBytes("<Nini><Key Name=\"a\" Value=\"1\"/><Section Name=\"S\"><Key Name=\"b\" Value=\"2\"/></Section></Nini>"));
        NiniCase("key-after-nested", Encoding.UTF8.GetBytes("<Nini><Section Name=\"O\"><Section Name=\"I\"><Key Name=\"a\" Value=\"1\"/></Section><Key Name=\"b\" Value=\"2\"/></Section></Nini>"));
        NiniCase("comment-after-root", Encoding.UTF8.GetBytes(doc + "<!-- c -->"));
        NiniCase("pi-after-root", Encoding.UTF8.GetBytes(doc + "<?pi ?>"));
        NiniCase("entity-outside-doctype", Encoding.UTF8.GetBytes("<!ENTITY x \"y\">" + doc));
        NiniCase("pi-simple", Encoding.UTF8.GetBytes("<?php echo hi?>" + doc));
        NiniCase("pi-xmlfoo", Encoding.UTF8.GetBytes("<?xmlfoo bar?>" + doc));
        NiniCase("pi-empty", Encoding.UTF8.GetBytes("<??>" + doc));
        NiniCase("pi-space", Encoding.UTF8.GetBytes("<? ?>" + doc));
        NiniCase("bad-pseudo-cdata", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><![x]]></Section></Nini>"));
        NiniCase("stray-close-brackets", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\">]]><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("bare-lt-text", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\">a < b<Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("attr-no-value", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\" Extra/></Section></Nini>"));
        NiniCase("version-2", Encoding.UTF8.GetBytes("<?xml version=\"2.0\"?>" + doc));
        NiniCase("second-decl", Encoding.UTF8.GetBytes(doc + "<?xml version=\"1.0\"?>"));
        NiniCase("name-digit", Encoding.UTF8.GetBytes("<Nini><1abc/></Nini>"));
        NiniCase("root-attr", Encoding.UTF8.GetBytes("<Nini Version=\"1\"><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("bom-plus-decl", Encoding.UTF8.GetPreamble().Concat(Encoding.UTF8.GetBytes("<?xml version=\"1.0\"?>" + doc)).ToArray());
        NiniCase("attr-ws-literal-tab", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"a\tb\"/></Section></Nini>"));
        NiniCase("attr-ws-numref-tab", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"a&#9;b\"/></Section></Nini>"));
        NiniCase("tab-around-equals", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name\t=\t\"RootVersion\"\tValue\t=\t\"429\"/></Section></Nini>"));
        NiniCase("empty-attr-value", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"\"/></Section></Nini>"));
        NiniCase("decl-utf8-upper", Encoding.UTF8.GetBytes("<?xml version=\"1.0\" encoding=\"UTF-8\"?>" + doc));

        // --- fourth round: declaration shape, normalization bytes ---

        string d2 = "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
        NiniCase("decl-no-version", Encoding.UTF8.GetBytes("<?xml?><Nini><Section Name=\"S\"/></Nini>"));
        NiniCase("decl-version-11", Encoding.UTF8.GetBytes("<?xml version=\"1.1\"?>" + d2));
        NiniCase("decl-unknown-attr", Encoding.UTF8.GetBytes("<?xml version=\"1.0\" foo=\"1\"?>" + d2));
        NiniCase("decl-standalone", Encoding.UTF8.GetBytes("<?xml version=\"1.0\" standalone=\"yes\"?>" + d2));
        NiniCase("comment-before-decl", Encoding.UTF8.GetBytes("<!-- c --><?xml version=\"1.0\"?>" + d2));
        NiniCase("doctype-after-root", Encoding.UTF8.GetBytes(d2 + "<!DOCTYPE Nini>"));
        NiniCase("endtag-with-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\" foo=\"1\">text</Section foo=\"1\"></Nini>"));
        NiniCase("lt-in-attr", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"a&lt;b\"/><Key Name=\"z\" Value=\"a<b\"/></Section></Nini>"));
        NiniCase("nul-in-text", new byte[] { 0x3C, 0x4E, 0x69, 0x6E, 0x69, 0x3E, 0x00, 0x3C, 0x2F, 0x4E, 0x69, 0x6E, 0x69, 0x3E });

        // --- fifth round: last open rules ---

        NiniCase("standalone-maybe", Encoding.UTF8.GetBytes("<?xml version=\"1.0\" standalone=\"maybe\"?>" + d2));
        NiniCase("undeclared-prefix", Encoding.UTF8.GetBytes("<Nini><foo:Section Name=\"S\" bar:baz=\"1\"><Key Name=\"RootVersion\" Value=\"429\"/></foo:Section></Nini>"));
        NiniCase("text-before-root", Encoding.UTF8.GetBytes("x" + d2));
        NiniCase("space-text-before-root", Encoding.UTF8.GetBytes("  " + d2));
        NiniCase("root-key-no-name", Encoding.UTF8.GetBytes("<Nini><Key Value=\"429\"/><Section Name=\"S\"><Key Name=\"b\" Value=\"2\"/></Section></Nini>"));
        NiniCase("upper-xml-decl", Encoding.UTF8.GetBytes("<?XML version=\"1.0\"?>" + d2));
        NiniCase("doctype-no-name", Encoding.UTF8.GetBytes("<!DOCTYPE ><Nini><Section Name=\"S\"/></Nini>"));
        NiniCase("section-inside-foo", Encoding.UTF8.GetBytes("<Nini><Foo><Section Name=\"I\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Foo><Section Name=\"S\"><Key Name=\"x\" Value=\"1\"/></Section></Nini>"));
        NiniCase("key-inside-key", Encoding.UTF8.GetBytes("<Nini><Section Name=\"S\"><Key Name=\"a\" Value=\"1\"><Key Name=\"b\" Value=\"2\"/></Key><Key Name=\"c\" Value=\"3\"/></Section></Nini>"));

        // BOM and declaration conflicts.
        NiniCase("utf8bom-latin1-decl", Encoding.UTF8.GetPreamble().Concat(Encoding.UTF8.GetBytes("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>" + d2)).ToArray());
        NiniCase("utf16le-bom-utf8-decl", Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes("<?xml version=\"1.0\" encoding=\"utf-8\"?>" + d2)).ToArray());
        NiniCase("latin1-content-latin1-decl", Encoding.Latin1.GetBytes("<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><Nini><Section Name=\"Café\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // Byte-exact attribute normalization and reference results.
        Norm("literal-tab", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"a\tb\"/></Section></Nini>");
        Norm("numref-tab", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"a&#9;b\"/></Section></Nini>");
        Norm("literal-lf", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"a\nb\"/></Section></Nini>");
        Norm("numref-zero", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#0;\"/></Section></Nini>");
        Norm("numref-surrogate", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#xD800;\"/></Section></Nini>");
        Norm("numref-huge", "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&#x110000;\"/></Section></Nini>");
    }

    static void Norm(string label, string xml)
    {
        string path = Path.Combine(TempDir, "norm-" + label + ".xml");
        File.WriteAllText(path, xml);
        try
        {
            XmlConfigSource source = new XmlConfigSource(path);
            foreach (IConfig config in source.Configs)
                foreach (string key in config.GetKeys())
                    Console.WriteLine($"norm {label}: key={Hex(key)} value={Hex(config.Get(key))}");
        }
        catch (Exception exception)
        {
            Console.WriteLine($"norm {label}: EXCEPTION {exception.GetType().Name}");
        }
    }

    // Code points, not UTF-8 bytes: the bytes of a lone surrogate are the
    // replacement's, and the round-1 transcription read that as the
    // reader's own U+FFFD. The code points are what the reader
    // contributed (probe: numref-codes).
    static string Hex(string text)
    {
        return string.Join(",", text.Select(c => ((int)c).ToString("X4")));
    }

    static void ChatCases()
    {
        // FIX 4: the saved F002 input as the viewer's message field.
        byte[] f002 = { 0x00, 0x00, 0xB7, 0xB7 };
        Show("BytesToString(f002)", OpenMetaverse.Utils.BytesToString(f002));
        Show("BytesToString(\"a\\0b\")", OpenMetaverse.Utils.BytesToString(new byte[] { 0x61, 0x00, 0x62 }));
        Show("BytesToString(\"hi\")", OpenMetaverse.Utils.BytesToString(Encoding.UTF8.GetBytes("hi")));
        Show("BytesToString(empty)", OpenMetaverse.Utils.BytesToString(Array.Empty<byte>()));

        // The full viewer chain for the F002 input: BytesToString, then the
        // outbound StringToBytes1024 (Util.StringToBytes1024 delegates to
        // Utils.StringToBytes(str, 1024), Util.cs:2898-2901).
        string f002Message = OpenMetaverse.Utils.BytesToString(f002);
        byte[] f002Out = OpenMetaverse.Utils.StringToBytes(f002Message, 1024);
        Console.WriteLine($"f002 chain: BytesToString -> StringToBytes1024 length {f002Out.Length} [{string.Join(",", f002Out)}]");
        string abMessage = OpenMetaverse.Utils.BytesToString(new byte[] { 0x61, 0x00, 0x62 });
        byte[] abOut = OpenMetaverse.Utils.StringToBytes(abMessage, 1024);
        Console.WriteLine($"a\\0b chain: BytesToString -> StringToBytes1024 length {abOut.Length} [{string.Join(",", abOut.Select(b => b.ToString("X2")))}]");

        // The outbound side: Util.StringToBytes1024 delegates to Utils.StringToBytes(str, 1024).
        byte[] empty = OpenMetaverse.Utils.StringToBytes("", 1024);
        Console.WriteLine($"StringToBytes(\"\", 1024) length {empty.Length} [{string.Join(",", empty)}]");
        byte[] hello = OpenMetaverse.Utils.StringToBytes("hello", 1024);
        Console.WriteLine($"StringToBytes(\"hello\", 1024) length {hello.Length} [{string.Join(",", hello)}]");
        string longText = new string('x', 1100);
        byte[] cut = OpenMetaverse.Utils.StringToBytes(longText, 1024);
        Console.WriteLine($"StringToBytes(1100 x's, 1024) length {cut.Length}");
        byte[] nul = OpenMetaverse.Utils.StringToBytes("\0", 1024);
        Console.WriteLine($"StringToBytes(\"\\0\", 1024) length {nul.Length} [{string.Join(",", nul)}]");
        byte[] multibyte = OpenMetaverse.Utils.StringToBytes(new string('界', 400), 1024);
        Console.WriteLine($"StringToBytes(400x界, 1024) length {multibyte.Length}");
    }

    static void Show(string label, string value)
    {
        if (value == null)
        {
            Console.WriteLine($"{label} = (null)");
            return;
        }
        Console.WriteLine($"{label} = \"{EscapeForText(value)}\" (len {value.Length}, bytes {string.Join(",", Encoding.UTF8.GetBytes(value).Select(b => b.ToString("X2")))})");
    }

    // --- review round 6: the four FIX cases from the 2026-12-07 review ---

    static string Sec429 => "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section>";

    static void ReviewFixCases()
    {
        // FIX 1: the review's four malformed control files. Each carries a
        // complete section setting root version 429 plus one defect. The pin
        // must refuse the whole file, applying no section.
        NiniCase("fix1-name-times", Encoding.UTF8.GetBytes(
            "<Nini>" + Sec429 + "<×/></Nini>"));
        NiniCase("fix1-name-times-min", Encoding.UTF8.GetBytes("<Nini><×/></Nini>"));
        NiniCase("fix1-name-times-attr", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"S\" ×=\"1\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("fix1-name-times-key", Encoding.UTF8.GetBytes(
            "<Nini>" + Sec429 + "<Key× Name=\"k\" Value=\"1\"/></Nini>"));
        NiniCase("fix1-name-times-pi", Encoding.UTF8.GetBytes(
            "<Nini><?× x ?>" + Sec429 + "</Nini>"));
        NiniCase("fix1-name-times-doctype", Encoding.UTF8.GetBytes(
            "<!DOCTYPE ×><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix1-name-times-endtag", Encoding.UTF8.GetBytes(
            "<Nini>" + Sec429 + "</×>"));
        NiniCase("fix1-name-times-close", Encoding.UTF8.GetBytes(
            "<Nini><×>" + Sec429 + "</×></Nini>"));
        // The same character where the name continues, and a middle dot and a
        // pilcrow, for the production-rule table.
        NiniCase("fix1-name-times-cont", Encoding.UTF8.GetBytes("<Nini><a×b/></Nini>"));
        NiniCase("fix1-name-middot", Encoding.UTF8.GetBytes("<Nini><a·b/></Nini>"));
        NiniCase("fix1-name-pilcrow", Encoding.UTF8.GetBytes("<Nini><a¶b/></Nini>"));
        NiniCase("fix1-name-zwsp", Encoding.UTF8.GetBytes("<Nini><a​b/></Nini>"));
        NiniCase("fix1-name-accent", Encoding.UTF8.GetBytes("<Nini><aéb/></Nini>"));

        // FIX 1: duplicate attributes with the same local name and namespace
        // URI under different prefixes.
        NiniCase("fix1-dup-attr-ns", Encoding.UTF8.GetBytes(
            "<Nini xmlns:p=\"urn:a\" xmlns:q=\"urn:a\" p:x=\"1\" q:x=\"2\"><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("fix1-dup-attr-ns-section", Encoding.UTF8.GetBytes(
            "<Nini xmlns:p=\"urn:a\" xmlns:q=\"urn:a\"><Section p:Name=\"S\" q:Name=\"T\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("fix1-dup-attr-ns-ignored", Encoding.UTF8.GetBytes(
            "<Nini xmlns:p=\"urn:a\" xmlns:q=\"urn:a\"><Foo p:x=\"1\" q:x=\"2\"/>" + Sec429 + "</Nini>"));
        // Different URIs: not duplicates.
        NiniCase("fix1-dup-attr-other-uri", Encoding.UTF8.GetBytes(
            "<Nini xmlns:p=\"urn:a\" xmlns:q=\"urn:b\" p:x=\"1\" q:x=\"2\"><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        // Unprefixed (no namespace) plus prefixed: not duplicates.
        NiniCase("fix1-dup-attr-none-uri", Encoding.UTF8.GetBytes(
            "<Nini xmlns:p=\"urn:a\" x=\"1\" p:x=\"2\"><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        // The same prefix declared twice on one element with different URIs.
        NiniCase("fix1-dup-attr-redecl", Encoding.UTF8.GetBytes(
            "<Nini xmlns:p=\"urn:a\"><Section xmlns:p=\"urn:b\" p:Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        // xml: prefix with the XML namespace is always in scope.
        NiniCase("fix1-dup-attr-xmlns", Encoding.UTF8.GetBytes(
            "<Nini xml:space=\"preserve\"><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("fix1-dup-attr-xml-vs-plain", Encoding.UTF8.GetBytes(
            "<Nini xml:x=\"1\" x=\"2\"><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));

        // FIX 1: two document type declarations.
        NiniCase("fix1-two-doctype", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini><!DOCTYPE Nini><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix1-two-doctype-misc", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini><!-- c --><!DOCTYPE Nini><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix1-one-doctype-misc", Encoding.UTF8.GetBytes(
            "<!-- c --><!DOCTYPE Nini><!-- t --><Nini>" + Sec429 + "</Nini>"));

        // FIX 1: an encoding name that is not one .NET carries.
        NiniCase("fix1-decl-utf8-garbled", Encoding.UTF8.GetBytes(
            "<?xml version=\"1.0\" encoding=\"u-t-f-8\"?><Nini>" + Sec429 + "</Nini>"));

        // FIX 2: the review's three valid-file cases.
        NiniCase("fix2-entity-literal", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&v;\"/></Section></Nini>"));
        NiniCase("fix2-entity-charrefs", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY v \"&#52;&#50;&#57;\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&v;\"/></Section></Nini>"));
        NiniCase("fix2-entity-nested", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY a \"2\"><!ENTITY b \"&a;&a;\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&b;\"/></Section></Nini>"));
        NiniCase("fix2-entity-key-name", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY n \"RootVersion\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"&n;\" Value=\"429\"/></Section></Nini>"));
        NiniCase("fix2-entity-text", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini>" +
            "<Section Name=\"S\">&v;<Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>"));
        NiniCase("fix2-entity-empty", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"e\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("fix2-entity-redef", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY v \"1\"><!ENTITY v \"429\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&v;\"/></Section></Nini>"));
        NiniCase("fix2-entity-amp", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"a&amp;b\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"e\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("fix2-entity-lt", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"a&lt;b\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/><Key Name=\"e\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("fix2-entity-external", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e SYSTEM \"ext.txt\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("fix2-entity-param", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY % pe \"429\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&pe;\"/></Section></Nini>"));
        NiniCase("fix2-entity-undeclared-in-subset-use", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini>" +
            "<Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&w;\"/></Section></Nini>"));
        NiniCase("fix2-entity-in-ignored", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY v \"429\">]><Nini>" +
            "<Foo a=\"&v;\"/>" + Sec429 + "</Nini>"));

        // FIX 2: a UTF-8 file beginning with an xml-stylesheet processing
        // instruction, in the shapes a stylesheet reference takes.
        NiniCase("fix2-pi-xsl-then-doc", Encoding.UTF8.GetBytes(
            "<?xml-stylesheet type=\"text/xsl\" href=\"library.xsl\"?><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix2-pi-xsl-then-decl", Encoding.UTF8.GetBytes(
            "<?xml-stylesheet type=\"text/xsl\" href=\"library.xsl\"?><?xml version=\"1.0\"?><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix2-decl-then-pi-xsl", Encoding.UTF8.GetBytes(
            "<?xml version=\"1.0\"?><?xml-stylesheet type=\"text/xsl\" href=\"library.xsl\"?><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix2-pi-xsl-encoding-attr", Encoding.UTF8.GetBytes(
            "<?xml-stylesheet encoding=\"windows-1252\" ?><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix2-pi-xsl-bare", Encoding.UTF8.GetBytes(
            "<?xml-stylesheet?><Nini>" + Sec429 + "</Nini>"));
        NiniCase("fix2-xmlfoo-then-doc", Encoding.UTF8.GetBytes(
            "<?xmlfoo x ?><Nini>" + Sec429 + "</Nini>"));

        // FIX 3: repeated section names. Nini adds each config before loading
        // its keys, so a repeated name merges an empty config into the first
        // and the later section's keys land on the discarded object.
        NiniCase("fix3-dup-section", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section>" +
            "<Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"8\"/></Section></Nini>"));
        NiniCase("fix3-dup-section-keys", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section>" +
            "<Section Name=\"library\"><Key Name=\"foldersFile\" Value=\"folders.xml\"/></Section></Nini>"));
        NiniCase("fix3-dup-section-three", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"a\" Value=\"1\"/></Section>" +
            "<Section Name=\"library\"><Key Name=\"b\" Value=\"2\"/></Section>" +
            "<Section Name=\"library\"><Key Name=\"c\" Value=\"3\"/></Section></Nini>"));
        NiniCase("fix3-dup-section-dup-key", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"a\" Value=\"1\"/></Section>" +
            "<Section Name=\"library\"><Key Name=\"b\" Value=\"2\"/><Key Name=\"b\" Value=\"3\"/></Section></Nini>"));
        NiniCase("fix3-dup-section-missing-attr", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"a\" Value=\"1\"/></Section>" +
            "<Section Name=\"library\"><Key Value=\"2\"/></Section></Nini>"));
        NiniCase("fix3-dup-section-case", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"a\" Value=\"1\"/></Section>" +
            "<Section Name=\"Library\"><Key Name=\"a\" Value=\"2\"/></Section></Nini>"));
        NiniCase("fix3-dup-section-self-closing", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"RootVersion\" Value=\"429\"/></Section>" +
            "<Section Name=\"library\"/></Nini>"));
        NiniCase("fix3-dup-section-first-broken", Encoding.UTF8.GetBytes(
            "<Nini><Section Name=\"library\"><Key Name=\"a\" Value=\"1\"/></Section>" +
            "<Section Name=\"library\"><Section Name=\"inner\"><Key Name=\"b\" Value=\"2\"/></Section></Section></Nini>"));

        // FIX 4: the pin's own view of a nonregular input. File.Exists only
        // stats, so this is safe to run beside a named pipe.
        string pipe = Path.Combine(TempDir, "fix4-pipe");
        try
        {
            System.Diagnostics.Process.Start("/usr/bin/mkfifo", pipe).WaitForExit();
            Console.WriteLine($"fix4-fifo: File.Exists = {File.Exists(pipe)}");
        }
        catch (Exception exception)
        {
            Console.WriteLine($"fix4-fifo: mkfifo failed: {exception.GetType().Name}");
        }
    }

    // --- review round 7: which encoding names the pinned reader carries ---

    // The candidate encoding names, shared by the round-7 sweep and the
    // round-20 alias table. The registry keys of the round-14 dump are all
    // in this list, with their case variants.
    static readonly string[] AliasNames =
    {
        "utf-8", "utf8", "UTF-8", "Utf-8", "unicode-1-1-utf-8", "csutf8", "iso-10646-UTF-8",
        "u-t-f-8", "utf_8", "utf 8", "utf8 ", " utf-8",
        "us-ascii", "us_ascii", "ascii", "ANSI_X3.4-1968", "ansix341968", "ansi_x3.4_1968",
        "ansi_x3.4-1986", "iso-ir-6", "iso646-us", "iso646irv6", "csascii", "ISO-IR-6",
        "iso-8859-1", "iso8859-1", "ISO-8859-1", "latin1", "Latin1", "l1", "cp819", "ibm819",
        "csisolatin1", "iso-ir-100", "ISO-IR-100", "iso_8859-1", "iso_8859-1:1987",
        "iso88591", "latin", "iso8859",
        "utf-16", "utf16", "utf_16", "unicode", "csunicode", "ucs-2", "iso-10646-UCS-2",
        "unicodefffe", "unicodefeff", "utf-16le", "utf-16be", "UTF-16LE", "utf-32", "utf32",
        "utf-32le", "utf-32be", "UTF-32", "ochar", "ucs-4", "iso-10646-UCS-4",
        "utf-7", "UTF-7", "unicode-1-1-utf-7",
        "windows-1252", "cp1252", "ISO-8859-15", "koi8-r", "gb2312", "big5", "shift_jis",
        "IBM437", "us", "", " ", "utf-8 ", "x",
    };

    // The odd names of the round-11 sweep, shared with the round-20 alias
    // table.
    static readonly string[] OddNames =
    {
        "ucs-3", "ucs-5", "ucs", "UCS-4", "Ucs-4", "ucs_4", "ucs4",
        "us-3", "utf-0", "utf-9", "utf-128", "utf-4", "csucs4", "iso-ir-1",
        "unicode-1-1-utf-16", "utf-16-8", "unicodefffe-1",
    };

    static void EncodingSweep()
    {
        // ASCII-only document so the decision is the name alone.
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>";
        foreach (string name in AliasNames)
        {
            if (name.Length == 0) continue;
            string xml = "<?xml version=\"1.0\" encoding=\"" + name + "\"?>" + doc;
            EncCase("enc8-" + Esc(name), Encoding.UTF8.GetBytes(xml));
            // The wide names again over a UTF-16 LE BOM document, where the
            // declaration must agree with the BOM.
            byte[] wide = Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(xml)).ToArray();
            EncCase("encw-" + Esc(name), wide);
        }
    }

    static string Esc(string name) => string.Join("_", name.Select(c =>
        c < 32 || c > 126 || c == ' ' ? "x" + ((int)c).ToString("X2") : c.ToString()));

    static void EncCase(string id, byte[] bytes)
    {
        string path = Path.Combine(TempDir, id + ".xml");
        File.WriteAllBytes(path, bytes);
        try
        {
            XmlConfigSource source = new XmlConfigSource(path);
            var parts = new List<string>();
            foreach (IConfig config in source.Configs)
            {
                var keys = new List<string>();
                foreach (string key in config.GetKeys())
                    keys.Add(key + ":" + EscapeForText(config.Get(key)));
                parts.Add(EscapeForText(config.Name) + "=" + string.Join(",", keys));
            }
            Console.WriteLine($"{id}: OK [{string.Join("; ", parts)}] (count {source.Configs.Count})");
        }
        catch (Exception exception)
        {
            Console.WriteLine($"{id}: {exception.GetType().Name}: {exception.Message.Split('\n')[0]}");
        }
    }

    // --- review round 8: XML name production boundaries ---

    static void NameSweep()
    {
        // Every code point below is tested as a name start (first character)
        // and as a name continuation (after "a"), on an ignored element, and
        // as an attribute-name start. The 5th-edition production boundaries:
        // 0xB6 0xB7 0xB8-0xBF, 0xC0-0xD6, 0xD7 (excluded), 0xD8-0xF6,
        // 0xF7 (excluded), 0xF8-0xFF, 0x300 (continuation only), 0x36F,
        // 0x370-0x37D, 0x200B (4th edition only), 0x3007, 0xE000, 0xFEFF
        // (excluded), 0x0387 (excluded in 5th edition), 0x0670, 0x1361...
        foreach (uint point in NameSweepPoints)
        {
            string ch = char.ConvertFromUtf32((int)point);
            // Start position, on an ignored element under a correct root.
            NameCase($"name-start-{point:X}", "<Nini><" + ch + "ab/></Nini>");
            // Continuation position.
            NameCase($"name-cont-{point:X}", "<Nini><a" + ch + "b/></Nini>");
            // Attribute-name start.
            NameCase($"attr-start-{point:X}", "<Nini><Foo " + ch + "ab=\"1\"/></Nini>");
        }
    }

    static void NameCase(string id, string xml)
    {
        string path = Path.Combine(TempDir, id + ".xml");
        File.WriteAllText(path, xml);
        try
        {
            XmlConfigSource source = new XmlConfigSource(path);
            Console.WriteLine($"{id}: OK");
        }
        catch (Exception exception)
        {
            Console.WriteLine($"{id}: {exception.GetType().Name}: {exception.Message.Split('\n')[0]}");
        }
    }

    // --- review round 9: what the registry resolves, and what decodes ---

    static void RegistryDump()
    {
        string[] names =
        {
            "utf-8", "utf8", "UTF-8", "unicode-1-1-utf-8", "csutf8", "u-t-f-8", "utf_8",
            "us-ascii", "us_ascii", "ascii", "ANSI_X3.4-1968", "ansix341968", "ansi_x3.4_1968",
            "ansi_x3.4-1986", "iso-ir-6", "iso646-us", "iso646irv6", "csascii", "us",
            "iso-8859-1", "iso8859-1", "latin1", "l1", "cp819", "ibm819", "csisolatin1",
            "iso-ir-100", "iso_8859-1", "iso_8859-1:1987", "iso88591", "latin", "iso8859",
            "utf-16", "utf16", "utf_16", "unicode", "csunicode", "ucs-2", "iso-10646-UCS-2",
            "unicodefffe", "unicodefeff", "utf-16le", "utf-16be", "utf-32", "utf32",
            "utf-32le", "utf-32be", "ucs-4", "iso-10646-UCS-4", "ochar",
            "utf-7", "windows-1252", "x",
        };
        foreach (string name in names)
        {
            try
            {
                Encoding encoding = Encoding.GetEncoding(name);
                Console.WriteLine($"resolve '{name}': {encoding.GetType().Name} body={encoding.BodyName} web={encoding.WebName}");
            }
            catch (Exception exception)
            {
                Console.WriteLine($"resolve '{name}': {exception.GetType().Name}");
            }
        }

        // What the reader actually decodes with the odd names: a UTF-8
        // document with one high byte pair, and a UTF-16LE document.
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"Café\"/></Section></Nini>";
        foreach (string name in new[] { "us", "ucs-4", "unicode", "utf-32", "utf-16le", "utf-8" })
        {
            string xml = "<?xml version=\"1.0\" encoding=\"" + name + "\"?>" + doc;
            EncCase("decode8-" + name, Encoding.UTF8.GetBytes(xml));
            byte[] wide = Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(xml)).ToArray();
            EncCase("decodeW-" + name, wide);
        }
    }

    // --- review round 11: the name-check functions, and the odd names ---

    static void NameFuncScan()
    {
        var xmlAssembly = AppDomain.CurrentDomain.GetAssemblies()
            .First(a => a.GetName().Name == "System.Private.Xml");
        var charType = xmlAssembly.GetType("System.Xml.XmlCharType");
        if (charType == null)
        {
            Console.WriteLine("XmlCharType not found");
            return;
        }
        foreach (var method in charType.GetMethods(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static))
        {
            var parameters = method.GetParameters();
            if (parameters.Length == 1 && method.ReturnType == typeof(bool)
                && (parameters[0].ParameterType == typeof(char) || parameters[0].ParameterType == typeof(int)))
            {
                Console.WriteLine($"charfun {method.Name}({parameters[0].ParameterType.Name})");
            }
        }

        // The points the reader was probed at in round 8, to compare.
        uint[] points =
        {
            0x00B6, 0x00B7, 0x00B8, 0x00BF, 0x00C0, 0x00D6, 0x00D7, 0x00D8, 0x00F6, 0x00F7,
            0x00F8, 0x00FF, 0x0100, 0x0131, 0x02B0, 0x0300, 0x036F, 0x0370, 0x037D, 0x0387,
            0x0670, 0x0900, 0x200B, 0x2028, 0x3007, 0x3021, 0xE000, 0xF8FF, 0xFEFF, 0x10000,
            0x10FFFD, 0x20000,
        };
        var methods = new List<MethodInfo>();
        foreach (var method in charType.GetMethods(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static))
        {
            var parameters = method.GetParameters();
            if (parameters.Length == 1 && method.ReturnType == typeof(bool)
                && parameters[0].ParameterType == typeof(char))
                methods.Add(method);
        }
        foreach (var method in methods)
        {
            var trueAt = new List<string>();
            foreach (uint point in points)
            {
                try
                {
                    if ((bool)method.Invoke(null, new object[] { char.ConvertFromUtf32((int)point)[0] }))
                        trueAt.Add(point.ToString("X"));
                }
                catch (TargetInvocationException)
                {
                }
            }
            Console.WriteLine($"charfun {method.Name}: true-at {string.Join(",", trueAt)}");
        }
    }

    static void TableDump()
    {
        var xmlAssembly = AppDomain.CurrentDomain.GetAssemblies()
            .First(a => a.GetName().Name == "System.Private.Xml");
        var charType = xmlAssembly.GetType("System.Xml.XmlCharType");
        foreach (var field in charType.GetFields(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static))
        {
            Console.WriteLine($"field {field.Name} {field.FieldType.FullName}");
            object value = null;
            try
            {
                value = field.GetValue(null);
            }
            catch (Exception exception)
            {
                Console.WriteLine($"  value failed: {exception.GetType().Name}");
            }
            if (value is Array array && array.Length == 65536)
            {
                var props = (uint[])array;
                DumpRanges("start", props, 4u);
                DumpRanges("ncname", props, 8u);
                // Spot values for the round-8 points and the surrogates.
                foreach (uint point in new uint[] { 0x3A, 0xB6, 0xB7, 0xD7, 0x300, 0x36F, 0x387, 0x200B, 0xD800, 0xDFFF, 0xE000, 0x3007 })
                {
                    if (point <= 0xFFFF)
                        Console.WriteLine($"point {point:X}: props={props[point]:X2}");
                }
            }
        }
    }

    static void DumpRanges(string label, uint[] props, uint bit)
    {
        var ranges = new List<string>();
        int start = -1;
        for (int i = 0; i <= 65536; i++)
        {
            bool set = i < 65536 && (props[i] & bit) != 0;
            if (set && start < 0) start = i;
            if (!set && start >= 0)
            {
                ranges.Add(start == i - 1 ? start.ToString("X4") : $"{start:X4}-{i - 1:X4}");
                start = -1;
            }
        }
        Console.WriteLine($"ranges {label}: {string.Join(" ", ranges)}");
    }

    static void OddEncodings()
    {
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>";
        string decl(string encoding) => "<?xml version=\"1.0\" encoding=\"" + encoding + "\"?>" + doc;
        foreach (string name in OddNames)
        {
            EncCase("odd-" + name, Encoding.UTF8.GetBytes(decl(name)));
        }

        // Real wide documents under their own declarations.
        var utf32be = Encoding.GetEncoding("utf-32be");
        EncCase("wide-utf32le-decl32",
            Encoding.UTF32.GetPreamble().Concat(Encoding.UTF32.GetBytes(decl("utf-32"))).ToArray());
        EncCase("wide-utf32le-decl32le",
            Encoding.UTF32.GetPreamble().Concat(Encoding.UTF32.GetBytes(decl("utf-32le"))).ToArray());
        EncCase("wide-utf32be-decl32be",
            utf32be.GetPreamble().Concat(utf32be.GetBytes(decl("utf-32be"))).ToArray());
        EncCase("wide-utf32be-decl32",
            utf32be.GetPreamble().Concat(utf32be.GetBytes(decl("utf-32"))).ToArray());
        EncCase("wide-utf16be-decl16",
            Encoding.BigEndianUnicode.GetPreamble().Concat(Encoding.BigEndianUnicode.GetBytes(decl("utf-16"))).ToArray());
        EncCase("wide-utf16be-declunicodefffe",
            Encoding.BigEndianUnicode.GetPreamble().Concat(Encoding.BigEndianUnicode.GetBytes(decl("unicodefffe"))).ToArray());
        EncCase("wide-utf16be-decl16be",
            Encoding.BigEndianUnicode.GetPreamble().Concat(Encoding.BigEndianUnicode.GetBytes(decl("utf-16be"))).ToArray());
        EncCase("wide-utf16be-declunicode",
            Encoding.BigEndianUnicode.GetPreamble().Concat(Encoding.BigEndianUnicode.GetBytes(decl("unicode"))).ToArray());
        EncCase("wide-utf16le-nodecl-noenc",
            Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(doc)).ToArray());
    }

    static void RegistryKeys()
    {
        // The registry's lookup table, by reflection: every name GetEncoding
        // resolves, with the encoding it resolves to.
        Type regType = null;
        foreach (var assembly in AppDomain.CurrentDomain.GetAssemblies())
        {
            Type[] types;
            try
            {
                types = assembly.GetTypes();
            }
            catch
            {
                continue;
            }
            foreach (var type in types)
            {
                if (type.Name.Contains("EncodingRegistry") || type.Name == "EncodingTable")
                {
                    Console.WriteLine($"registry type {assembly.GetName().Name}!{type.FullName}");
                    regType ??= type;
                }
            }
        }
        if (regType == null)
        {
            Console.WriteLine("EncodingRegistry not found");
            return;
        }
        foreach (var type in new[] { regType, typeof(Encoding) })
        {
            foreach (var field in type.GetFields(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.Instance))
            {
                object value;
                try
                {
                    value = field.IsStatic ? field.GetValue(null) : null;
                }
                catch
                {
                    continue;
                }
                if (value is System.Collections.IDictionary table)
                {
                    Console.WriteLine($"registry {type.Name}.{field.Name} keys {table.Count}:");
                    var names = new List<string>();
                    foreach (var key in table.Keys) names.Add(key.ToString());
                    names.Sort(StringComparer.Ordinal);
                    Console.WriteLine(string.Join("\n", names));
                }
            }
        }
    }

    static void DtdEdges()
    {
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
        NiniCase("dtd-external-system", Encoding.UTF8.GetBytes("<!DOCTYPE Nini SYSTEM \"library.dtd\">" + doc));
        NiniCase("dtd-external-public", Encoding.UTF8.GetBytes("<!DOCTYPE Nini PUBLIC \"-//OpenSim//DTD Nini//EN\" \"library.dtd\">" + doc));
        NiniCase("dtd-external-legacy", Encoding.UTF8.GetBytes("<!DOCTYPE Nini \"library.dtd\">" + doc));
        NiniCase("dtd-entity-control-value", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"a\u0001b\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("dtd-entity-digit-name-ref", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"x\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&123;\"/></Section></Nini>"));
        NiniCase("dtd-entity-colon-name", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY a:b \"1\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&a:b;\"/></Section></Nini>"));
        NiniCase("dtd-entity-unquoted", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e 429>]<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("dtd-entity-nested-quote", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"a'b\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("dtd-attlist-ok", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ATTLIST Nini name CDATA #IMPLIED>]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>"));
        NiniCase("dtd-conditional", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<![INCLUDE[<!ENTITY e \"429\">]]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
    }

    static void DtdCases()
    {
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"429\"/></Section></Nini>";
        NiniCase("dtd-junk", Encoding.UTF8.GetBytes("<!DOCTYPE Nini [garbage garbage]>" + doc));
        NiniCase("dtd-element-times", Encoding.UTF8.GetBytes("<!DOCTYPE Nini [<!ELEMENT × (a)>]>" + doc));
        NiniCase("dtd-element-ok", Encoding.UTF8.GetBytes("<!DOCTYPE Nini [<!ELEMENT Nini (Section+)>]>" + doc));
        NiniCase("dtd-bare-amp-value", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"a&b\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("dtd-lt-value", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"a<b\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("dtd-external-unreferenced", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e SYSTEM \"ext.txt\">]>" + doc));
        NiniCase("dtd-external-text", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e SYSTEM \"ext.txt\">]><Nini><Section Name=\"S\">&e;<Key Name=\"k\" Value=\"v\"/></Section></Nini>"));
        NiniCase("dtd-param-ref", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY % pe \"429\">%pe;]>" + doc));
        NiniCase("dtd-unterminated-subset", Encoding.UTF8.GetBytes("<!DOCTYPE Nini [<!ENTITY e \"429\"><Nini><Section Name=\"S\"/></Nini>"));
        NiniCase("dtd-notation-times", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!NOTATION × SYSTEM \"x\">]>" + doc));
        NiniCase("dtd-comment-in-subset", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!-- c --><!ENTITY e \"429\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
        NiniCase("dtd-comment-bad-in-subset", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!-- a--b --><!ENTITY e \"429\">]><Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"&e;\"/></Section></Nini>"));
        // Entity chains at a few depths: does the reader survive, and how far.
        foreach (int depth in new[] { 1, 10, 100, 1000 })
        {
            var dtd = new System.Text.StringBuilder("<!DOCTYPE Nini [");
            for (int i = 0; i < depth; i++)
                dtd.Append($"<!ENTITY e{i} \"&e{i + 1};\">");
            dtd.Append($"<!ENTITY e{depth} \"429\">]>");
            NiniCase($"dtd-chain-{depth}", Encoding.UTF8.GetBytes(
                dtd.ToString() + "<Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&e0;\"/></Section></Nini>"));
        }
        // A wide expansion: one entity, many references.
        NiniCase("dtd-wide-expansion", Encoding.UTF8.GetBytes(
            "<!DOCTYPE Nini [<!ENTITY e \"" + new string('x', 1000) + "\">]>" +
            "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"" + string.Join("", Enumerable.Repeat("&e;", 2000)) + "\"/></Section></Nini>"));
    }

    static void EdgeCases()
    {
        string doc = "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"v\"/></Section></Nini>";
        string decl(string encoding) => "<?xml version=\"1.0\" encoding=\"" + encoding + "\"?>" + doc;
        // A latin1 declaration over a UTF-16LE BOM document: latin1 accepts
        // every byte, so the question is whether the reader re-decodes.
        EncCase("edge-latin1-over-wide",
            Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(decl("iso-8859-1"))).ToArray());
        // A utf-16 declaration over a UTF-32LE BOM document: the pin's
        // BOM rule only accepts utf-16 over utf-16.
        EncCase("edge-utf16-over-utf32",
            Encoding.UTF32.GetPreamble().Concat(Encoding.UTF32.GetBytes(decl("utf-16"))).ToArray());
        // A ucs-4 declaration over a UTF-16LE BOM document and over plain
        // UTF-8: the declaration is ignored, the BOM or the default decides.
        EncCase("edge-ucs4-over-wide",
            Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(decl("ucs-4"))).ToArray());
        EncCase("edge-ucs4-over-8bit", Encoding.UTF8.GetBytes(decl("ucs-4")));
        // Entity names follow the name productions too.
        NameCase("edge-entity-times", "<!DOCTYPE Nini [<!ENTITY × \"429\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&×;\"/></Section></Nini>");
        // An entity reference inside the DOCTYPE subset itself.
        NameCase("edge-entity-in-subset", "<!DOCTYPE Nini [<!ENTITY a \"4\"><!ENTITY b \"&a;&a;\">]><Nini><Section Name=\"S\"><Key Name=\"RootVersion\" Value=\"&b;\"/></Section></Nini>");
        // A complete UTF-16LE document without BOM under its own declaration.
        byte[] full = Encoding.Unicode.GetBytes(decl("utf-16le"));
        EncCase("edge-utf16le-full-nodecl-bom", full);
    }

    static void Utf8Strictness()
    {
        // An invalid UTF-8 pair (C3 28) where the document text goes. The
        // "utf-8" declaration takes the strict throwing encoder; the IANA
        // alias takes Encoding.UTF8, whose default fallback replaces.
        byte[] body = Encoding.Latin1.GetBytes(
            "<Nini><Section Name=\"S\"><Key Name=\"k\" Value=\"a\xC3\x28b\"/></Section></Nini>");
        foreach (string name in new[] { "utf-8", "UTF-8", "unicode-1-1-utf-8" })
        {
            var bytes = new List<byte>();
            bytes.AddRange(Encoding.ASCII.GetBytes("<?xml version=\"1.0\" encoding=\"" + name + "\"?>"));
            bytes.AddRange(body);
            EncCase("strict-" + name, bytes.ToArray());
        }
        // No declaration: the default path.
        EncCase("strict-nodecl", body);
        // A name starting with a colon, and a lone high surrogate in a name.
        NameCase("colon-start", "<Nini><:foo/></Nini>");
        NameCase("colon-only", "<Nini><:/></Nini>");
        NameCase("colon-middle", "<Nini><a:b/></Nini>");
        NameCase("colon-attr", "<Nini><Foo :a=\"1\"/></Nini>");
    }

    // --- review round 10: find the reader's name tables by reflection ---

    static void TableScan()
    {
        foreach (var assembly in AppDomain.CurrentDomain.GetAssemblies())
        {
            string assemblyName = assembly.GetName().Name;
            if (assemblyName != "System.Private.Xml" && assemblyName != "System.Runtime"
                && assemblyName != "System.Private.CoreLib")
                continue;
            Type[] types;
            try
            {
                types = assembly.GetTypes();
            }
            catch (ReflectionTypeLoadException)
            {
                continue;
            }
            foreach (var type in types)
            {
                FieldInfo[] fields;
                try
                {
                    fields = type.GetFields(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.Instance);
                }
                catch
                {
                    continue;
                }
                foreach (var field in fields)
                {
                    var fieldType = field.FieldType;
                    if (fieldType != typeof(bool[]) && fieldType != typeof(byte[]) && fieldType != typeof(int[])
                        && fieldType != typeof(uint[]) && fieldType != typeof(char[]))
                        continue;
                    object value;
                    try
                    {
                        value = field.IsStatic ? field.GetValue(null) : null;
                    }
                    catch
                    {
                        continue;
                    }
                    if (value is Array array && array.Length >= 64)
                    {
                        Console.WriteLine($"table {assemblyName}!{type.FullName}::{field.Name} {fieldType.Name}[{array.Length}]");
                    }
                }
                foreach (var method in type.GetMethods(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static))
                {
                    string methodName = method.Name;
                    if (methodName.Contains("NameStart") || methodName.Contains("NameChar")
                        || methodName.Contains("IsValidName") || methodName.Contains("IsXmlName")
                        || methodName == "IsName")
                    {
                        Console.WriteLine($"method {assemblyName}!{type.FullName}::{methodName}({method.GetParameters().Length})");
                    }
                }
            }
        }
    }
}