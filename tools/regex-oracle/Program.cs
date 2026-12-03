// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;

if (args.Length > 0 && args[0] == "--groups")
{
    return WriteGroups(args);
}

if (args.Length > 0 && args[0] == "--atoms")
{
    return WriteAtoms(args);
}

if (args.Length > 0 && args[0] == "--enumerate")
{
    return WriteEnumeration(args);
}

if (args.Length > 0 && args[0] == "--matches")
{
    return WriteMatches(args);
}

if (args.Length > 0 && args[0] == "--replace")
{
    return WriteReplace(args);
}

if (args.Length > 0 && args[0] == "--timeout")
{
    return WriteTimeout(args);
}

if (args.Length > 0 && args[0] == "--is-match")
{
    return WriteIsMatch(args);
}

if (args.Length > 0 && args[0] == "--replace-timeout")
{
    return WriteReplaceTimeout(args);
}

if (args.Length < 3)
{
    Console.Error.WriteLine("usage: RegexOracle patterns.json digest.json literals.json [full.json]");
    Console.Error.WriteLine("       RegexOracle --groups patterns.json digest.json literals.json");
    return 1;
}

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}

var patterns = JsonSerializer.Deserialize<string[]>(File.ReadAllText(args[0]));
if (patterns == null || patterns.Length == 0)
{
    Console.Error.WriteLine("no patterns");
    return 1;
}

var canonical = new StringBuilder();
var full = new List<object>();
var literals = new List<object>();
var seen = new HashSet<string>();
foreach (var pattern in patterns)
{
    try
    {
        _ = new Regex(pattern);
        canonical.Append("OK\n");
        full.Add(new { pattern, ok = true });
    }
    catch (RegexParseException ex)
    {
        canonical.Append("ERR\n").Append(ex.Message).Append('\n');
        full.Add(new { pattern, ok = false, message = ex.Message });
        var prefix = "Invalid pattern '" + pattern + "' at offset " + ex.Offset.ToString() + ". ";
        var detail = ex.Message.StartsWith(prefix, StringComparison.Ordinal)
            ? ex.Message.Substring(prefix.Length)
            : ex.Message;
        var pinned = pattern is "^?*" or "$?*" or ".?*" or "[a]?*" or "(a)?*" or "\\p{L}?*" or "\\w?*" or "?*";
        if (seen.Add(detail) || pinned)
        {
            literals.Add(new { pattern, ok = false, message = ex.Message });
        }
    }
    catch (Exception ex)
    {
        Console.Error.WriteLine(ex.GetType().FullName + " " + pattern);
        return 1;
    }
}

foreach (var pattern in new[] { "", "a", "(?<é>a)", "😀*", "[a-z-[b]]", "\\p{Lu}" })
{
    if (Array.IndexOf(patterns, pattern) >= 0)
    {
        literals.Add(new { pattern, ok = true });
    }
}

var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
var options = new JsonSerializerOptions { WriteIndented = true };
File.WriteAllText(args[1], JsonSerializer.Serialize(new
{
    runtime = "10.0.14",
    pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
    digest,
}, options) + "\n");
File.WriteAllText(args[2], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
if (args.Length > 3)
{
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { digest, outcomes = full }, options) + "\n");
}

Console.WriteLine(patterns.Length + " patterns " + digest);
return 0;

static int WriteGroups(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --groups patterns.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    var patterns = JsonSerializer.Deserialize<string[]>(File.ReadAllText(args[1]));
    if (patterns == null || patterns.Length == 0)
    {
        Console.Error.WriteLine("no patterns");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var pattern in patterns)
    {
        Regex regex;
        try
        {
            regex = new Regex(pattern);
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.GetType().FullName + " " + pattern + " " + ex.Message);
            return 1;
        }

        var numbers = string.Join(",", regex.GetGroupNumbers());
        var names = string.Join("\u001f", regex.GetGroupNames());
        canonical.Append(pattern).Append('\n').Append(numbers).Append('\n').Append(names).Append('\n');
        var named = false;
        var groupNames = regex.GetGroupNames();
        var groupNumbers = regex.GetGroupNumbers();
        for (var i = 0; i < groupNames.Length; i++)
        {
            if (groupNames[i] != groupNumbers[i].ToString())
            {
                named = true;
                break;
            }
        }

        if (named || pattern is "" or "a|b" or "(a)(b)" or "(a)*" or "(a){0}" or "()" or "(?(a)b|c)" or "(?n)(a)b" or "(?<2>a)" or "(?<10>a)(b)")
        {
            literals.Add(new { pattern, numbers = groupNumbers, names = groupNames });
        }
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(patterns.Length + " patterns " + digest);
    return 0;
}

