// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Net;
using System.Net.Http;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using IPNetwork = LukeSkywalker.IPNetwork.IPNetwork;

if (args.Length < 3)
{
    Console.Error.WriteLine("usage: ScriptHttpOracle cases.json digest.json literals.json");
    return 1;
}

string description = System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription;
if (!description.Contains("10.0.14", StringComparison.Ordinal))
{
    Console.Error.WriteLine("runtime " + description);
    return 1;
}

CultureInfo culture = CultureInfo.GetCultureInfo("en-US");
CultureInfo.CurrentCulture = culture;
CultureInfo.CurrentUICulture = culture;

JsonDocument document;
try
{
    document = JsonDocument.Parse(File.ReadAllText(args[0]));
}
catch (Exception ex)
{
    Console.Error.WriteLine(ex.Message);
    return 1;
}

if (document.RootElement.ValueKind != JsonValueKind.Array || document.RootElement.GetArrayLength() == 0)
{
    Console.Error.WriteLine("no cases");
    return 1;
}

var canonical = new StringBuilder();
var lines = new List<(string Id, string Line)>();
foreach (JsonElement item in document.RootElement.EnumerateArray())
{
    string id = item.GetProperty("id").GetString();
    string line;
    try
    {
        line = World.Run(id, item);
    }
    catch (Exception ex)
    {
        Console.Error.WriteLine(id + ": " + ex.GetType().Name + ": " + ex.Message);
        return 1;
    }
    lines.Add((id, line));
    canonical.Append(line);
    canonical.Append('\n');
}

string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString()))).ToLowerInvariant();
var digestJson = new Dictionary<string, object>
{
    ["runtime"] = "10.0.14",
    ["pin"] = "41f18f983bb2bfc82e033fed410d361ba57d5aa4",
    ["culture"] = "en-US",
    ["ipnetwork"] = "LukeSkywalker.IPNetwork",
    ["cases"] = lines.Count,
    ["digest"] = digest,
};
File.WriteAllText(args[1], JsonSerializer.Serialize(digestJson, new JsonSerializerOptions { WriteIndented = true }) + "\n");
var literals = lines.Select(item => new Dictionary<string, string> { ["id"] = item.Id, ["line"] = item.Line }).ToList();
File.WriteAllText(args[2], JsonSerializer.Serialize(literals, new JsonSerializerOptions { WriteIndented = true }) + "\n");
Console.WriteLine(digest);
Console.WriteLine("cases " + lines.Count);
return 0;

static class World
{
    const long TicksPerSecond = 10_000_000;
    const string DefaultBlacklist =
        "0.0.0.0/8|10.0.0.0/8|100.64.0.0/10|127.0.0.0/8|169.254.0.0/16|172.16.0.0/12|192.0.0.0/24|192.0.2.0/24|192.88.99.0/24|192.168.0.0/16|198.18.0.0/15|198.51.100.0/24|203.0.113.0/24|224.0.0.0/4|240.0.0.0/4|255.255.255.255/32";

    public static string Run(string id, JsonElement item)
    {
        var box = new Box();
        var parts = new List<string>();
        foreach (JsonElement step in item.GetProperty("steps").EnumerateArray())
            parts.Add(box.Apply(step));
        return id + " | " + string.Join(" | ", parts);
    }

    sealed class Box
    {
        public NameMap Dns = new();
        public Module Module;
        public Guid Last = Guid.Empty;

