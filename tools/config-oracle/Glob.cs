// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Writes fixtures/config/glob/: what OpenSim.Framework.Util.Glob and the
// .NET name matcher under it return, so ferroan-config's glob can be compared
// with them. Util.Glob is called on a real tree (Linux rules). The macOS and
// Windows rules cannot run on this host, so the oracle calls the same .NET
// pieces Directory.GetFiles calls there: FileSystemEnumerableFactory.NormalizeInputs
// (Unix escaping) or its Win32 branch without escaping, then
// FileSystemName.MatchesWin32Expression with the host's case rule.

using System.Globalization;
using System.IO.Enumeration;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;

namespace Ferroan.ConfigOracle;

static class GlobFixtures
{
    // Ordered as the Rust test reads them.
    static readonly (string Name, bool Windows, bool IgnoreCase)[] Rules =
    {
        ("linux", false, false),
        ("macos", false, true),
        ("windows", true, true),
    };

    static readonly string[] MatrixPatternAlphabet = { "a", "A", ".", "*", "?", "<", "\"", "\\", "ſ", "\U00010428" };
    static readonly string[] MatrixNameAlphabet = { "a", "A", ".", "S", "ſ", "\U00010400", "\U00010428", "\uD801" };
    const int MatrixPatternLength = 3;
    const int MatrixNameLength = 3;

    // Realistic names and patterns. Every pair is matched under every rule and
    // the hit bits are hashed; the rows below are written out literally.
    static readonly string[] CuratedNames =
    {
        "a.ini", "ab.ini", "abc.ini", "noext", "One.INI", "one.ini", ".hidden.ini", "foo.", "foo", "a.b.c",
        "\U0001F98A.ini", "é.ini", "Étage.ini", "étage.ini", "x<z.ini", "xyz.ini", "x>z.ini",
        "x\"z.ini", "a\\b.ini", "abc\U00010400.ini", "abc\U00010428.ini", "ſ.ini", "s.ini", "S.ini",
        "ı.ini", "I.ini", "i.ini", "K.ini", "k.ini", "K.ini", "µ.ini", "Μ.ini", "ÿ.ini",
        "Ÿ.ini", "Straße.ini", "STRASSE.ini", "σ.ini", "ς.ini", "Σ.ini", "a b.ini",
        "\uD801x.ini", "x\uDC00.ini", "config", "OpenSim.ini", "Standalone.ini", "readme.txt", ".", "..x",
    };

    static readonly string[] CuratedPatterns =
    {
        "*.ini", "*", "*.*", ".", "?.ini", "??.ini", "???.ini", "*.INI", "one.*", "*one*", "o*", "a?c.ini",
        "x<z.ini", "x>z.ini", "x\"z.ini", "a\\b.ini", "*\U00010400.ini", "*\U00010428.ini", "abc\U00010428.ini",
        "é*.ini", "É*", "*étage.ini", "ſ*", "*ſ.ini", "s*", "*s.ini", "ı*", "*ı.ini",
        "i*", "*I.ini", "*K.ini", "K*", "*k.ini", "*µ.ini", "µ*", "*ÿ.ini", "ÿ*",
        "*σ.ini", "ς*", "*STRASSE.ini", "*.", "foo*.", "a.b.*", "*.c", "?.?.?", "*a*b*c", "a*b*c",
        "*\uD801x.ini", "?x.ini", "??x.ini", "x?.ini", "*.txt", "OpenSim.ini", "*.Ini", "**.ini", "*?.ini",
        "a.ini.", "a.ini*", ">ini", "<", "\"*", "*\"ini", "a<", "..", "..x", "*\\b.ini",
    };

    // Pairs written out literally, under all three rules.
    static readonly (string Pattern, string Name)[] Literal =
    {
        ("*.*", "noext"), ("??.ini", "a.ini"), ("??.ini", "ab.ini"), ("?.ini", "\U0001F98A.ini"),
        ("??.ini", "\U0001F98A.ini"), ("?.ini", "é.ini"), ("x<z.ini", "x<z.ini"), ("x<z.ini", "xyz.ini"),
        ("x>z.ini", "xyz.ini"), ("x\"z.ini", "x\"z.ini"), ("a\\b.ini", "a\\b.ini"), ("*.ini", "One.INI"),
        ("é*.ini", "Étage.ini"), ("*\U00010428.ini", "abc\U00010400.ini"),
        ("*\U00010400.ini", "abc\U00010428.ini"), ("abc\U00010428.ini", "abc\U00010400.ini"),
        ("*ſ.ini", "s.ini"), ("ſ*", "s.ini"), ("*ı.ini", "I.ini"), ("ı*", "I.ini"),
        ("*K.ini", "k.ini"), ("*µ.ini", "Μ.ini"), ("*ÿ.ini", "Ÿ.ini"),
        ("*σ.ini", "ς.ini"), (".", "noext"), ("*.", "foo."), ("*.", "a.ini"), ("foo*.", "foo"),
        ("*", "a.ini"), ("*\uD801x.ini", "\uD801x.ini"), ("?x.ini", "\uD801x.ini"), ("..", "..x"),
    };