static int WriteEnumeration(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --enumerate cases.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    var cases = JsonSerializer.Deserialize<EnumCase[]>(File.ReadAllText(args[1]));
    if (cases == null || cases.Length == 0)
    {
        Console.Error.WriteLine("no cases");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var row in cases)
    {
        if (row.pattern == null || row.subject == null || row.pattern.Contains('\n') || row.subject.Contains('\n'))
        {
            Console.Error.WriteLine("pattern or subject is missing or contains a newline");
            return 1;
        }

        Regex regex;
        try
        {
            regex = new Regex(row.pattern);
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.GetType().FullName + " " + row.pattern + " " + ex.Message);
            return 1;
        }

        var match = regex.Match(row.subject);
        if (!match.Success)
        {
            Console.Error.WriteLine("subject did not match " + row.pattern);
            return 1;
        }

        var numbers = regex.GetGroupNumbers();
        var names = regex.GetGroupNames();
        if (match.Groups.Count != numbers.Length || names.Length != numbers.Length)
        {
            Console.Error.WriteLine("count " + match.Groups.Count + " numbers " + numbers.Length + " " + row.pattern);
            return 1;
        }

        var enumerated = new List<object>();
        canonical.Append(row.pattern).Append('\n').Append(row.subject).Append('\n');
        canonical.Append(string.Join(",", numbers)).Append('\n');
        canonical.Append(string.Join("\u001f", names)).Append('\n');
        canonical.Append("E\n");
        foreach (Group group in match.Groups)
        {
            if (group.Name.Contains('\n') || group.Value.Contains('\n'))
            {
                Console.Error.WriteLine("newline in a captured field " + row.pattern);
                return 1;
            }

            canonical.Append(group.Success ? '1' : '0').Append('\n');
            canonical.Append(group.Index).Append('\n');
            canonical.Append(group.Name).Append('\n');
            canonical.Append(group.Value).Append('\n');
            enumerated.Add(new
            {
                success = group.Success,
                index = group.Index,
                name = group.Name,
                value = group.Value,
            });
        }

        var declared = new List<object>();
        canonical.Append("D\n");
        foreach (var number in numbers)
        {
            Group group = match.Groups[number];
            if (group.Name.Contains('\n') || group.Value.Contains('\n'))
            {
                Console.Error.WriteLine("newline in a captured field " + row.pattern);
                return 1;
            }

            canonical.Append(number).Append('\n');
            canonical.Append(group.Success ? '1' : '0').Append('\n');
            canonical.Append(group.Index).Append('\n');
            canonical.Append(group.Name).Append('\n');
            canonical.Append(group.Value).Append('\n');
            declared.Add(new
            {
                number,
                success = group.Success,
                index = group.Index,
                name = group.Name,
                value = group.Value,
            });
        }

        canonical.Append(".\n");
        literals.Add(new
        {
            pattern = row.pattern,
            subject = row.subject,
            numbers,
            names,
            enumerated,
            declared,
        });
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(cases.Length + " matches " + digest);
    return 0;
}