        public string Apply(JsonElement step)
        {
            if (step.TryGetProperty("dns", out JsonElement dns))
                Dns = NameMap.Read(dns);
            if (step.TryGetProperty("hosts", out JsonElement hosts) && step.GetProperty("op").GetString() == "dns")
                Dns = NameMap.Read(hosts);
            string op = step.GetProperty("op").GetString();
            if (op == "dns")
            {
                if (step.TryGetProperty("now", out JsonElement now))
                    Module.Now = now.GetInt64();
                return "dns";
            }
            if (step.TryGetProperty("now", out JsonElement clock) && Module is not null)
                Module.Now = clock.GetInt64();
            switch (op)
            {
                case "cidr": return Cidr(step);
                case "parse": return Parse(step);
                case "module": return Open(step);
                case "allow": return Allow(step);
                case "connect": return Connect(step);
                case "throttle": return Throttle(step);
                case "mime": return "mime=" + (MimeValid(step.GetProperty("value").GetString()) ? "yes" : "no");
                case "start": return Start(step);
                case "send": return Send();
                case "respond": return Respond(step);
                case "next": return Next();
                case "stop": return Stop(step);
                case "make": return "make=00000000-0000-0000-0000-000000000000";
                default: throw new InvalidOperationException(op);
            }
        }

        static string Cidr(JsonElement step)
        {
            var parts = new List<string>();
            foreach (JsonElement item in step.GetProperty("items").EnumerateArray())
            {
                string cidr = item.GetProperty("cidr").GetString();
                string ip = item.GetProperty("ip").GetString();
                if (!IPNetwork.TryParse(cidr, out IPNetwork network))
                {
                    parts.Add("invalid " + cidr);
                    continue;
                }
                bool contains = IPNetwork.Contains(network, IPAddress.Parse(ip));
                parts.Add(network.ToString() + " " + ip + " " + Yes(contains));
            }
            return string.Join(",", parts);
        }

        string Parse(JsonElement step)
        {
            bool hostNames = step.TryGetProperty("hosts", out JsonElement flag) && flag.GetBoolean();
            if (step.TryGetProperty("dns", out JsonElement dns))
                Dns = NameMap.Read(dns);
            var list = ConfigList.Parse(step.GetProperty("list").GetString(), hostNames, Dns);
            return "nets=" + string.Join(",", list.Nets) + " eps=" + string.Join(",", list.Ends) + " hosts=" + string.Join(",", list.Hosts);
        }

        string Open(JsonElement step)
        {
            int timeout = Int(step, "timeout", 30000);
            int threads = Int(step, "threads", 8);
            int body = Int(step, "body_max", 16384);
            if (timeout > 60000)
                timeout = 60000;
            else if (timeout < 200)
                timeout = 200;
            var module = new Module
            {
                Timeout = timeout,
                Pool = Math.Min(threads, 10),
                BodyMax = body,
                Buffer = body * 2,
                PrimPerSec = Float(step, "prim_per_sec", 1f),
                PrimBurst = Float(step, "prim_burst", 3f),
                OwnerPerSec = Float(step, "owner_per_sec", 25f),
                OwnerBurst = Float(step, "owner_burst", 5f),
                Now = step.TryGetProperty("now", out JsonElement now) ? now.GetInt64() : 0,
            };
            string blacklist = step.TryGetProperty("blacklist", out JsonElement listed)
                ? listed.GetString()
                : DefaultBlacklist;
            string except = step.TryGetProperty("except", out JsonElement extra) ? extra.GetString() : "";
            int refresh = Int(step, "refresh_min", 30);
            module.Filter = PinFilter.Build(blacklist, except, refresh, module.Now, Dns);
            Module = module;
            return "timeout=" + timeout + " pool=" + module.Pool + " body=" + body + " buffer=" + module.Buffer
                + " redirect=no expect=no close=yes";
        }

        string Allow(JsonElement step)
        {
            try
            {
                var uri = new Uri(step.GetProperty("url").GetString());
                return "allow=" + Yes(Module.Filter.CheckAllowed(uri, Module.Now, Dns));
            }
            catch (UriFormatException)
            {
                return "allow=invalid";
            }
        }

