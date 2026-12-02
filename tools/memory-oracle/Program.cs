// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;

const string WantPin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";
const string WantSlua = "a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1";

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}
CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
if (args.Length != 1)
{
    Console.Error.WriteLine("usage: MemoryOracle <output-directory>");
    return 1;
}

string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}
string checkout = Path.Combine(root, "OpenSim-Tranquillity");
string slua = Path.Combine(root, "slua");
if (Git(checkout, "rev-parse", "HEAD") != WantPin || Git(slua, "rev-parse", "HEAD") != WantSlua)
{
    Console.Error.WriteLine("pin mismatch");
    return 1;
}
if (Git(checkout, "status", "--porcelain").Length != 0 || Git(slua, "status", "--porcelain").Length != 0)
{
    Console.Error.WriteLine("checkout is dirty");
    return 1;
}

string executor = File.ReadAllText(Path.Combine(slua, "Executor/include/Luau/Executor.h"));
string scriptCpp = File.ReadAllText(Path.Combine(slua, "Executor/src/Script.cpp"));
string harness = File.ReadAllText(Path.Combine(slua, "CLI/src/Harness.cpp"));
string tests = File.ReadAllText(Path.Combine(slua, "tests/SLExecutor.test.cpp"));
string api = File.ReadAllText(Path.Combine(checkout, "Source/Phlox.ScriptEngine/LSLSystemAPI.cs"));

var limitMatch = Regex.Match(executor, @"constexpr int kDefaultMemoryLimit = (\d+) \* (\d+);");
if (!limitMatch.Success)
{
    Console.Error.WriteLine("kDefaultMemoryLimit changed");
    return 1;
}
int factor = int.Parse(limitMatch.Groups[1].Value, CultureInfo.InvariantCulture);
int scale = int.Parse(limitMatch.Groups[2].Value, CultureInfo.InvariantCulture);
int limit = checked(factor * scale);

var phloxSet = Regex.Match(api, @"if \(limit == (\d+)\) return 1;");
var phloxGet = Regex.Match(api, @"public int llGetMemoryLimit\(\) \{ return (\d+);");
var phloxOther = Regex.Match(api, @"if \(limit == \d+\) return 1;\s*return (\d+);");
if (!phloxSet.Success || !phloxGet.Success || !phloxOther.Success)
{
    Console.Error.WriteLine("Phlox memory limit changed");
    return 1;
}
var phloxReturn = Regex.Match(api, @"if \(limit == \d+\) return (\d+);");
if (!phloxReturn.Success)
{
    Console.Error.WriteLine("Phlox memory limit changed");
    return 1;
}
int phloxLimit = int.Parse(phloxGet.Groups[1].Value, CultureInfo.InvariantCulture);
int phloxSame = int.Parse(phloxSet.Groups[1].Value, CultureInfo.InvariantCulture);
int same = int.Parse(phloxReturn.Groups[1].Value, CultureInfo.InvariantCulture);
int other = int.Parse(phloxOther.Groups[1].Value, CultureInfo.InvariantCulture);
if (phloxLimit != limit || phloxSame != limit || same == other)
{
    Console.Error.WriteLine("Phlox limit does not match kDefaultMemoryLimit");
    return 1;
}
if (!scriptCpp.Contains("memory_limit >= current_memory && (memory_limit <= kDefaultMemoryLimit || memory_limit <= mMemoryLimit)", StringComparison.Ordinal))
{
    Console.Error.WriteLine("setMemoryLimit changed");
    return 1;
}
if (!harness.Contains("script->getMemoryLimit() - script->getUsedMemory()", StringComparison.Ordinal))
{
    Console.Error.WriteLine("free memory formula changed");
    return 1;
}

// grow.lua and pair.lua are those two SLExecutor.test.cpp bodies, copied at the slua pin.
// host.lua is the Phlox limit calls below. The uncaught allocation is not written here.
string growTest = TestBody(tests, "SLExecutor a table resize near the limit still sees the table's contents");
string pairTest = TestBody(tests, "SLExecutor co-resident scripts account memory independently");
if (growTest == null || pairTest == null)
{
    Console.Error.WriteLine("memory test missing");
    return 1;
}
if (growTest.Contains("lua_gc(", StringComparison.Ordinal))
{
    Console.Error.WriteLine("grow test calls lua_gc");
    return 1;
}
string grow = Raw(growTest);
string pair = Raw(pairTest);
if (grow == null || pair == null || !grow.Contains("pcall(grow)", StringComparison.Ordinal) || !pair.Contains("function LLEvents.moving_start()", StringComparison.Ordinal) || !pair.Contains("function LLEvents.moving_end()", StringComparison.Ordinal))
{
    Console.Error.WriteLine("memory source changed");
    return 1;
}