static int WriteAtoms(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --atoms patterns.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    if (CultureInfo.CurrentCulture.Name != "en-US")
    {
        Console.Error.WriteLine("culture " + CultureInfo.CurrentCulture.Name);
        return 1;
    }

    var patterns = JsonSerializer.Deserialize<string[]>(File.ReadAllText(args[1]));
    if (patterns == null || patterns.Length == 0)
    {
        Console.Error.WriteLine("no patterns");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var pattern in patterns)
    {
        string tags;
        try
        {
            tags = AtomTags(new Regex(pattern));
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(pattern + " " + ex.GetType().FullName + " " + ex.Message);
            return 1;
        }
        canonical.Append(pattern).Append('\n').Append(tags).Append('\n');
        literals.Add(new { pattern, tags });
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        culture = "en-US",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(patterns.Length + " atoms " + digest);
    return 0;
}

static string AtomTags(Regex regex)
{
    var factory = typeof(Regex).GetField("factory", BindingFlags.Instance | BindingFlags.NonPublic)?.GetValue(regex);
    if (factory == null)
    {
        throw new InvalidOperationException("no factory");
    }
    var code = factory.GetType().GetField("_code", BindingFlags.Instance | BindingFlags.NonPublic)?.GetValue(factory);
    if (code == null)
    {
        throw new InvalidOperationException(factory.GetType().FullName ?? "factory");
    }
    var codes = code.GetType().GetField("Codes")?.GetValue(code) as int[];
    var strings = code.GetType().GetField("Strings")?.GetValue(code) as string[];
    if (codes == null || strings == null)
    {
        throw new InvalidOperationException("codes");
    }
    return string.Join(",", WalkAtoms(codes, strings));
}

static List<string> WalkAtoms(int[] codes, string[] strings)
{
    var tags = new List<string>();
    var frames = new Stack<AtomFrame>();
    var index = 0;
    while (index < codes.Length)
    {
        var raw = codes[index];
        var op = raw & 63;
        var rtl = (raw & 64) != 0;
        index++;
        if (frames.Count > 0 && rtl)
        {
            frames.Peek().Rtl = true;
        }
        var operands = OperandCount(op);
        if (operands < 0)
        {
            throw new InvalidOperationException("opcode " + op);
        }
        if (index + operands > codes.Length)
        {
            throw new InvalidOperationException("operands");
        }
        switch (op)
        {
            case 0:
            case 1:
            case 3:
            case 4:
            case 6:
            case 7:
            case 43:
            case 44:
                break;
            case 2:
            case 5:
            case 8:
            case 45:
                EmitQuantifiedSet(tags, strings, codes[index]);
                break;
            case 9:
                tags.Add("one:" + codes[index]);
                break;
            case 10:
                tags.Add("not:" + codes[index]);
                break;
            case 11:
                EmitSet(tags, StringAt(strings, codes[index]));
                break;
            case 12:
                tags.Add("multi:" + Hex(StringAt(strings, codes[index])));
                break;
            case 13:
                tags.Add(((raw & 512) != 0 ? "refi:" : "ref:") + codes[index]);
                break;
            case 14:
                tags.Add("bol");
                break;
            case 15:
                tags.Add("eol");
                break;
            case 16:
                tags.Add("b");
                break;
            case 17:
                tags.Add("B");
                break;
            case 18:
                tags.Add("A");
                break;
            case 19:
                tags.Add("G");
                break;
            case 20:
                tags.Add("Z");
                break;
            case 21:
                tags.Add("z");
                break;
            case 33:
                if (frames.Count > 0)
                {
                    frames.Peek().Positive = true;
                }
                break;
            case 34:
                frames.Push(new AtomFrame());
                break;
            case 35:
                if (frames.Count > 0)
                {
                    frames.Peek().Negative = true;
                }
                break;
            case 36:
                if (frames.Count == 0)
                {
                    break;
                }
                var frame = frames.Pop();
                if (frame.Negative)
                {
                    tags.Add(frame.Rtl ? "notbehind" : "notahead");
                }
                else if (frame.Positive)
                {
                    tags.Add(frame.Rtl ? "behind" : "ahead");
                }
                else if (!frame.Control)
                {
                    tags.Add("atomic");
                }
                break;
            case 37:
                tags.Add("cond:" + codes[index]);
                if (frames.Count > 0)
                {
                    frames.Peek().Control = true;
                }
                break;
            case 38:
                tags.Add("else");
                if (frames.Count > 0)
                {
                    frames.Peek().Control = true;
                }
                break;
        }
        index += operands;
    }
    return tags;
}

static void EmitQuantifiedSet(List<string> tags, string[] strings, int which)
{
    var set = StringAt(strings, which);
    if (!IsSingleton(set, false) && !IsSingleton(set, true))
    {
        tags.Add("set:" + Hex(set));
    }
}

static void EmitSet(List<string> tags, string set)
{
    if (IsSingleton(set, false))
    {
        tags.Add("one:" + (int)set[3]);
    }
    else if (IsSingleton(set, true))
    {
        tags.Add("not:" + (int)set[3]);
    }
    else
    {
        tags.Add("set:" + Hex(set));
    }
}

static string StringAt(string[] strings, int which)
{
    if (which < 0 || which >= strings.Length)
    {
        throw new InvalidOperationException("string " + which);
    }
    return strings[which];
}

static int OperandCount(int op)
{
    if (op <= 8 || op is 43 or 44 or 45)
    {
        return 2;
    }
    if (op <= 13 || op is 23 or 24 or 25 or 26 or 27 or 37 or 38)
    {
        return 1;
    }
    if (op <= 22 || op is 30 or 31 or 33 or 34 or 35 or 36 or 40 or 41 or 42 or 46)
    {
        return 0;
    }
    if (op is 28 or 29 or 32)
    {
        return 2;
    }
    return -1;
}

static bool IsSingleton(string set, bool negated)
{
    if (set.Length < 5 || set[2] != '\0' || set[1] != (char)2)
    {
        return false;
    }
    if (negated)
    {
        if (set[0] == '\0')
        {
            return false;
        }
    }
    else if (set[0] != '\0')
    {
        return false;
    }
    var end = 3 + set[1] + set[2];
    if (set.Length > end)
    {
        return false;
    }
    var first = set[3];
    var second = set[4];
    return first == '\uFFFF' || (char)(first + 1) == second;
}

static string Hex(string text)
{
    var builder = new StringBuilder(text.Length * 4);
    foreach (var ch in text)
    {
        builder.Append(((int)ch).ToString("x4"));
    }
    return builder.ToString();
}

static int WriteMatches(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --matches cases.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    if (CultureInfo.CurrentCulture.Name != "en-US")
    {
        Console.Error.WriteLine("culture " + CultureInfo.CurrentCulture.Name);
        return 1;
    }

    var cases = JsonSerializer.Deserialize<MatchCase[]>(File.ReadAllText(args[1]));
    if (cases == null || cases.Length == 0)
    {
        Console.Error.WriteLine("no cases");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var row in cases)
    {
        var text = MatchRecord(row);
        canonical.Append(text);
        literals.Add(new
        {
            pattern = row.pattern,
            subject = row.subject,
            start = row.start,
            text,
        });
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        culture = "en-US",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(cases.Length + " matches " + digest);
    return 0;
}

static string MatchRecord(MatchCase row)
{
    var text = new StringBuilder();
    text.Append(EscapeLine(row.pattern)).Append('\n');
    text.Append(EscapeLine(row.subject)).Append('\n');
    text.Append(row.start).Append('\n');
    try
    {
        var regex = new Regex(row.pattern);
        var match = regex.Match(row.subject, row.start);
        while (match.Success)
        {
            foreach (Group group in match.Groups)
            {
                if (!group.Success)
                {
                    continue;
                }
                text.Append(group.Index).Append('\t').Append(UnitList(group.Value)).Append('\n');
            }
            match = match.NextMatch();
        }
        text.Append("END\n");
    }
    catch (ArgumentOutOfRangeException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (Exception ex)
    {
        throw new InvalidOperationException(row.pattern + " " + ex.GetType().FullName + " " + ex.Message, ex);
    }
    return text.ToString();
}

static string EscapeLine(string value)
{
    var text = new StringBuilder();
    foreach (var ch in value)
    {
        switch (ch)
        {
            case '\\':
                text.Append("\\\\");
                break;
            case '\n':
                text.Append("\\n");
                break;
            case '\r':
                text.Append("\\r");
                break;
            case '\t':
                text.Append("\\t");
                break;
            default:
                text.Append(ch);
                break;
        }
    }
    return text.ToString();
}

static string UnitList(string value)
{
    var text = new StringBuilder();
    foreach (var ch in value)
    {
        text.Append((ushort)ch).Append(',');
    }
    return text.ToString();
}

static int WriteReplace(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --replace cases.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    if (CultureInfo.CurrentCulture.Name != "en-US")
    {
        Console.Error.WriteLine("culture " + CultureInfo.CurrentCulture.Name);
        return 1;
    }

    var cases = JsonSerializer.Deserialize<ReplaceCase[]>(File.ReadAllText(args[1]));
    if (cases == null || cases.Length == 0)
    {
        Console.Error.WriteLine("no cases");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var row in cases)
    {
        var text = ReplaceRecord(row);
        canonical.Append(text);
        literals.Add(new
        {
            pattern = row.pattern,
            subject = row.subject,
            replacement = row.replacement,
            count = row.count,
            start = row.start,
            text,
        });
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        culture = "en-US",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(cases.Length + " replacements " + digest);
    return 0;
}

static string ReplaceRecord(ReplaceCase row)
{
    var text = new StringBuilder();
    text.Append(EscapeLine(row.pattern)).Append('\n');
    text.Append(EscapeLine(row.subject)).Append('\n');
    text.Append(EscapeLine(row.replacement)).Append('\n');
    text.Append(row.count).Append('\n');
    text.Append(row.start).Append('\n');
    try
    {
        var regex = new Regex(row.pattern);
        var replaced = regex.Replace(row.subject, row.replacement, row.count, row.start);
        text.Append("OK\t").Append(UnitList(replaced)).Append('\n');
    }
    catch (ArgumentOutOfRangeException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (RegexParseException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (Exception ex)
    {
        throw new InvalidOperationException(row.pattern + " " + ex.GetType().FullName + " " + ex.Message, ex);
    }
    return text.ToString();
}

static int WriteTimeout(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --timeout cases.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    if (CultureInfo.CurrentCulture.Name != "en-US")
    {
        Console.Error.WriteLine("culture " + CultureInfo.CurrentCulture.Name);
        return 1;
    }

    var cases = JsonSerializer.Deserialize<MatchCase[]>(File.ReadAllText(args[1]));
    if (cases == null || cases.Length == 0)
    {
        Console.Error.WriteLine("no cases");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var row in cases)
    {
        var text = TimeoutRecord(row);
        canonical.Append(text);
        literals.Add(new
        {
            pattern = row.pattern,
            subject = row.subject,
            start = row.start,
            text,
        });
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        culture = "en-US",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(cases.Length + " timeouts " + digest);
    return 0;
}

static string TimeoutRecord(MatchCase row)
{
    var text = new StringBuilder();
    text.Append(EscapeLine(row.pattern)).Append('\n');
    text.Append(EscapeLine(row.subject)).Append('\n');
    text.Append(row.start).Append('\n');
    try
    {
        var regex = new Regex(row.pattern, RegexOptions.None, TimeSpan.FromMilliseconds(250));
        var match = regex.Match(row.subject, row.start);
        while (match.Success)
        {
            foreach (Group group in match.Groups)
            {
                if (!group.Success)
                {
                    continue;
                }
                text.Append(group.Index).Append('\t').Append(UnitList(group.Value)).Append('\n');
            }
            match = match.NextMatch();
        }
        text.Append("END\n");
    }
    catch (RegexMatchTimeoutException ex)
    {
        // osMatchString drops groups already gathered when a later search times out
        // (LSLSystemAPI.cs 12397-12400 at Pin9).
        text.Clear();
        text.Append(EscapeLine(row.pattern)).Append('\n');
        text.Append(EscapeLine(row.subject)).Append('\n');
        text.Append(row.start).Append('\n');
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (ArgumentOutOfRangeException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (Exception ex)
    {
        throw new InvalidOperationException(row.pattern + " " + ex.GetType().FullName + " " + ex.Message, ex);
    }
    return text.ToString();
}

static int WriteIsMatch(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --is-match cases.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    if (CultureInfo.CurrentCulture.Name != "en-US")
    {
        Console.Error.WriteLine("culture " + CultureInfo.CurrentCulture.Name);
        return 1;
    }

    var cases = JsonSerializer.Deserialize<MatchCase[]>(File.ReadAllText(args[1]));
    if (cases == null || cases.Length == 0)
    {
        Console.Error.WriteLine("no cases");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var row in cases)
    {
        var text = IsMatchRecord(row);
        canonical.Append(text);
        literals.Add(new
        {
            pattern = row.pattern,
            subject = row.subject,
            start = row.start,
            text,
        });
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        culture = "en-US",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(cases.Length + " is-match " + digest);
    return 0;
}

static string IsMatchRecord(MatchCase row)
{
    var text = new StringBuilder();
    text.Append(EscapeLine(row.pattern)).Append('\n');
    text.Append(EscapeLine(row.subject)).Append('\n');
    text.Append(row.start).Append('\n');
    try
    {
        var regex = new Regex(row.pattern, RegexOptions.None, TimeSpan.FromMilliseconds(250));
        var found = regex.IsMatch(row.subject, row.start);
        text.Append("OK\t").Append(found ? "1" : "0").Append('\n');
    }
    catch (RegexMatchTimeoutException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (ArgumentOutOfRangeException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (RegexParseException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (Exception ex)
    {
        throw new InvalidOperationException(row.pattern + " " + ex.GetType().FullName + " " + ex.Message, ex);
    }
    return text.ToString();
}

static int WriteReplaceTimeout(string[] args)
{
    if (args.Length != 4)
    {
        Console.Error.WriteLine("usage: RegexOracle --replace-timeout cases.json digest.json literals.json");
        return 1;
    }

    var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
    if (!description.Contains("10.0.14", StringComparison.Ordinal))
    {
        Console.Error.WriteLine("runtime " + description);
        return 1;
    }

    if (CultureInfo.CurrentCulture.Name != "en-US")
    {
        Console.Error.WriteLine("culture " + CultureInfo.CurrentCulture.Name);
        return 1;
    }

    var cases = JsonSerializer.Deserialize<ReplaceCase[]>(File.ReadAllText(args[1]));
    if (cases == null || cases.Length == 0)
    {
        Console.Error.WriteLine("no cases");
        return 1;
    }

    var canonical = new StringBuilder();
    var literals = new List<object>();
    foreach (var row in cases)
    {
        var text = ReplaceTimeoutRecord(row);
        canonical.Append(text);
        literals.Add(new
        {
            pattern = row.pattern,
            subject = row.subject,
            replacement = row.replacement,
            count = row.count,
            start = row.start,
            text,
        });
    }

    var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
    var options = new JsonSerializerOptions { WriteIndented = true };
    File.WriteAllText(args[2], JsonSerializer.Serialize(new
    {
        runtime = "10.0.14",
        pin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
        culture = "en-US",
        digest,
    }, options) + "\n");
    File.WriteAllText(args[3], JsonSerializer.Serialize(new { cases = literals }, options) + "\n");
    Console.WriteLine(cases.Length + " replace-timeouts " + digest);
    return 0;
}

static string ReplaceTimeoutRecord(ReplaceCase row)
{
    var text = new StringBuilder();
    text.Append(EscapeLine(row.pattern)).Append('\n');
    text.Append(EscapeLine(row.subject)).Append('\n');
    text.Append(EscapeLine(row.replacement)).Append('\n');
    text.Append(row.count).Append('\n');
    text.Append(row.start).Append('\n');
    try
    {
        var regex = new Regex(row.pattern, RegexOptions.None, TimeSpan.FromMilliseconds(250));
        var replaced = regex.Replace(row.subject, row.replacement, row.count, row.start);
        text.Append("OK\t").Append(UnitList(replaced)).Append('\n');
    }
    catch (RegexMatchTimeoutException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (ArgumentOutOfRangeException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (RegexParseException ex)
    {
        text.Append("ERR\n").Append(ex.Message).Append('\n');
    }
    catch (Exception ex)
    {
        throw new InvalidOperationException(row.pattern + " " + ex.GetType().FullName + " " + ex.Message, ex);
    }
    return text.ToString();
}

sealed class AtomFrame
{
    public bool Rtl;
    public bool Positive;
    public bool Negative;
    public bool Control;
}

sealed class EnumCase
{
    public string pattern { get; set; }
    public string subject { get; set; }
}

sealed class MatchCase
{
    public string pattern { get; set; }
    public string subject { get; set; }
    public int start { get; set; }
}

sealed class ReplaceCase
{
    public string pattern { get; set; }
    public string subject { get; set; }
    public string replacement { get; set; }
    public int count { get; set; }
    public int start { get; set; }
}