        string Connect(JsonElement step)
        {
            var uri = new Uri(step.GetProperty("url").GetString());
            if (step.TryGetProperty("via", out JsonElement via))
            {
                int port = step.TryGetProperty("via_port", out JsonElement viaPort) ? viaPort.GetInt32() : uri.Port;
                if (!GoesToTarget(uri, via.GetString(), port))
                    return "connect=proxy";
            }
            string host = uri.Host;
            try
            {
                Module.Filter.Refresh(Module.Now, Dns);
                IPAddress[] answers = Dns.Resolve(host);
                foreach (IPAddress addr in answers)
                {
                    if (!Module.Filter.AddressAllowed(addr, uri.Port))
                        continue;
                    IPAddress v4 = AsV4(addr);
                    if (v4 is not null)
                        return "connect=" + v4;
                }
            }
            catch (InvalidOperationException)
            {
                throw;
            }
            return "connect=refused:Request to " + host + " disallowed by filter";
        }

        string Throttle(JsonElement step)
        {
            uint local = step.GetProperty("local").GetUInt32();
            var owner = Guid.Parse(step.GetProperty("owner").GetString());
            double at = step.GetProperty("at").GetDouble();
            bool ret = Module.Check(local, owner, at);
            return "ret=" + Yes(ret) + " prim=" + Bits(Module.Prim(local)) + " owner=" + Bits(Module.Owner(owner));
        }

        string Start(JsonElement step)
        {
            var parameters = Strings(step, "params");
            var headers = Pairs(step, "headers");
            string body = step.TryGetProperty("body", out JsonElement raw) ? raw.GetString() : "";
            try
            {
                var parsed = Walk(parameters, Module.BodyMax);
                var id = Guid.Parse(step.GetProperty("id").GetString());
                Last = id;
                Module.Pending[id] = new Pending
                {
                    Item = Guid.Parse(step.GetProperty("item").GetString()),
                    Url = step.GetProperty("url").GetString(),
                    Method = parsed.Method,
                    Mime = parsed.Mime,
                    MaxLen = parsed.MaxLen,
                    Verify = parsed.Verify,
                    Pragma = parsed.Pragma,
                    Headers = headers,
                    Body = body,
                };
                return "start=queued method=" + parsed.Method + " mime=" + parsed.Mime + " maxlen=" + parsed.MaxLen
                    + " verify=" + Yes(parsed.Verify) + " pragma=" + Yes(parsed.Pragma);
            }
            catch (MimeException)
            {
                return "start=mime";
            }
            catch (FormatException)
            {
                return "start=throw";
            }
            catch (IndexOutOfRangeException)
            {
                return "start=throw";
            }
            catch (ArgumentOutOfRangeException)
            {
                return "start=throw";
            }
        }

        string Send()
        {
            Pending pending = Module.Pending[Last];
            var request = new HttpRequestMessage(new HttpMethod(pending.Method), pending.Url);
            int datalen;
            if (!string.IsNullOrEmpty(pending.Body))
            {
                byte[] data = Encoding.UTF8.GetBytes(pending.Body);
                datalen = data.Length;
                request.Content = new ByteArrayContent(data);
            }
            else
                datalen = -1;
            foreach (var entry in pending.Headers)
                AddHeader(entry.Name, entry.Value, request);
            if (pending.Pragma)
                request.Headers.TryAddWithoutValidation("Pragma", "no-cache");
            request.Headers.TransferEncodingChunked = false;
            request.Headers.ConnectionClose = true;
            if (datalen > 0)
            {
                request.Content.Headers.TryAddWithoutValidation("Content-Type", pending.Mime);
                request.Content.Headers.TryAddWithoutValidation("Content-Length", datalen.ToString(CultureInfo.InvariantCulture));
            }
            return Dump(request);
        }

        string Respond(JsonElement step)
        {
            Pending pending = Module.Pending[Last];
            int status = step.GetProperty("status").GetInt32();
            string location = step.TryGetProperty("location", out JsonElement loc) ? loc.GetString() : null;
            string body = step.TryGetProperty("body", out JsonElement raw) ? raw.GetString() : "";
            long? length = step.TryGetProperty("content_length", out JsonElement len) ? len.GetInt64() : null;
            if (status is 301 or 302 or 303 or 307)
                return Redirect(pending, location);
            if (status == 0)
            {
                Module.Finish(Last, 499, "", 1);
                return "status=499 body= completes=1";
            }
            string text = ReadBody(body, length, pending.MaxLen);
            Module.Finish(Last, status, text, 1);
            return "status=" + status + " body=" + Esc(text) + " completes=1";
        }