    // A tree for Util.Glob. "d" is a directory, "f" a file, "l" a symbolic
    // link to the target after the tab (relative to the link's directory).
    static readonly string[] Tree =
    {
        "d\tconf", "d\tconf/sub", "d\tconf/Sub", "d\tconf/é", "d\tconf/x<y", "d\taddon-modules/m1/config",
        "d\taddon-modules/m2/config", "f\tconf/a.ini", "f\tconf/ab.ini", "f\tconf/noext", "f\tconf/One.INI",
        "f\tconf/one.ini", "f\tconf/\U0001F98A.ini", "f\tconf/x<z.ini", "f\tconf/xyz.ini", "f\tconf/a\\b.ini",
        "f\tconf/abc\U00010400.ini", "f\tconf/Étage.ini", "f\tconf/.hidden.ini", "f\tconf/foo.",
        "f\tconf/a.b.c", "f\tconf/x\"z.ini", "f\tconf/sub/x.ini", "f\tconf/Sub/y.ini", "f\tconf/é/z.ini",
        "f\tconf/x<y/w.ini", "f\taddon-modules/m1/config/m1.ini", "f\taddon-modules/m2/config/m2.ini",
        "f\taddon-modules/m2/config/readme.txt", "l\tconf/link-dir\tsub", "l\tconf/link-file.ini\ta.ini",
        "l\tconf/broken.ini\tmissing.ini",
    };

    static readonly string[] WalkPatterns =
    {
        "conf/*.ini", "conf/*", "conf/*.*", "conf/.", "conf/?.ini", "conf/??.ini", "conf/x<z.ini", "conf/a\\b.ini",
        "conf/*/*.ini", "conf/./a.ini", "conf/../conf/a.ini", "conf//a.ini", "addon-modules/*/config/*.ini",
        "conf/*\U00010428.ini", "conf/*\U00010400.ini", "conf/é*.ini", "conf/*.INI", "conf/link-dir/*",
        "conf/S*/*", "conf/*.", "conf/foo*.", "conf/missing/*.ini", "conf/a.ini/x", "conf/x<?/*",
        "conf/x?y/*", "conf/x\"z.ini", "conf/broken.ini", "conf/link-*", "conf", "conf/", "*/a.ini",
    };

    // A tree whose names .NET cannot write: "\xHH" in a path is one raw byte,
    // every other character is UTF-8. Created through libc, in this order,
    // and removed in reverse.
    static readonly string[] RawTree =
    {
        "d\tinv1", "d\tinv1/empty\\xFF",
        "d\tinv2", "d\tinv2/twin\uFFFD", "f\tinv2/twin\uFFFD/x.ini", "d\tinv2/twin\\xFF", "f\tinv2/twin\\xFF/y.ini",
        "d\tinv3", "f\tinv3/bad\\xFF.ini",
        "d\tinv4", "d\tinv4/sub", "f\tinv4/sub/z.ini", "l\tinv4/link\\xFF\tsub",
    };

    static readonly string[] RawPatterns =
    {
        "inv1/*/*.ini", "inv1/*", "inv2/*/*.ini", "inv3/*.ini", "inv3/bad?.ini", "inv3/bad?x.ini",
        "inv3/*\uFFFD.ini", "inv3/bad\uFFFD.ini", "inv4/*/*.ini", "inv4/*",
    };

    [DllImport("libc", SetLastError = true)]
    static extern int mkdir(byte[] path, uint mode);

    [DllImport("libc", SetLastError = true)]
    static extern int creat(byte[] path, uint mode);

    [DllImport("libc", SetLastError = true)]
    static extern int close(int fd);

    [DllImport("libc", SetLastError = true)]
    static extern int symlink(byte[] target, byte[] link);

