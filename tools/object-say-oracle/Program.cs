// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;

const string WantPin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";
const string WantMeta = "a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b";

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}
CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
if (args.Length != 1)
{
    Console.Error.WriteLine("usage: ObjectSayOracle <output-directory>");
    return 1;
}

string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}
string checkout = Path.Combine(root, "OpenSim-Tranquillity");
string metaverse = Path.Combine(root, "libopenmetaverse");
if (Git(checkout, "rev-parse", "HEAD") != WantPin || Git(metaverse, "rev-parse", "HEAD") != WantMeta)
{
    Console.Error.WriteLine("pin mismatch");
    return 1;
}
if (Git(checkout, "status", "--porcelain").Length != 0 || Git(metaverse, "status", "--porcelain").Length != 0)
{
    Console.Error.WriteLine("checkout is dirty");
    return 1;
}

string api = File.ReadAllText(Path.Combine(checkout, "Source/Phlox.ScriptEngine/LSLSystemAPI.cs"));
string types = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Framework/ChatTypeEnum.cs"));
string chat = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Region.CoreModules/Avatar/Chat/ChatModule.cs"));
string agent = File.ReadAllText(Path.Combine(metaverse, "OpenMetaverse/AgentManager.cs"));

if (!api.Contains("private const int MaxChatBytes = 1024;", StringComparison.Ordinal))
{
    Console.Error.WriteLine("MaxChatBytes changed");
    return 1;
}
if (!api.Contains("CapChatBytes(string msg) => CapUtf8Bytes(msg, MaxChatBytes)", StringComparison.Ordinal))
{
    Console.Error.WriteLine("CapChatBytes no longer calls CapUtf8Bytes");
    return 1;
}
string method = Extract(api, "private static string CapUtf8Bytes(string text, int max)");
if (method == null || !method.Contains("while (cut > 0 && (utf8[cut] & 0xC0) == 0x80) cut--;", StringComparison.Ordinal))
{
    Console.Error.WriteLine("CapUtf8Bytes changed");
    return 1;
}
if (!types.Contains("Say = 1,", StringComparison.Ordinal))
{
    Console.Error.WriteLine("Say changed");
    return 1;
}
if (!WindowHas(agent, "public enum ChatSourceType : byte", 400, "Object = 2"))
{
    Console.Error.WriteLine("ChatSourceType.Object changed");
    return 1;
}
if (!WindowHas(agent, "public enum ChatAudibleLevel : sbyte", 400, "Fully = 1"))
{
    Console.Error.WriteLine("ChatAudibleLevel.Fully changed");
    return 1;
}
if (!chat.Contains("if (c.Channel != 0 && c.Channel != DEBUG_CHANNEL) return;", StringComparison.Ordinal)
    || !chat.Contains("DeliverChatToAvatars(ChatSourceType.Object, c);", StringComparison.Ordinal))
{
    Console.Error.WriteLine("OnChatFromWorld changed");
    return 1;
}

string dir = Path.Combine(Path.GetTempPath(), "ferroan-object-say-cut");
Directory.CreateDirectory(dir);
string body = method.Replace("private static string", "public static string", StringComparison.Ordinal);
File.WriteAllText(Path.Combine(dir, "Cut.cs"), """
using System.Text;
public static class PinCut
{
""" + body + """

}
""");
File.WriteAllText(Path.Combine(dir, "Cut.csproj"), """
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net10.0</TargetFramework>
    <ImplicitUsings>enable</ImplicitUsings>
    <Nullable>disable</Nullable>
    <UseSharedCompilation>false</UseSharedCompilation>
  </PropertyGroup>
</Project>
""");
File.WriteAllText(Path.Combine(dir, "Program.cs"), """
using System.Text;
string over = new string('a', 1025);
string split = new string('a', 1023) + "\u00e9";
Write("say", PinCut.CapUtf8Bytes("Script running", 1024));
Write("over", PinCut.CapUtf8Bytes(over, 1024));
Write("split", PinCut.CapUtf8Bytes(split, 1024));
static void Write(string name, string text)
{
    Console.Write(name);
    Console.Write(' ');
    Console.WriteLine(Convert.ToHexString(Encoding.UTF8.GetBytes(text)).ToLowerInvariant());
}
""");

