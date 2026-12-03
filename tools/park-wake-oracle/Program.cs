// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;

string tranPin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";
string sluaPin = "a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1";
int resumeCap = 32;

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14"))
    Fail("runtime " + description);
CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
if (CultureInfo.CurrentCulture.Name != "en-US")
    Fail("culture " + CultureInfo.CurrentCulture.Name);
if (args.Length != 1)
    Fail("usage: park-wake-oracle <output-directory>");

string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}
string tran = Path.Combine(root, "OpenSim-Tranquillity");
string slua = Path.Combine(root, "slua");
RequirePin(tran, tranPin);
RequirePin(slua, sluaPin);

string scheduler = File.ReadAllText(Path.Combine(tran, "Source", "Phlox.ScriptEngine", "PhloxExecutionScheduler.cs"));
string scriptHeader = File.ReadAllText(Path.Combine(slua, "Executor", "include", "Luau", "Script.h"));
string fixture = File.ReadAllText(Path.Combine(slua, "tests", "SLExecutorFixture.h"));
string tests = File.ReadAllText(Path.Combine(slua, "tests", "SLExecutor.test.cpp"));

if (!scheduler.Contains("private const int MAX_EVENT_QUEUE_DEPTH = 64;"))
    Fail("MAX_EVENT_QUEUE_DEPTH");
if (!scheduler.Contains("public enum WakeEvent { None, Timer, Touch, MinDelay }"))
    Fail("WakeEvent");
int methodAt = scheduler.IndexOf("private void CheckSleepingScripts()");
if (methodAt < 0)
    Fail("CheckSleepingScripts");
string method = BraceBody(scheduler, scheduler.IndexOf('{', methodAt));
if (!method.Contains("if (now < s.ReadyOn) break;"))
    Fail("ready comparison");
if (!method.Contains("m_SleepHeap.DeleteMin();"))
    Fail("DeleteMin");
int firstSwitch = method.IndexOf("switch (s.Event)");
int secondSwitch = method.IndexOf("switch (s.Event)", firstSwitch + 1);
if (secondSwitch < 0)
    Fail("wake switch");
string wakeSwitch = BraceBody(method, method.IndexOf('{', secondSwitch));
string noneCase = CaseBody(wakeSwitch, "None", "Timer");
string timerCase = CaseBody(wakeSwitch, "Timer", "MinDelay");
string minCase = CaseBody(wakeSwitch, "MinDelay", "Touch");
string touchCase = CaseBody(wakeSwitch, "Touch", null);
if (!noneCase.Contains("AddToRunQueue(script);"))
    Fail("none does not return");
if (timerCase.Contains("AddToRunQueue") || minCase.Contains("AddToRunQueue") || touchCase.Contains("AddToRunQueue"))
    Fail("a later wake returns to the run queue");

if (!fixture.Contains("last constructed wins"))
    Fail("clock lifetime");
if (!fixture.Contains("callbacks.quantaClockProvider = FakeQuantaClock::read;"))
    Fail("quanta clock");
if (!fixture.Contains("callbacks.interruptInstallPolicy = Luau::Executor::InterruptInstallPolicy::Resident;"))
    Fail("Resident");

var statuses = ParseStatuses(scriptHeader);
int testAt = tests.IndexOf("TEST_CASE_FIXTURE(SLuaFixture, \"SLExecutor quanta preemption\")");
if (testAt < 0)
    Fail("quanta test");
string testBody = BraceBody(tests, tests.IndexOf('{', testAt));
var step = One(testBody, @"clock_step\s*=\s*([0-9]+\.[0-9]+)");
var firstResume = Regex.Match(testBody, @"resume\(exec,\s*([0-9]+\.[0-9]+),\s*HandlerRunStatus::([A-Za-z]+)\)");
var done = Regex.Match(testBody, @"resumeToCompletion\(exec,\s*([0-9]+\.[0-9]+),\s*HandlerRunStatus::([A-Za-z]+),\s*&preemptions\)");
if (!firstResume.Success || !done.Success)
    Fail("resume shape");
if (firstResume.Groups[1].Value != done.Groups[1].Value)
    Fail("quanta mismatch");
if (firstResume.Groups[2].Value != "Preempted" || done.Groups[2].Value != "Ok")
    Fail("status names");
if (!testBody.Contains("CHECK(exec.isYieldDue());") || !testBody.Contains("CHECK(exec.isHandlerActive());"))
    Fail("yield checks");
string minPreempt = One(testBody, @"preemptions\s*>=\s*(\d+)");
string sleepText = One(testBody, @"getSleep\(\)\s*==\s*([0-9]+\.[0-9]+)f");
string printed = One(testBody, @"\{""([^""]+)""\}");
int rawAt = testBody.IndexOf("R\"(");
int rawEnd = testBody.IndexOf(")\"", rawAt + 3);
if (rawAt < 0 || rawEnd < 0)
    Fail("script body");