int grew = Need(growTest, @"readIntGlobal\(exec, ""grew""\) == (\d+)", "grew");
int kept = Need(growTest, @"readIntGlobal\(exec, ""kept""\) == (\d+)", "kept");
int growBy = Need(pairTest, @"first_baseline \+ (\d+)", "grow_by");
int slack = Need(pairTest, @"second_baseline \+ (\d+)", "slack");
int gap = Need(pairTest, @"readIntGlobal\(\*second, ""reading""\) \+ (\d+)", "gap");
if (grew == kept)
{
    Console.Error.WriteLine("grew and kept collapsed");
    return 1;
}

string host = "limit = ll.GetMemoryLimit()\n"
    + "same = ll.SetMemoryLimit(" + limit.ToString(CultureInfo.InvariantCulture) + ")\n"
    + "other = ll.SetMemoryLimit(" + (limit - 1).ToString(CultureInfo.InvariantCulture) + ")\n"
    + "free = ll.GetFreeMemory()\n"
    + "used = ll.GetUsedMemory()\n";
string header = "pin " + WantPin + "\n"
    + "slua " + WantSlua + "\n"
    + "limit " + limit.ToString(CultureInfo.InvariantCulture) + "\n"
    + "grew " + grew.ToString(CultureInfo.InvariantCulture) + "\n"
    + "kept " + kept.ToString(CultureInfo.InvariantCulture) + "\n"
    + "grow_by " + growBy.ToString(CultureInfo.InvariantCulture) + "\n"
    + "slack " + slack.ToString(CultureInfo.InvariantCulture) + "\n"
    + "gap " + gap.ToString(CultureInfo.InvariantCulture) + "\n"
    + "same " + same.ToString(CultureInfo.InvariantCulture) + "\n"
    + "other " + other.ToString(CultureInfo.InvariantCulture) + "\n"
    + "free limit-used\n";

Directory.CreateDirectory(args[0]);
File.WriteAllText(Path.Combine(args[0], "header.txt"), header);
File.WriteAllText(Path.Combine(args[0], "grow.lua"), grow);
File.WriteAllText(Path.Combine(args[0], "pair.lua"), pair);
File.WriteAllText(Path.Combine(args[0], "host.lua"), host);
byte[] digestBytes = SHA256.HashData(Encoding.UTF8.GetBytes(header + grow + pair + host));
string digest = Convert.ToHexString(digestBytes).ToLowerInvariant();
File.WriteAllText(Path.Combine(args[0], "digest.sha256"), digest + "\n");
Console.WriteLine("limit " + limit + " grew " + grew + " kept " + kept + " grow_by " + growBy + " slack " + slack + " gap " + gap + " " + digest);
Console.WriteLine("ORACLE:0");
return 0;

static int Need(string text, string pattern, string label)
{
    var match = Regex.Match(text, pattern);
    if (!match.Success)
    {
        Console.Error.WriteLine(label + " changed");
        Environment.Exit(1);
    }
    return int.Parse(match.Groups[1].Value, CultureInfo.InvariantCulture);
}

static string TestBody(string text, string name)
{
    string marker = "TEST_CASE_FIXTURE(SLuaFixture, \"" + name + "\")";
    int at = text.IndexOf(marker, StringComparison.Ordinal);
    if (at < 0)
        return null;
    int next = text.IndexOf("\nTEST_CASE", at + marker.Length, StringComparison.Ordinal);
    if (next < 0)
        next = text.Length;
    return text.Substring(at, next - at);
}

static string Raw(string text)
{
    int at = text.IndexOf("R\"(", StringComparison.Ordinal);
    if (at < 0)
        return null;
    int start = at + 3;
    int end = text.IndexOf(")\"", start, StringComparison.Ordinal);
    if (end < 0)
        return null;
    return text.Substring(start, end - start);
}

static string Git(string cwd, params string[] args)
{
    var start = new ProcessStartInfo
    {
        FileName = "git",
        WorkingDirectory = cwd,
        RedirectStandardOutput = true,
        RedirectStandardError = true,
        UseShellExecute = false,
    };
    foreach (string arg in args)
        start.ArgumentList.Add(arg);
    using var process = Process.Start(start);
    if (process == null)
        return "";
    string output = process.StandardOutput.ReadToEnd();
    process.WaitForExit();
    if (process.ExitCode != 0)
        return "";
    return output.Trim();
}