    [DllImport("libc", SetLastError = true)]
    static extern int unlink(byte[] path);

    [DllImport("libc", SetLastError = true)]
    static extern int rmdir(byte[] path);

    public static void Write(string directory)
    {
        if (!OperatingSystem.IsLinux())
            throw new InvalidOperationException("the glob fixtures run Util.Glob on Linux");
        Directory.CreateDirectory(directory);
        File.WriteAllText(Path.Combine(directory, "casing.txt"), Casing());
        File.WriteAllText(Path.Combine(directory, "matrix.txt"), Matrix());
        File.WriteAllText(Path.Combine(directory, "names.txt"), Names());
        File.WriteAllText(Path.Combine(directory, "walk.txt"), Walk());
        File.WriteAllText(Path.Combine(directory, "raw-names.txt"), RawNames());
    }

    // A new, empty directory that nothing else owns. CreateTempSubdirectory
    // uses mkdtemp, so it never reuses an existing path.
    static string FreshRoot() => Directory.CreateTempSubdirectory("ferroan-glob-oracle-").FullName;

    // char.ToUpperInvariant and OrdinalCasing.ToUpper on every UTF-16 unit,
    // and CharUnicodeInfo.ToUpper on every supplementary scalar: the count of
    // changed entries and FNV-1a 64 of "XXXX YYYY\n" lines (hex, uppercase).
    static string Casing()
    {
        Assembly corelib = typeof(object).Assembly;
        MethodInfo ordinal = corelib.GetType("System.Globalization.OrdinalCasing", true)
            .GetMethod("ToUpper", BindingFlags.NonPublic | BindingFlags.Static, new[] { typeof(char) });
        MethodInfo scalar = typeof(CharUnicodeInfo)
            .GetMethod("ToUpper", BindingFlags.NonPublic | BindingFlags.Static, new[] { typeof(uint) });
        if (ordinal == null || scalar == null)
            throw new InvalidOperationException("OrdinalCasing.ToUpper or CharUnicodeInfo.ToUpper not found");
        var invariant = new Fnv();
        var ordinalHash = new Fnv();
        int invariantCount = 0, ordinalCount = 0;
        for (int unit = 0; unit < 0x10000; unit++)
        {
            char ch = (char)unit;
            char upper = char.ToUpperInvariant(ch);
            if (upper != ch)
            {
                invariant.Add($"{unit:X4} {(int)upper:X4}\n");
                invariantCount++;
            }
            char ordinalUpper = (char)ordinal.Invoke(null, new object[] { ch });
            if (ordinalUpper != ch)
            {
                ordinalHash.Add($"{unit:X4} {(int)ordinalUpper:X4}\n");
                ordinalCount++;
            }
        }
        var supplementary = new Fnv();
        int supplementaryCount = 0;
        for (uint point = 0x10000; point <= 0x10FFFF; point++)
        {
            uint upper = (uint)scalar.Invoke(null, new object[] { point });
            if (upper != point)
            {
                supplementary.Add($"{point:X5} {upper:X5}\n");
                supplementaryCount++;
            }
        }
        return "runtime " + Environment.Version.ToString(2) + "\n"
            + $"invariant {invariantCount} {invariant.Hex()}\n"
            + $"ordinal {ordinalCount} {ordinalHash.Hex()}\n"
            + $"supplementary {supplementaryCount} {supplementary.Hex()}\n";
    }

    static string Matrix()
    {
        List<string> patterns = Expand(MatrixPatternAlphabet, MatrixPatternLength);
        List<string> names = Expand(MatrixNameAlphabet, MatrixNameLength);
        var text = new StringBuilder();
        text.Append("patterns " + MatrixPatternLength + "\t" + string.Join("\t", MatrixPatternAlphabet.Select(Encode)) + "\n");
        text.Append("names " + MatrixNameLength + "\t" + string.Join("\t", MatrixNameAlphabet.Select(Encode)) + "\n");
        foreach (var rule in Rules)
        {
            var hash = new Fnv();
            int hits = 0;
            foreach (string pattern in patterns)
            {
                string expression = Normalize(pattern, rule.Windows);
                foreach (string name in names)
                {
                    bool hit = Matches(expression, name, rule.IgnoreCase);
                    hash.Add(hit ? "1" : "0");
                    if (hit)
                        hits++;
                }
            }
            text.Append($"{rule.Name} {patterns.Count * names.Count} {hits} {hash.Hex()}\n");
        }
        return text.ToString();
    }