string source = testBody.Substring(rawAt + 3, rawEnd - (rawAt + 3));
if (!source.Contains("print(\"" + printed + "\")"))
    Fail("print does not match the capture");

var returns = new Dictionary<string, bool>
{
    ["none"] = true,
    ["timer"] = false,
    ["touch"] = false,
    ["mindelay"] = false,
};
// Constructed trace of the wake rule. This is not a captured scheduler log.
var replay = new StringBuilder();
var sim = new Sim(returns);
foreach (string command in new[]
{
    "enqueue 7",
    "sleep 7 100 none",
    "enqueue 8",
    "sleep 8 50 timer",
    "tick 40",
    "tick 50",
    "tick 100",
    "enqueue 9",
    "sleep 9 10 touch",
    "tick 10",
    "sleep 3 1 mindelay",
    "tick 1",
    "sleep 4 5 none",
    "tick 4",
    "tick 5",
})
    sim.Apply(command, replay);

var header = new StringBuilder();
header.Append("pin ").Append(tranPin).Append('\n');
header.Append("slua ").Append(sluaPin).Append('\n');
header.Append("heap 64\n");
header.Append("run 64\n");
header.Append("resumes ").Append(resumeCap.ToString(CultureInfo.InvariantCulture)).Append('\n');
header.Append("clock_step ").Append(step).Append('\n');
header.Append("quanta ").Append(firstResume.Groups[1].Value).Append('\n');
header.Append("first Preempted\n");
header.Append("yield_due 1\n");
header.Append("handler_active 1\n");
header.Append("min_preemptions ").Append(minPreempt).Append('\n');
header.Append("sleep ").Append(sleepText).Append('\n');
header.Append("printed ").Append(printed).Append('\n');
header.Append("due ready_on<=now\n");
foreach (var pair in statuses)
    header.Append("status ").Append(pair.Key).Append(' ').Append(pair.Value.ToString(CultureInfo.InvariantCulture)).Append('\n');
header.Append("policy none returns\n");
header.Append("policy timer drops\n");
header.Append("policy touch drops\n");
header.Append("policy mindelay drops\n");

string headerText = header.ToString();
string replayText = replay.ToString();
Directory.CreateDirectory(args[0]);
var utf8 = new UTF8Encoding(false);
File.WriteAllText(Path.Combine(args[0], "header.txt"), headerText, utf8);
File.WriteAllText(Path.Combine(args[0], "source.lua"), source, utf8);
File.WriteAllText(Path.Combine(args[0], "replay.txt"), replayText, utf8);
byte[] digestBytes = SHA256.HashData(Combine(utf8.GetBytes(headerText), utf8.GetBytes(source), utf8.GetBytes(replayText)));
File.WriteAllText(Path.Combine(args[0], "digest.sha256"), Convert.ToHexString(digestBytes).ToLowerInvariant() + "\n", utf8);
Console.WriteLine("ORACLE:0");

static byte[] Combine(params byte[][] parts)
{
    int len = 0;
    foreach (byte[] part in parts)
        len += part.Length;
    var all = new byte[len];
    int at = 0;
    foreach (byte[] part in parts)
    {
        Buffer.BlockCopy(part, 0, all, at, part.Length);
        at += part.Length;
    }
    return all;
}

static Dictionary<string, int> ParseStatuses(string header)
{
    int at = header.IndexOf("enum class HandlerRunStatus");
    if (at < 0)
        Fail("HandlerRunStatus");
    string body = BraceBody(header, header.IndexOf('{', at));
    var statuses = new Dictionary<string, int>();
    int next = 0;
    foreach (string raw in body.Split('\n'))
    {
        string line = raw;
        int slash = line.IndexOf("//");
        if (slash >= 0)
            line = line.Substring(0, slash);
        line = line.Trim().Trim('{', '}', ',', ' ');
        if (line.Length == 0)
            continue;
        var match = Regex.Match(line, @"^([A-Za-z_][A-Za-z0-9_]*)(?:\s*=\s*(\d+))?$");
        if (!match.Success)
            Fail("status line " + line);
        if (match.Groups[2].Success)
            next = int.Parse(match.Groups[2].Value, CultureInfo.InvariantCulture);
        statuses[match.Groups[1].Value] = next;
        next += 1;
    }
    foreach (string name in new[] { "Ok", "Preempted", "StateChange", "Fault", "NotRun", "Refused" })
    {
        if (!statuses.ContainsKey(name))
            Fail("missing status " + name);
    }
    if (statuses["Ok"] != 0 || statuses["Preempted"] != 1)
        Fail("status codes");
    return statuses;
}