var run = Process.Start(new ProcessStartInfo
{
    FileName = "dotnet",
    ArgumentList = { "run", "--project", dir, "-c", "Release" },
    RedirectStandardOutput = true,
    RedirectStandardError = true,
    UseShellExecute = false,
});
if (run == null)
{
    Console.Error.WriteLine("could not start the cut");
    return 1;
}
string stdout = run.StandardOutput.ReadToEnd();
string stderr = run.StandardError.ReadToEnd();
run.WaitForExit();
if (run.ExitCode != 0)
{
    Console.Error.WriteLine(stderr);
    return 1;
}
var cuts = new Dictionary<string, byte[]>();
foreach (string line in stdout.Split('\n', StringSplitOptions.RemoveEmptyEntries))
{
    string[] parts = line.Trim().Split(' ');
    if (parts.Length != 2)
    {
        Console.Error.WriteLine("cut line " + line);
        return 1;
    }
    cuts[parts[0]] = Convert.FromHexString(parts[1]);
}
if (!cuts.ContainsKey("say") || !cuts.ContainsKey("over") || !cuts.ContainsKey("split"))
{
    Console.Error.WriteLine("cut output is incomplete");
    return 1;
}
if (Encoding.UTF8.GetString(cuts["say"]) != "Script running")
{
    Console.Error.WriteLine("say was cut");
    return 1;
}
if (cuts["over"].Length != 1024 || cuts["split"].Length != 1023)
{
    Console.Error.WriteLine("cut lengths " + cuts["over"].Length + " " + cuts["split"].Length);
    return 1;
}

var fields = new StringBuilder();
fields.Append("pin ").Append(WantPin).Append('\n');
fields.Append("metaverse ").Append(WantMeta).Append('\n');
fields.Append("source_type 2\n");
fields.Append("chat_type 1\n");
fields.Append("audible 1\n");
fields.Append("max_bytes 1024\n");
fields.Append("other_channel 0\n");
fields.Append("over 1025 61\n");
fields.Append("split 1023 61 \u00e9\n");
string fieldText = fields.ToString();
using var hasher = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
hasher.AppendData(Encoding.UTF8.GetBytes(fieldText));
hasher.AppendData(cuts["say"]);
hasher.AppendData(cuts["over"]);
hasher.AppendData(cuts["split"]);
string digest = Convert.ToHexString(hasher.GetHashAndReset()).ToLowerInvariant();

string output = args[0];
Directory.CreateDirectory(output);
File.WriteAllText(Path.Combine(output, "fields.txt"), fieldText);
File.WriteAllBytes(Path.Combine(output, "say.bin"), cuts["say"]);
File.WriteAllBytes(Path.Combine(output, "over.bin"), cuts["over"]);
File.WriteAllBytes(Path.Combine(output, "split.bin"), cuts["split"]);
File.WriteAllText(Path.Combine(output, "digest.sha256"), digest + "\n");
Console.WriteLine("say " + cuts["say"].Length + " over " + cuts["over"].Length + " split " + cuts["split"].Length + " " + digest);
Console.WriteLine("ORACLE:0");
return 0;

static string Extract(string source, string signature)
{
    int at = source.IndexOf(signature, StringComparison.Ordinal);
    if (at < 0)
        return null;
    int brace = source.IndexOf('{', at);
    if (brace < 0)
        return null;
    int depth = 0;
    for (int i = brace; i < source.Length; i++)
    {
        if (source[i] == '{')
            depth++;
        else if (source[i] == '}')
        {
            depth--;
            if (depth == 0)
                return source.Substring(at, i - at + 1);
        }
    }
    return null;
}

static bool WindowHas(string text, string marker, int window, string needle)
{
    int at = text.IndexOf(marker, StringComparison.Ordinal);
    if (at < 0)
        return false;
    int end = Math.Min(text.Length, at + window);
    return text.Substring(at, end - at).Contains(needle, StringComparison.Ordinal);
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
