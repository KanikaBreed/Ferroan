// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Globalization;
using System.Security.Cryptography;
using System.Text;

const string WantPin = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";

var description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}

CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");

if (args.Length != 1)
{
    Console.Error.WriteLine("usage: LslDefaultOracle <output-directory>");
    return 1;
}

string root = Environment.GetEnvironmentVariable("FERROAN_REF");
if (string.IsNullOrEmpty(root))
{
    string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    root = Path.Combine(home, "Git", "reference");
}

string checkout = Path.Combine(root, "OpenSim-Tranquillity");
string pin = Git(checkout, "rev-parse", "HEAD");
if (pin != WantPin)
{
    Console.Error.WriteLine("pin " + pin);
    return 1;
}

string dirty = Git(checkout, "status", "--porcelain");
if (dirty.Length != 0)
{
    Console.Error.WriteLine("checkout is dirty");
    return 1;
}

Directory.CreateDirectory(args[0]);
Write(args[0], "lsl", OpenSim.Framework.Constants.DefaultScriptText);
Write(args[0], "lua", OpenSim.Framework.DefaultLuaScript.Text);
return 0;

static void Write(string directory, string name, string text)
{
    byte[] bytes = Encoding.UTF8.GetBytes(text);
    string path = Path.Combine(directory, name + ".txt");
    File.WriteAllBytes(path, bytes);
    string digest = Convert.ToHexString(SHA256.HashData(bytes)).ToLowerInvariant();
    File.WriteAllText(Path.Combine(directory, name + ".sha256"), digest + "\n");
    Console.WriteLine(name + " " + bytes.Length + " " + digest);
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