        string Redirect(Pending pending, string location)
        {
            if (pending.Redirects >= 10)
            {
                string limited = "Number of redirects exceeded max redirects";
                Module.Finish(Last, 499, limited, 1);
                return "status=499 body=" + Esc(limited) + " completes=1";
            }
            if (location is null)
            {
                string missing = "HTTP redirect code but no location header";
                Module.Finish(Last, 499, missing, 1);
                return "status=499 body=" + Esc(missing) + " completes=1";
            }
            if (!Uri.TryCreate(pending.Url, UriKind.Absolute, out Uri current))
            {
                string invalid = "HTTP redirect code but invalid location header";
                Module.Finish(Last, 499, invalid, 1);
                return "status=499 body=" + Esc(invalid) + " completes=1";
            }
            if (!Uri.TryCreate(location, UriKind.RelativeOrAbsolute, out Uri locationUri))
            {
                string invalid = "HTTP redirect code but invalid location header";
                Module.Finish(Last, 499, invalid, 2);
                return "status=499 body=" + Esc(invalid) + " completes=2";
            }
            if (!locationUri.IsAbsoluteUri)
            {
                string joined = current.Scheme + "://" + current.DnsSafeHost + ":" + current.Port + "/" + locationUri.OriginalString;
                if (!Uri.TryCreate(joined, UriKind.RelativeOrAbsolute, out locationUri))
                {
                    string invalid = "HTTP redirect code but invalid location header";
                    Module.Finish(Last, 499, invalid, 2);
                    return "status=499 body=" + Esc(invalid) + " completes=2";
                }
            }
            if (!Module.Filter.CheckAllowed(locationUri, Module.Now, Dns))
            {
                string blocked = "URL from HTTP redirect blocked: " + locationUri.AbsoluteUri;
                Module.Finish(Last, 499, blocked, 1);
                return "status=499 body=" + Esc(blocked) + " completes=1";
            }
            pending.Url = locationUri.AbsoluteUri;
            pending.Redirects++;
            return "redirect=" + pending.Url + " n=" + pending.Redirects;
        }

        string Next()
        {
            if (Module.Completed.Count == 0)
                return "next=none";
            var item = Module.Completed.Dequeue();
            return "next=" + item.Status + " body=" + Esc(item.Body);
        }

        string Stop(JsonElement step)
        {
            uint local = step.GetProperty("local").GetUInt32();
            var item = Guid.Parse(step.GetProperty("item").GetString());
            double at = step.GetProperty("at").GetDouble();
            var drop = new List<Guid>();
            foreach (var pair in Module.Pending)
            {
                if (pair.Value.Item == item)
                    drop.Add(pair.Key);
            }
            foreach (Guid id in drop)
                Module.Pending.Remove(id);
            bool removed = false;
            if (Module.Prims.TryGetValue(local, out var slot))
            {
                double grown = slot.Control + Module.OwnerPerSec * (at - slot.Last);
                if (grown >= Module.PrimBurst)
                {
                    Module.Prims.Remove(local);
                    removed = true;
                }
            }
            return "stop=removed=" + Yes(removed) + " pending=" + Module.Pending.Count;
        }
    }

    static string Yes(bool value) => value ? "yes" : "no";

    static string Esc(string text) => text.Replace("\\", "\\\\").Replace("\n", "\\n").Replace("\r", "\\r").Replace("|", "\\|");

    static string Bits(float? value)
    {
        if (value is not float number)
            return "-";
        return unchecked((uint)BitConverter.SingleToInt32Bits(number)).ToString("x8");
    }

    static int Int(JsonElement step, string name, int fallback)
        => step.TryGetProperty(name, out JsonElement value) ? value.GetInt32() : fallback;