    static string Names()
    {
        var text = new StringBuilder();
        text.Append("names\t" + string.Join("\t", CuratedNames.Select(Encode)) + "\n");
        text.Append("patterns\t" + string.Join("\t", CuratedPatterns.Select(Encode)) + "\n");
        foreach (var rule in Rules)
        {
            var hash = new Fnv();
            int hits = 0;
            foreach (string pattern in CuratedPatterns)
            {
                string expression = Normalize(pattern, rule.Windows);
                foreach (string name in CuratedNames)
                {
                    bool hit = Matches(expression, name, rule.IgnoreCase);
                    hash.Add(hit ? "1" : "0");
                    if (hit)
                        hits++;
                }
            }
            text.Append($"digest\t{rule.Name}\t{CuratedPatterns.Length * CuratedNames.Length}\t{hits}\t{hash.Hex()}\n");
        }
        foreach (var rule in Rules)
        {
            foreach (var (pattern, name) in Literal)
            {
                bool hit = Matches(Normalize(pattern, rule.Windows), name, rule.IgnoreCase);
                text.Append($"case\t{rule.Name}\t{Encode(pattern)}\t{Encode(name)}\t{(hit ? 1 : 0)}\n");
            }
        }
        return text.ToString();
    }

    static string Walk()
    {
        string root = FreshRoot();
        try
        {
            foreach (string line in Tree)
            {
                string[] parts = line.Split('\t');
                string path = Path.Combine(root, parts[1]);
                switch (parts[0])
                {
                    case "d": Directory.CreateDirectory(path); break;
                    case "f": File.WriteAllText(path, "[Startup]\n"); break;
                    case "l": File.CreateSymbolicLink(path, parts[2]); break;
                    default: throw new InvalidOperationException("tree kind " + parts[0]);
                }
            }
            var text = new StringBuilder();
            foreach (string line in Tree)
                text.Append("tree\t" + string.Join("\t", line.Split('\t').Select(Encode)) + "\n");
            foreach (string pattern in WalkPatterns)
            {
                string[] found = OpenSim.Framework.Util.Glob(root + "/" + pattern);
                var relative = new List<string>();
                foreach (string path in found)
                {
                    if (!path.StartsWith(root + "/", StringComparison.Ordinal))
                        throw new InvalidOperationException("glob left the tree: " + path);
                    relative.Add(path.Substring(root.Length + 1));
                }
                relative.Sort(StringComparer.Ordinal);
                text.Append("walk\t" + Encode(pattern));
                foreach (string item in relative)
                    text.Append("\t" + Encode(item));
                text.Append('\n');
            }
            return text.ToString();
        }
        finally
        {
            // Only the directory FreshRoot created above.
            Directory.Delete(root, true);
        }
    }

    // Util.Glob over names with invalid UTF-8. .NET decodes them with U+FFFD,
    // returns that text, and lists the decoded directory path at the next
    // level. Each walk row is the sorted result, or "!" and the exception type.
    static string RawNames()
    {
        string root = FreshRoot();
        var created = new List<(char Kind, byte[] Path)>();
        try
        {
            foreach (string line in RawTree)
            {
                string[] parts = line.Split('\t');
                byte[] path = RawPath(root, parts[1]);
                int result;
                switch (parts[0])
                {
                    case "d": result = mkdir(path, 0x1ed); break;
                    case "f":
                        result = creat(path, 0x1a4);
                        if (result >= 0)
                            result = close(result);
                        break;
                    case "l": result = symlink(RawBytes(parts[2]), path); break;
                    default: throw new InvalidOperationException("raw tree kind " + parts[0]);
                }
                if (result != 0)
                    throw new InvalidOperationException($"creating {parts[1]} failed: errno {Marshal.GetLastPInvokeError()}");
                created.Add((parts[0][0], path));
            }
            var text = new StringBuilder();
            foreach (string line in RawTree)
                text.Append("tree\t" + line + "\n");
            foreach (string pattern in RawPatterns)
            {
                text.Append("walk\t" + Encode(pattern));
                try
                {
                    var relative = new List<string>();
                    foreach (string path in OpenSim.Framework.Util.Glob(root + "/" + pattern))
                    {
                        if (!path.StartsWith(root + "/", StringComparison.Ordinal))
                            throw new InvalidOperationException("glob left the tree: " + path);
                        relative.Add(path.Substring(root.Length + 1));
                    }
                    relative.Sort(StringComparer.Ordinal);
                    foreach (string item in relative)
                        text.Append("\t" + Encode(item));
                }
                catch (IOException error)
                {
                    text.Append("\t!" + error.GetType().Name);
                }
                text.Append('\n');
            }
            return text.ToString();
        }
        finally
        {
            // Remove what this run created, newest first, then the now empty
            // root. Directory.Delete cannot name the raw entries.
            for (int index = created.Count - 1; index >= 0; index--)
            {
                if (created[index].Kind == 'd')
                    rmdir(created[index].Path);
                else
                    unlink(created[index].Path);
            }
            Directory.Delete(root, false);
        }
    }

