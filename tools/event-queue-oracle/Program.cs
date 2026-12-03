// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;

const string WantPin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";
string[] Overflow = { "ON_REZ", "STATE_ENTRY", "STATE_EXIT", "TIMER" };

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}
CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
if (args.Length != 1)
{
    Console.Error.WriteLine("usage: EventQueueOracle <output-directory>");
    return 1;
}

string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}
string checkout = Path.Combine(root, "OpenSim-Tranquillity");
if (Git(checkout, "rev-parse", "HEAD") != WantPin)
{
    Console.Error.WriteLine("pin mismatch");
    return 1;
}
if (Git(checkout, "status", "--porcelain").Length != 0)
{
    Console.Error.WriteLine("checkout is dirty");
    return 1;
}

string runtime = File.ReadAllText(Path.Combine(checkout, "Source/InWorldz.Phlox/VM/RuntimeState.cs"));
string scheduler = File.ReadAllText(Path.Combine(checkout, "Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs"));
int size = Const(runtime, "MAX_EVENT_QUEUE_SIZE");
int depth = Const(scheduler, "MAX_EVENT_QUEUE_DEPTH");
if (size != depth)
{
    Console.Error.WriteLine("depth " + size + " " + depth);
    return 1;
}
if (!scheduler.Contains("OTHER_ANSWER_LIMIT = MAX_EVENT_QUEUE_DEPTH / 2", StringComparison.Ordinal))
{
    Console.Error.WriteLine("other-answer limit is not half the depth");
    return 1;
}
int other = depth / 2;
if (!WindowHas(runtime, "OVERFLOWABLE_EVENTS", 800, Overflow))
{
    Console.Error.WriteLine("QueueEvent overflow set changed");
    return 1;
}
if (!WindowHas(scheduler, "static bool OverflowsQueueLimit", 500, Overflow))
{
    Console.Error.WriteLine("scheduler overflow set changed");
    return 1;
}
string[] required =
{
    "EventQueue.Count < MAX_EVENT_QUEUE_SIZE || AllowOverflow",
    "AnswersOtherScript && script.ScriptState.EventQueue.Count >= OTHER_ANSWER_LIMIT",
    "EventQueue.Count >= MAX_EVENT_QUEUE_DEPTH && !OverflowsQueueLimit",
    "AnswersOtherScript && queueDepth >= OTHER_ANSWER_LIMIT",
    "queueDepth >= MAX_EVENT_QUEUE_DEPTH && !OverflowsQueueLimit",
};
foreach (string needle in required)
{
    if (!scheduler.Contains(needle, StringComparison.Ordinal) && !runtime.Contains(needle, StringComparison.Ordinal))
    {
        Console.Error.WriteLine("missing " + needle);
        return 1;
    }
}

Directory.CreateDirectory(args[0]);
var text = new StringBuilder();
text.Append("pin ").Append(WantPin).Append('\n');
text.Append("depth ").Append(depth).Append('\n');
text.Append("other ").Append(other).Append('\n');
text.Append("overflow");
foreach (string name in Overflow)
    text.Append(' ').Append(name);
text.Append('\n');
text.Append("source RuntimeState.cs QueueEvent\n");
text.Append("source PhloxExecutionScheduler.cs OverflowsQueueLimit\n");
foreach (string needle in required)
    text.Append("rule ").Append(needle).Append('\n');
string body = text.ToString();
string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(body))).ToLowerInvariant();
File.WriteAllText(Path.Combine(args[0], "queue.txt"), body);
File.WriteAllText(Path.Combine(args[0], "queue.sha256"), digest + "\n");
Console.WriteLine("depth " + depth + " other " + other + " " + digest);
return 0;

static int Const(string text, string name)
{
    string needle = name + " = ";
    int at = text.IndexOf(needle, StringComparison.Ordinal);
    if (at < 0)
        throw new InvalidOperationException(name);
    int start = at + needle.Length;
    int end = start;
    while (end < text.Length && char.IsDigit(text[end]))
        end++;
    return int.Parse(text.Substring(start, end - start), CultureInfo.InvariantCulture);
}

static bool WindowHas(string text, string marker, int length, string[] names)
{
    int at = text.IndexOf(marker, StringComparison.Ordinal);
    if (at < 0)
        return false;
    string window = text.Substring(at, Math.Min(text.Length - at, length));
    foreach (string name in names)
    {
        if (!window.Contains(name, StringComparison.Ordinal))
            return false;
    }
    return true;
}

static string Git(string checkout, params string[] gitArgs)
{
    var start = new ProcessStartInfo("git")
    {
        WorkingDirectory = checkout,
        RedirectStandardOutput = true,
        RedirectStandardError = true,
        UseShellExecute = false,
    };
    start.ArgumentList.Add("-C");
    start.ArgumentList.Add(checkout);
    foreach (string arg in gitArgs)
        start.ArgumentList.Add(arg);
    using Process process = Process.Start(start);
    string output = process.StandardOutput.ReadToEnd().Trim();
    process.WaitForExit();
    if (process.ExitCode != 0)
    {
        Console.Error.WriteLine(process.StandardError.ReadToEnd());
        Environment.Exit(1);
    }
    return output;
}