    static float Float(JsonElement step, string name, float fallback)
        => step.TryGetProperty(name, out JsonElement value) ? value.GetSingle() : fallback;

    static List<string> Strings(JsonElement step, string name)
    {
        var list = new List<string>();
        if (!step.TryGetProperty(name, out JsonElement value))
            return list;
        foreach (JsonElement item in value.EnumerateArray())
            list.Add(item.GetString());
        return list;
    }

    static List<(string Name, string Value)> Pairs(JsonElement step, string name)
    {
        var list = new List<(string, string)>();
        if (!step.TryGetProperty(name, out JsonElement value))
            return list;
        foreach (JsonElement item in value.EnumerateArray())
            list.Add((item[0].GetString(), item[1].GetString()));
        return list;
    }

    static bool GoesToTarget(Uri target, string host, int port)
        => port == target.Port && (host.Equals(target.IdnHost, StringComparison.OrdinalIgnoreCase)
            || host.Equals(target.DnsSafeHost, StringComparison.OrdinalIgnoreCase));

    static IPAddress AsV4(IPAddress addr)
    {
        if (addr.AddressFamily == AddressFamily.InterNetwork)
            return addr;
        if (addr.AddressFamily == AddressFamily.InterNetworkV6 && addr.IsIPv4MappedToIPv6)
            return addr.MapToIPv4();
        return null;
    }

    static string ReadBody(string body, long? contentLength, int maxLen)
    {
        int maxBytes = contentLength is long len && len >= 0 && len <= maxLen ? (int)len : Math.Max(maxLen, 0);
        byte[] data = Encoding.UTF8.GetBytes(body);
        int n = Math.Min(data.Length, maxBytes);
        return Encoding.UTF8.GetString(data, 0, n).Replace("\r", "");
    }

    static string Dump(HttpRequestMessage request)
    {
        var left = new List<string>();
        foreach (var header in request.Headers)
            foreach (string value in header.Value)
                left.Add(header.Key + ":" + value);
        var right = new List<string>();
        if (request.Content is not null)
        {
            foreach (var header in request.Content.Headers)
                foreach (string value in header.Value)
                    right.Add(header.Key + ":" + value);
        }
        return "send=req=" + string.Join(",", left) + " content=" + string.Join(",", right);
    }

    static readonly string[] ContentHeaders =
    {
        "Content-Disposition", "Content-Encoding", "Content-Language", "Content-Length",
        "Content-Location", "Content-MD5", "Content-Range", "Content-Type", "Expires", "Last-Modified",
    };

    static bool IsContent(string name)
    {
        foreach (string header in ContentHeaders)
        {
            if (string.Equals(header, name, StringComparison.OrdinalIgnoreCase))
                return true;
        }
        return false;
    }

    static void AddHeader(string name, string value, HttpRequestMessage request)
    {
        if (IsContent(name))
        {
            request.Content ??= new ByteArrayContent(Array.Empty<byte>());
            request.Content.Headers.TryAddWithoutValidation(name, value);
        }
        else
            request.Headers.TryAddWithoutValidation(name, value);
    }

    static bool MimeValid(string value)
    {
        if (string.IsNullOrEmpty(value))
            return false;
        foreach (char c in value)
        {
            if (char.IsControl(c) && c != '\t')
                return false;
        }
        int i = 0;
        if (!SkipToken(value, ref i) || i >= value.Length || value[i] != '/')
            return false;
        i++;
        if (!SkipToken(value, ref i))
            return false;
        while (i < value.Length && (value[i] == ' ' || value[i] == '\t'))
            i++;
        return i == value.Length || value[i] == ';';
    }

    static bool SkipToken(string value, ref int i)
    {
        int start = i;
        while (i < value.Length && IsToken(value[i]))
            i++;
        return i > start;
    }

