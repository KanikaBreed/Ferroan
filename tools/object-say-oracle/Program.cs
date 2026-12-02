// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Region.ClientStack.LindenUDP;
using TokenBucket = OpenSim.Region.ClientStack.LindenUDP.TokenBucket;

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

string built = Assembly.GetExecutingAssembly()
    .GetCustomAttributes<AssemblyMetadataAttribute>()
    .FirstOrDefault(attribute => attribute.Key == "FerroanRef")?.Value;
string fromEnv = Environment.GetEnvironmentVariable("FERROAN_REF");
if (!string.IsNullOrEmpty(fromEnv) && built != fromEnv)
{
    Console.Error.WriteLine("reference root mismatch");
    return 1;
}
string root = built;
if (string.IsNullOrEmpty(root))
{
    root = fromEnv;
}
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
string view = File.ReadAllText(Path.Combine(
    checkout, "Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs"));
if (!view.Contains("int len = Util.osUTF8Getbytes(fromName, data, 11, 255, true);", StringComparison.Ordinal)
    || !view.Contains("byte[] msg = Util.StringToBytes1024(message);", StringComparison.Ordinal))
{
    Console.Error.WriteLine("SendChatMessage changed");
    return 1;
}
string util = File.ReadAllText(Path.Combine(checkout, "Source/OpenSim.Framework/Util.cs"));
if (!util.Contains("return Utils.StringToBytes(str, 1024);", StringComparison.Ordinal))
{
    Console.Error.WriteLine("StringToBytes1024 changed");
    return 1;
}
string utils = File.ReadAllText(Path.Combine(metaverse, "OpenMetaverse.Types/UtilsConversions.cs"));
string msgCount = Extract(utils, "public static int osUTF8GetBytesCount(ReadOnlySpan<char> str, int maxnbytes, out int maxsourcelen)");
string msgBytes = Extract(utils, "public static unsafe int osUTF8Getbytes(ReadOnlySpan<char> source, int srclenght, byte[] destiny, int maxdstlen)");
string msgPack = Extract(utils, "public static byte[] StringToBytes(ReadOnlySpan<char> str, int maxlen)");
string nameTop = Extract(util, "public static int osUTF8Getbytes(ReadOnlySpan<char> srcstr, byte[] dstarray, int maxdstlen, bool NullTerm = true)");
string namePos = Extract(util, "public static unsafe int osUTF8Getbytes(ReadOnlySpan<char> srcstr, byte[] dstarray, int pos, int maxdstlen, bool NullTerm = true)");
string namePtr = Extract(util, "public static unsafe int osUTF8Getbytes(char* srcarray, int srclength, byte* dstarray, int maxdstlen, bool NullTerm = true)");
if (msgCount == null || msgBytes == null || msgPack == null || nameTop == null || namePos == null || namePtr == null)
{
    Console.Error.WriteLine("serializer extract failed");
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
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
    <UseSharedCompilation>false</UseSharedCompilation>
  </PropertyGroup>
</Project>
""");
File.WriteAllText(Path.Combine(dir, "Wire.cs"), """
public static class PinMsg
{
""" + msgPack + "\n" + msgCount + "\n" + msgBytes + """
}
public static class PinName
{
""" + nameTop + "\n" + namePos + "\n" + namePtr + """
    public static byte[] Field(string text)
    {
        byte[] buf = new byte[255];
        int n = osUTF8Getbytes(text, buf, 255, true);
        if (n < 0 || n > buf.Length)
            throw new System.InvalidOperationException("name length");
        if (n == 0)
            return System.Array.Empty<byte>();
        byte[] cut = new byte[n];
        System.Array.Copy(buf, cut, n);
        return cut;
    }
}
""");
File.WriteAllText(Path.Combine(dir, "Program.cs"), """
using System.Text;
string over = new string('a', 1025);
string split = new string('a', 1023) + "\u00e9";
Write("say", Encoding.UTF8.GetBytes(PinCut.CapUtf8Bytes("Script running", 1024)));
Write("over", Encoding.UTF8.GetBytes(PinCut.CapUtf8Bytes(over, 1024)));
Write("split", Encoding.UTF8.GetBytes(PinCut.CapUtf8Bytes(split, 1024)));
Write("wire-say", PinMsg.StringToBytes("Script running", 1024));
Write("wire-empty", PinMsg.StringToBytes("", 1024));
Write("wire-nul", PinMsg.StringToBytes("\0running", 1024));
Write("wire-over", PinMsg.StringToBytes(PinCut.CapUtf8Bytes(over, 1024), 1024));
Write("wire-split", PinMsg.StringToBytes(PinCut.CapUtf8Bytes(split, 1024), 1024));
Write("name", PinName.Field("Prim"));
Write("name-empty", PinName.Field(""));
Write("name-nul", PinName.Field("\0"));
Write("name-long", PinName.Field(new string('a', 300)));
Write("name-split", PinName.Field(new string('a', 253) + "\u00e9"));
static void Write(string name, byte[] bytes)
{
    Console.Write(name);
    Console.Write(' ');
    Console.WriteLine(bytes.Length == 0 ? "-" : Convert.ToHexString(bytes).ToLowerInvariant());
}
""");

var run = Process.Start(new ProcessStartInfo
{
    FileName = "dotnet",
    ArgumentList = { "run", "--project", dir, "-c", "Release", "-tl:off" },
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
var wires = new Dictionary<string, byte[]>();
foreach (string line in stdout.Split('\n', StringSplitOptions.RemoveEmptyEntries))
{
    string[] parts = line.Trim().Split(' ');
    if (parts.Length != 2)
    {
        Console.Error.WriteLine("cut line " + line);
        return 1;
    }
    byte[] bytes = parts[1] == "-" ? Array.Empty<byte>() : Convert.FromHexString(parts[1]);
    if (parts[0].StartsWith("wire", StringComparison.Ordinal) || parts[0].StartsWith("name", StringComparison.Ordinal))
        wires[parts[0]] = bytes;
    else
        cuts[parts[0]] = bytes;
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
string[] wireOrder = {
    "wire-say", "wire-empty", "wire-nul", "wire-over", "wire-split",
    "name", "name-empty", "name-nul", "name-long", "name-split",
};
var wireText = new StringBuilder();
wireText.Append("pin ").Append(WantPin).Append('\n');
wireText.Append("metaverse ").Append(WantMeta).Append('\n');
wireText.Append("serializer StringToBytes1024 osUTF8Getbytes\n");
foreach (string key in wireOrder)
{
    if (!wires.ContainsKey(key))
    {
        Console.Error.WriteLine("missing " + key);
        return 1;
    }
    wireText.Append(key).Append(' ').Append(wires[key].Length).Append('\n');
}
string wireField = wireText.ToString();
using var wireHash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
wireHash.AppendData(Encoding.UTF8.GetBytes(wireField));
foreach (string key in wireOrder)
{
    wireHash.AppendData(wires[key]);
    string file = key + ".bin";
    File.WriteAllBytes(Path.Combine(output, file), wires[key]);
}
string wireDigest = Convert.ToHexString(wireHash.GetHashAndReset()).ToLowerInvariant();
File.WriteAllText(Path.Combine(output, "wire.txt"), wireField);
File.WriteAllText(Path.Combine(output, "wire.sha256"), wireDigest + "\n");
if (!view.Contains("Helpers.MSG_RELIABLE,", StringComparison.Ordinal)
    || !view.Contains("0xff, 0xff, 0, 139 // ID 139 (low frequency bigendian)", StringComparison.Ordinal)
    || !view.Contains("sourceID.ToBytes(data, pos); pos += 16;", StringComparison.Ordinal)
    || !view.Contains("fromPos.ToBytes(data, pos); pos += 12;", StringComparison.Ordinal))
{
    Console.Error.WriteLine("SendChatMessage header changed");
    return 1;
}
byte[] packet = CaptureChat(WireId(0x1111), WireId(0x2222));
var packetText = new StringBuilder();
packetText.Append("pin ").Append(WantPin).Append('\n');
packetText.Append("metaverse ").Append(WantMeta).Append('\n');
packetText.Append("header reliable sequence 1 id 139\n");
packetText.Append("sender LLClientView.SendChatMessage LLUDPServer.SendPacketFinal\n");
packetText.Append("source 1111 owner 2222 position 12.5 40 23\n");
packetText.Append("name Prim message Script running\n");
string packetField = packetText.ToString();
using var packetHash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
packetHash.AppendData(Encoding.UTF8.GetBytes(packetField));
packetHash.AppendData(packet);
string packetDigest = Convert.ToHexString(packetHash.GetHashAndReset()).ToLowerInvariant();
File.WriteAllBytes(Path.Combine(output, "packet.bin"), packet);
File.WriteAllText(Path.Combine(output, "packet.txt"), packetField);
File.WriteAllText(Path.Combine(output, "packet.sha256"), packetDigest + "\n");
Console.WriteLine("say " + cuts["say"].Length + " over " + cuts["over"].Length + " split " + cuts["split"].Length + " " + digest);
Console.WriteLine("wire " + wireDigest);
Console.WriteLine("packet " + packet.Length + " " + packetDigest);
Console.WriteLine("ORACLE:0");
return 0;

static byte[] WireId(ulong value)
{
    byte[] bytes = new byte[16];
    for (int i = 0; i < 8; i++)
        bytes[15 - i] = (byte)(value >> (8 * i));
    return bytes;
}

static byte[] CaptureChat(byte[] source, byte[] owner)
{
    using var listener = new UdpClient(new IPEndPoint(IPAddress.Loopback, 0));
    var remote = (IPEndPoint)listener.Client.LocalEndPoint;
    using var serverSocket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
    serverSocket.Bind(new IPEndPoint(IPAddress.Loopback, 0));
    var server = (LLUDPServer)RuntimeHelpers.GetUninitializedObject(typeof(LLUDPServer));
    SetMember(server, "m_udpSocket", serverSocket);
    var rates = new ThrottleRates(new IniConfigSource(new StringReader("")));
    var parent = new TokenBucket(null, rates.Total, rates.Total);
    var client = new LLUDPClient(server, rates, parent, 1, UUID.Zero, remote, 0, 0);
    if (!client.IsConnected)
        throw new InvalidOperationException("client is not connected");
    var view = (LLClientView)RuntimeHelpers.GetUninitializedObject(typeof(LLClientView));
    SetMember(view, "m_udpServer", server);
    SetMember(view, "m_udpClient", client);
    var sourceId = new UUID(source, 0);
    var ownerId = new UUID(owner, 0);
    if (!sourceId.GetBytes().AsSpan().SequenceEqual(source) || !ownerId.GetBytes().AsSpan().SequenceEqual(owner))
        throw new InvalidOperationException("UUID.ToBytes did not keep the wire id");
    view.SendChatMessage(
        "Script running",
        1,
        new Vector3(12.5f, 40f, 23f),
        "Prim",
        sourceId,
        ownerId,
        2,
        1);
    listener.Client.ReceiveTimeout = 2000;
    IPEndPoint from = new(IPAddress.Any, 0);
    byte[] got = listener.Receive(ref from);
    if (got.Length < 10 || got[0] != 0x40 || got[1] != 0 || got[2] != 0 || got[3] != 0 || got[4] != 1
        || got[6] != 0xff || got[7] != 0xff || got[8] != 0 || got[9] != 139)
        throw new InvalidOperationException("chat datagram was not the first reliable packet " + Convert.ToHexString(got.AsSpan(0, Math.Min(10, got.Length))));
    if (client.CurrentSequence != 1)
        throw new InvalidOperationException("sequence " + client.CurrentSequence);
    return got;
}

static void SetMember(object target, string name, object value)
{
    for (Type cursor = target.GetType(); cursor != null; cursor = cursor.BaseType)
    {
        FieldInfo field = cursor.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
        if (field != null)
        {
            field.SetValue(target, value);
            return;
        }
    }
    throw new InvalidOperationException(name + " was not found");
}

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