    static byte[] RawPath(string root, string spec)
    {
        byte[] prefix = Encoding.UTF8.GetBytes(root + "/");
        byte[] rest = RawBytes(spec);
        // RawBytes ends with the NUL libc needs.
        return prefix.Concat(rest).ToArray();
    }

    // UTF-8 of the spec with each "\xHH" as one byte, NUL terminated.
    static byte[] RawBytes(string spec)
    {
        var bytes = new List<byte>();
        for (int index = 0; index < spec.Length; index++)
        {
            if (spec[index] == '\\' && index + 3 < spec.Length && spec[index + 1] == 'x')
            {
                bytes.Add(Convert.ToByte(spec.Substring(index + 2, 2), 16));
                index += 3;
                continue;
            }
            int length = char.IsHighSurrogate(spec[index]) ? 2 : 1;
            bytes.AddRange(Encoding.UTF8.GetBytes(spec.Substring(index, length)));
            index += length - 1;
        }
        bytes.Add(0);
        return bytes.ToArray();
    }

    // Directory.GetFiles(path, pattern) normalizes the pattern with
    // FileSystemEnumerableFactory.NormalizeInputs. On Unix that is the real
    // method; Windows runs the same Win32 branch without EscapeExpression.
    static string Normalize(string pattern, bool windows)
    {
        if (!windows)
        {
            MethodInfo normalize = typeof(FileSystemName).Assembly
                .GetType("System.IO.Enumeration.FileSystemEnumerableFactory", true)
                .GetMethod("NormalizeInputs", BindingFlags.NonPublic | BindingFlags.Static);
            object[] arguments = { "/", pattern, MatchType.Win32 };
            normalize.Invoke(null, arguments);
            return (string)arguments[1];
        }
        if (pattern == "*")
            return pattern;
        if (pattern.Length == 0 || pattern == "." || pattern == "*.*")
            return "*";
        return FileSystemName.TranslateWin32Expression(pattern);
    }

    static bool Matches(string expression, string name, bool ignoreCase)
    {
        return FileSystemName.MatchesWin32Expression(expression, name, ignoreCase);
    }

    static List<string> Expand(string[] alphabet, int length)
    {
        var all = new List<string> { "" };
        var frontier = new List<string> { "" };
        for (int level = 0; level < length; level++)
        {
            var next = new List<string>();
            foreach (string item in frontier)
                foreach (string ch in alphabet)
                    next.Add(item + ch);
            all.AddRange(next);
            frontier = next;
        }
        return all;
    }

    // UTF-8 text; '\\' and '\t' are escaped, and a lone surrogate or a
    // control character is written as \u{XXXX}.
    static string Encode(string text)
    {
        var builder = new StringBuilder(text.Length);
        for (int index = 0; index < text.Length; index++)
        {
            char ch = text[index];
            if (char.IsHighSurrogate(ch) && index + 1 < text.Length && char.IsLowSurrogate(text[index + 1]))
            {
                builder.Append(ch).Append(text[index + 1]);
                index++;
            }
            else if (ch == '\\')
                builder.Append("\\\\");
            else if (char.IsSurrogate(ch) || ch < ' ')
                builder.Append("\\u{" + ((int)ch).ToString("X4") + "}");
            else
                builder.Append(ch);
        }
        return builder.ToString();
    }

    sealed class Fnv
    {
        ulong hash = 14695981039346656037UL;

        public void Add(string text)
        {
            foreach (byte item in Encoding.UTF8.GetBytes(text))
            {
                hash ^= item;
                hash *= 1099511628211UL;
            }
        }

        public string Hex() => hash.ToString("x16");
    }
}