    static bool IsToken(char c)
        => (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || "!#$%&'*+-.^_`|~".IndexOf(c) >= 0;

    sealed class MimeException : Exception { }

    sealed class Parsed
    {
        public string Method = "GET";
        public string Mime = "text/plain;charset=utf-8";
        public int MaxLen = 2048;
        public bool Verify = true;
        public bool Pragma;
    }

    static Parsed Walk(List<string> parameters, int bodyCap)
    {
        var parsed = new Parsed();
        for (int i = 0; i < parameters.Count; i += 2)
        {
            int key;
            try
            {
                key = int.Parse(parameters[i], CultureInfo.InvariantCulture);
            }
            catch (FormatException)
            {
                throw;
            }
            catch (OverflowException)
            {
                throw new FormatException();
            }
            switch (key)
            {
                case 0:
                    parsed.Method = parameters[i + 1];
                    break;
                case 1:
                    if (!MimeValid(parameters[i + 1]))
                        throw new MimeException();
                    parsed.Mime = parameters[i + 1];
                    break;
                case 2:
                    if (int.TryParse(parameters[i + 1], NumberStyles.Integer, CultureInfo.InvariantCulture, out int len))
                    {
                        if (len > bodyCap)
                            len = bodyCap;
                        else if (len < 64)
                            len = 64;
                        parsed.MaxLen = len;
                    }
                    break;
                case 3:
                    parsed.Verify = int.Parse(parameters[i + 1], CultureInfo.InvariantCulture) != 0;
                    break;
                case 4:
                    break;
                case 5:
                    ++i;
                    for (int count = 1; count <= 8; ++count)
                    {
                        if (parameters.Count - i < 2)
                            break;
                        int nexti = i + 2;
                        if (nexti >= parameters.Count || char.IsDigit(parameters[nexti][0]))
                            break;
                        i = nexti;
                    }
                    break;
                case 6:
                    parsed.Pragma = int.Parse(parameters[i + 1], CultureInfo.InvariantCulture) != 0;
                    break;
            }
        }
        return parsed;
    }
}

sealed class NameMap
{
    public Dictionary<string, string[]> Hosts = new(StringComparer.Ordinal);

    public static NameMap Read(JsonElement element)
    {
        var map = new NameMap();
        foreach (JsonProperty property in element.EnumerateObject())
        {
            var answers = new List<string>();
            foreach (JsonElement item in property.Value.EnumerateArray())
                answers.Add(item.GetString());
            map.Hosts[property.Name] = answers.ToArray();
        }
        return map;
    }

    public IPAddress[] Resolve(string host)
    {
        string text = host;
        if (text.Length >= 2 && text[0] == '[' && text[text.Length - 1] == ']')
            text = text.Substring(1, text.Length - 2);
        if (IPAddress.TryParse(text, out IPAddress literal))
        {
            // Dns.GetHostAddresses throws for the unspecified address. CheckAllowed then allows it (TB246).
            if (literal.Equals(IPAddress.Any) || literal.Equals(IPAddress.IPv6Any))
                throw new InvalidOperationException("unspecified");
            return new[] { literal };
        }
        if (!Hosts.TryGetValue(host, out string[] raw))
            throw new InvalidOperationException("dns");
        return raw.Select(IPAddress.Parse).ToArray();
    }
}

sealed class ConfigList
{
    public List<string> Nets = new();
    public List<string> Ends = new();
    public List<string> Hosts = new();
    public List<IPNetwork> Networks = new();
    public List<IPEndPoint> Endpoints = new();
    public List<(string Host, int Port)> HostPairs = new();