static string CaseBody(string body, string label, string next)
{
    string needle = "case SleepEntry.WakeEvent." + label + ":";
    int start = body.IndexOf(needle);
    if (start < 0)
        Fail("missing case " + label);
    int end = next == null ? body.Length : body.IndexOf("case SleepEntry.WakeEvent." + next + ":", start + needle.Length);
    if (end < 0)
        Fail("missing case " + next);
    return body.Substring(start, end - start);
}

static string One(string text, string pattern)
{
    var matches = Regex.Matches(text, pattern);
    if (matches.Count != 1)
        Fail(pattern + " count " + matches.Count.ToString(CultureInfo.InvariantCulture));
    return matches[0].Groups[1].Value;
}

static string BraceBody(string text, int open)
{
    if (open < 0 || open >= text.Length || text[open] != '{')
        Fail("missing brace");
    int depth = 0;
    for (int i = open; i < text.Length; i++)
    {
        if (text[i] == '{')
            depth += 1;
        else if (text[i] == '}')
        {
            depth -= 1;
            if (depth == 0)
                return text.Substring(open, i - open + 1);
        }
    }
    Fail("unbalanced brace");
    return "";
}

static void RequirePin(string dir, string pin)
{
    string head = Git(dir, "rev-parse HEAD").Trim();
    if (head != pin)
        Fail(dir + " pin " + head);
    string porcelain = Git(dir, "status --porcelain");
    if (porcelain.Trim().Length != 0)
        Fail(dir + " porcelain");
}

static string Git(string dir, string gitArgs)
{
    var start = new ProcessStartInfo
    {
        FileName = "git",
        Arguments = "-C \"" + dir + "\" " + gitArgs,
        RedirectStandardOutput = true,
        RedirectStandardError = true,
        UseShellExecute = false,
    };
    using var process = Process.Start(start);
    if (process == null)
        Fail("git did not start");
    string output = process.StandardOutput.ReadToEnd();
    process.WaitForExit();
    if (process.ExitCode != 0)
        Fail("git " + gitArgs);
    return output;
}

static Exception Fail(string message)
{
    Console.Error.WriteLine(message);
    Environment.Exit(1);
    throw new InvalidOperationException(message);
}

sealed class Sim
{
    readonly Dictionary<string, bool> returns;
    readonly List<long> running = new();
    readonly List<Sleep> sleeping = new();

    public Sim(Dictionary<string, bool> returns)
    {
        this.returns = returns;
    }

    public void Apply(string command, StringBuilder replay)
    {
        replay.Append(command).Append('\n');
        string[] parts = command.Split(' ');
        if (parts[0] == "enqueue")
        {
            long id = long.Parse(parts[1], CultureInfo.InvariantCulture);
            if (!running.Contains(id) && sleeping.TrueForAll(entry => entry.Id != id))
                running.Add(id);
            replay.Append("ok\n");
            return;
        }
        if (parts[0] == "sleep")
        {
            long id = long.Parse(parts[1], CultureInfo.InvariantCulture);
            long ready = long.Parse(parts[2], CultureInfo.InvariantCulture);
            string wake = parts[3];
            Sleep existing = sleeping.Find(entry => entry.Id == id);
            if (existing != null)
            {
                existing.Ready = ready;
                existing.Wake = wake;
            }
            else
                sleeping.Add(new Sleep { Id = id, Ready = ready, Wake = wake });
            running.Remove(id);
            replay.Append("ok\n");
            return;
        }
        long now = long.Parse(parts[1], CultureInfo.InvariantCulture);
        bool moved = true;
        while (moved)
        {
            moved = false;
            Sleep due = null;
            foreach (Sleep entry in sleeping)
            {
                if (due == null || entry.Ready < due.Ready || (entry.Ready == due.Ready && entry.Id < due.Id))
                    due = entry;
            }
            if (due == null || now < due.Ready)
                break;
            sleeping.Remove(due);
            moved = true;
            if (returns[due.Wake] && !running.Contains(due.Id))
                running.Add(due.Id);
        }
        replay.Append("running");
        foreach (long id in running)
            replay.Append(' ').Append(id.ToString(CultureInfo.InvariantCulture));
        replay.Append('\n');
        sleeping.Sort((left, right) =>
        {
            int byReady = left.Ready.CompareTo(right.Ready);
            return byReady != 0 ? byReady : left.Id.CompareTo(right.Id);
        });
        replay.Append("sleeping");
        foreach (Sleep entry in sleeping)
            replay.Append(' ').Append(entry.Id.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(entry.Ready.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(entry.Wake);
        replay.Append('\n');
    }

    sealed class Sleep
    {
        public long Id;
        public long Ready;
        public string Wake;
    }
}