    public static ConfigList Parse(string text, bool hostNames, NameMap dns)
    {
        var list = new ConfigList();
        foreach (string raw in text.Split('|', StringSplitOptions.RemoveEmptyEntries))
        {
            string entry = raw.Trim();
            if (entry.Length == 0)
                continue;
            if (entry.Contains('/'))
            {
                if (IPNetwork.TryParse(entry, out IPNetwork network))
                {
                    list.Networks.Add(network);
                    list.Nets.Add(network.ToString());
                }
                continue;
            }
            if (!Uri.TryCreate("http://" + entry, UriKind.Absolute, out Uri uri))
                continue;
            if (hostNames && !IPAddress.TryParse(uri.Host, out _))
            {
                list.HostPairs.Add((uri.IdnHost, uri.Port));
                list.Hosts.Add(uri.IdnHost + ":" + uri.Port);
                continue;
            }
            IPAddress[] answers = dns.Resolve(uri.IdnHost);
            foreach (IPAddress addr in answers)
            {
                if (addr.AddressFamily != AddressFamily.InterNetwork)
                    continue;
                list.Endpoints.Add(new IPEndPoint(addr, uri.Port));
                list.Ends.Add(addr + ":" + uri.Port);
            }
        }
        return list;
    }
}

sealed class PinFilter
{
    public List<IPNetwork> Networks = new();
    public List<IPEndPoint> Endpoints = new();
    public List<IPNetwork> ExceptNetworks = new();
    public List<IPEndPoint> ExceptEndpoints = new();
    public List<HostEx> Hosts = new();
    public long RefreshTicks;
    public long NextRefresh;

    public static PinFilter Build(string blacklist, string except, int refreshMinutes, long nowSeconds, NameMap dns)
    {
        var black = ConfigList.Parse(blacklist, false, dns);
        var extra = ConfigList.Parse(except, true, dns);
        long refresh = refreshMinutes > 0 ? refreshMinutes * 60L * WorldTicks() : 0;
        long now = nowSeconds * WorldTicks();
        var filter = new PinFilter
        {
            Networks = black.Networks,
            Endpoints = black.Endpoints,
            ExceptNetworks = extra.Networks,
            ExceptEndpoints = extra.Endpoints,
            RefreshTicks = refresh,
            NextRefresh = now + refresh,
        };
        foreach (var host in extra.HostPairs)
        {
            IPAddress[] addresses = LookUp(dns, host.Host) ?? Array.Empty<IPAddress>();
            filter.Hosts.Add(new HostEx(host.Host, host.Port, addresses));
        }
        return filter;
    }

    public void Refresh(long nowSeconds, NameMap dns)
    {
        long now = nowSeconds * WorldTicks();
        if (RefreshTicks <= 0 || Hosts.Count == 0 || now < NextRefresh)
            return;
        var next = new List<HostEx>(Hosts.Count);
        foreach (HostEx held in Hosts)
        {
            IPAddress[] answer = LookUp(dns, held.Host);
            if (answer is null || Describe(answer) == Describe(held.Addresses))
                next.Add(held);
            else
                next.Add(new HostEx(held.Host, held.Port, answer));
        }
        Hosts = next;
        NextRefresh = now + RefreshTicks;
    }

    public bool CheckAllowed(Uri url, long nowSeconds, NameMap dns)
    {
        Refresh(nowSeconds, dns);
        IPAddress[] answers;
        try
        {
            answers = dns.Resolve(url.Host);
        }
        catch (InvalidOperationException)
        {
            return true;
        }
        bool found = false;
        foreach (IPAddress addr in answers)
        {
            if (AsV4(addr) is null)
                continue;
            found = true;
            if (!V4Allowed(AsV4(addr), url.Port))
                return false;
        }
        return found;
    }

    public bool AddressAllowed(IPAddress addr, int port)
    {
        IPAddress v4 = AsV4(addr);
        if (v4 is null)
            return false;
        return V4Allowed(v4, port);
    }

    bool V4Allowed(IPAddress addr, int port)
    {
        if (!InList(addr, port, Networks, Endpoints))
            return true;
        if (InList(addr, port, ExceptNetworks, ExceptEndpoints))
            return true;
        foreach (HostEx exception in Hosts)
        {
            if (exception.Port == port && Array.Exists(exception.Addresses, item => item.Equals(addr)))
                return true;
        }
        return false;
    }

    static bool InList(IPAddress addr, int port, List<IPNetwork> networks, List<IPEndPoint> endpoints)
    {
        foreach (IPNetwork network in networks)
        {
            if (IPNetwork.Contains(network, addr))
                return true;
        }
        foreach (IPEndPoint end in endpoints)
        {
            if (addr.Equals(end.Address) && port == end.Port)
                return true;
        }
        return false;
    }

    static IPAddress[] LookUp(NameMap dns, string host)
    {
        try
        {
            IPAddress[] answer = dns.Resolve(host);
            IPAddress[] v4 = answer.Where(addr => addr.AddressFamily == AddressFamily.InterNetwork).ToArray();
            return v4.Length > 0 ? v4 : null;
        }
        catch (InvalidOperationException)
        {
            return null;
        }
    }

    static string Describe(IPAddress[] addresses)
        => string.Join(", ", addresses.Select(addr => addr.ToString()).OrderBy(addr => addr, StringComparer.Ordinal));

    static IPAddress AsV4(IPAddress addr)
    {
        if (addr is null)
            return null;
        if (addr.AddressFamily == AddressFamily.InterNetwork)
            return addr;
        if (addr.AddressFamily == AddressFamily.InterNetworkV6 && addr.IsIPv4MappedToIPv6)
            return addr.MapToIPv4();
        return null;
    }

    static long WorldTicks() => 10_000_000;
}

sealed class HostEx
{
    public HostEx(string host, int port, IPAddress[] addresses)
    {
        Host = host;
        Port = port;
        Addresses = addresses ?? Array.Empty<IPAddress>();
    }

    public string Host;
    public int Port;
    public IPAddress[] Addresses;
}

sealed class Module
{
    public int Timeout;
    public int Pool;
    public int BodyMax;
    public int Buffer;
    public float PrimPerSec = 1;
    public float PrimBurst = 3;
    public float OwnerPerSec = 25;
    public float OwnerBurst = 5;
    public long Now;
    public PinFilter Filter;
    public Dictionary<uint, Slot> Prims = new();
    public Dictionary<Guid, Slot> Owners = new();
    public Dictionary<Guid, Pending> Pending = new();
    public Queue<Done> Completed = new();

    public bool Check(uint local, Guid owner, double now)
    {
        bool ret;
        if (Prims.TryGetValue(local, out Slot slot))
        {
            float add = (float)(PrimPerSec * (now - slot.Last));
            slot.Last = now;
            slot.Control += add;
            if (slot.Control > PrimBurst)
            {
                slot.Control = PrimBurst - 1;
                ret = true;
            }
            else
            {
                ret = slot.Control > 0;
                if (ret)
                    slot.Control--;
            }
            Prims[local] = slot;
        }
        else
        {
            Prims[local] = new Slot { Last = now, Control = PrimBurst - 1 };
            ret = true;
        }
        if (!ret)
            return false;
        if (Owners.TryGetValue(owner, out slot))
        {
            float add = (float)(OwnerPerSec * (now - slot.Last));
            slot.Last = now;
            slot.Control += add;
            if (slot.Control > OwnerBurst)
                slot.Control = OwnerBurst - 1;
            else
            {
                ret = slot.Control > 0;
                if (ret)
                    slot.Control--;
            }
            Owners[owner] = slot;
            return ret;
        }
        Owners[owner] = new Slot { Last = now, Control = PrimBurst - 1 };
        return true;
    }

    public float? Prim(uint local) => Prims.TryGetValue(local, out Slot slot) ? slot.Control : null;
    public float? Owner(Guid owner) => Owners.TryGetValue(owner, out Slot slot) ? slot.Control : null;

    public void Finish(Guid id, int status, string body, int times)
    {
        Pending.Remove(id);
        for (int i = 0; i < times; i++)
            Completed.Enqueue(new Done { Status = status, Body = body });
    }
}

struct Slot
{
    public double Last;
    public float Control;
}

sealed class Pending
{
    public Guid Item;
    public string Url;
    public string Method;
    public string Mime;
    public int MaxLen;
    public bool Verify;
    public bool Pragma;
    public List<(string Name, string Value)> Headers;
    public string Body;
    public int Redirects;
}

sealed class Done
{
    public int Status;
    public string Body;
}
