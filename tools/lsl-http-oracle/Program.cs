// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Collections.Specialized;
using System.Globalization;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Web;

if (args.Length < 3)
{
    Console.Error.WriteLine("usage: LslHttpOracle cases.json digest.json literals.json");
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
        line = World.Run(item, culture);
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
    ["html"] = "System.Web.HttpUtility",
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
    const int PollMs = 25000;

    sealed class UrlData
    {
        public Guid Host;
        public Guid Group;
        public Guid Item;
        public string Url;
        public Guid Code;
        public bool Ssl;
        public bool Scene;
        public bool AllowXss;
        public Dictionary<Guid, RequestData> Requests = new();
    }

    sealed class RequestData
    {
        public List<(string Name, string Value)> Headers = new();
        public int ResponseCode;
        public string ResponseBody = "";
        public string ResponseType = "text/plain";
        public bool RequestDone;
        public int Start;
        public bool ResponseSent;
    }

    sealed class Module
    {
        public bool Enabled;
        public string Error = "";
        public string Host = "";
        public uint HttpPort;
        public uint HttpsPort;
        public int Total;
        public string Shard = "";
        public string Agent = "";
        public Dictionary<string, UrlData> Urls = new();
        public Dictionary<Guid, string> Requests = new();
        public Dictionary<Guid, int> Counts = new();
    }

    public static string Run(JsonElement item, CultureInfo culture)
    {
        Module module = null;
        var parts = new List<string>();
        foreach (JsonElement step in item.GetProperty("steps").EnumerateArray())
        {
            string op = step.GetProperty("op").GetString();
            parts.Add(op switch
            {
                "module" => Open(ref module, step),
                "request" => Grant(module, step, false),
                "secure" => Grant(module, step, true),
                "release" => Release(module, step),
                "inbound" => Inbound(module, step),
                "content" => Content(module, step),
                "respond" => Respond(module, step),
                "header" => Header(module, step),
                "has" => Has(module, step) ? "has=yes" : "has=no",
                "none" => None(module, step),
                "events" => Events(module, step, culture),
                "drop" => Drop(module, step) ? "drop=yes" : "drop=no",
                "free" => "free=" + module.Free(),
                "count" => "count=" + module.Count(G(step, "group")),
                "script" => "script=" + module.Script(G(step, "item")),
                "object" => "object=" + module.Object(G(step, "host")),
                "fixed" => Fixed(step, culture),
                "encode" => Encode(step),
                _ => throw new InvalidOperationException(op),
            });
        }
        return item.GetProperty("id").GetString() + " | " + string.Join(" | ", parts);
    }

    static string Open(ref Module module, JsonElement step)
    {
        module = new Module
        {
            Enabled = step.GetProperty("enabled").GetBoolean(),
            Error = Text(step, "error"),
            Host = Text(step, "host"),
            HttpPort = (uint)step.GetProperty("http").GetInt32(),
            HttpsPort = (uint)step.GetProperty("https").GetInt32(),
            Total = step.GetProperty("total").GetInt32(),
            Shard = Text(step, "shard"),
            Agent = Text(step, "agent"),
        };
        return ModuleLine(module);
    }

    static string ModuleLine(Module module)
    {
        return "module=" + (module.Enabled ? "on" : "off")
            + " host=" + Esc(module.Host)
            + " http=" + module.HttpPort
            + " https=" + module.HttpsPort
            + " total=" + module.Total
            + " shard=" + Esc(module.Shard)
            + " agent=" + Esc(module.Agent)
            + " error=" + Esc(module.Error);
    }

    static string Grant(Module module, JsonElement step, bool secure)
    {
        Guid code = G(step, "code");
        Guid item = G(step, "item");
        if (!module.Enabled)
            return Denied(secure, code, item, module.Free(), module.Error);
        if (secure && module.HttpsPort == 0)
            return Denied(secure, code, item, module.Free(), "");
        if (module.Urls.Count >= module.Total)
            return Denied(secure, code, item, module.Free(), "Too many URLs already open");
        string scheme = secure ? "https" : "http";
        uint port = secure ? module.HttpsPort : module.HttpPort;
        string prefix = secure ? "/lslhttps/" : "/lslhttp/";
        string url = scheme + "://" + module.Host + ":" + port + prefix + code.ToString();
        bool xss = Allow(step);
        var data = new UrlData
        {
            Host = G(step, "host"),
            Group = G(step, "group"),
            Item = item,
            Url = url,
            Code = code,
            Ssl = secure,
            Scene = !step.TryGetProperty("scene", out JsonElement scene) || scene.ValueKind != JsonValueKind.False,
            AllowXss = xss,
        };
        module.Bump(data.Group, 1);
        module.Urls[url] = data;
        string word = secure ? "secure" : "request";
        return word + "=" + code.ToString()
            + " item=" + item.ToString()
            + " result=granted free=" + module.Free()
            + " xss=" + (xss ? "yes" : "no")
            + " handler=" + prefix + code.ToString()
            + " url=" + Esc(url + "/");
    }

    static string Denied(bool secure, Guid code, Guid item, int free, string reason)
    {
        string word = secure ? "secure" : "request";
        return word + "=" + code.ToString()
            + " item=" + item.ToString()
            + " result=denied free=" + free
            + " reason=" + Esc(reason);
    }

    static bool Allow(JsonElement step)
    {
        if (!step.TryGetProperty("xss", out JsonElement xss))
            return false;
        return xss.ValueKind != JsonValueKind.Null;
    }

    static string Release(Module module, JsonElement step)
    {
        string url = step.GetProperty("url").GetString() ?? "";
        string key = url.TrimEnd('/');
        if (!module.Urls.ContainsKey(key))
            return "release=no free=" + module.Free() + " handler=-";
        string handler = module.Detach(key);
        return "release=yes free=" + module.Free() + " handler=" + handler;
    }

    static string Inbound(Module module, JsonElement step)
    {
        string rawUrl = step.GetProperty("url").GetString();
        var uri = new Uri(rawUrl);
        string path = uri.AbsolutePath;
        if (path.Length < 45)
            return "inbound=400 raw=" + Esc(path);
        if (path.Contains("lslhttps", StringComparison.Ordinal) && module.HttpsPort == 0)
            return "inbound=400 fault=https stored=no raw=" + Esc(path);
        int pos = path.IndexOf('/', 45);
        string uriTmp = pos >= 45 ? path.Substring(0, pos) : path;
        string pathInfo = pos >= 45 ? path.Substring(pos) : "";
        bool secure = path.Contains("lslhttps", StringComparison.Ordinal);
        string key = secure
            ? "https://" + module.Host + ":" + module.HttpsPort + uriTmp
            : "http://" + module.Host + ":" + module.HttpPort + uriTmp;
        if (!module.Urls.TryGetValue(key, out UrlData url))
            return "inbound=404 raw=" + Esc(path) + " key=" + Esc(key);
        Guid request = G(step, "id");
        var headers = CopyHeaders(step);
        string query = QueryText(uri.Query);
        string ip = IPAddress.Parse(Text(step, "remote")).ToString();
        SetHeader(headers, "x-query-string", query);
        SetHeader(headers, "x-remote-ip", ip);
        SetHeader(headers, "x-path-info", pathInfo);
        SetHeader(headers, "x-script-url", url.Url);
        if (module.Requests.ContainsKey(request))
            return "inbound=400 fault=duplicate stored=yes raw=" + Esc(path);
        var data = new RequestData { Headers = headers, Start = step.GetProperty("tick").GetInt32() };
        url.Requests[request] = data;
        module.Requests[request] = key;
        if (step.TryGetProperty("fault", out JsonElement fault) && fault.GetString() == "length")
            return "inbound=400 fault=length stored=yes raw=" + Esc(path);
        string body = Body(step);
        return "inbound=ok raw=" + Esc(path)
            + " info=" + Esc(pathInfo)
            + " key=" + Esc(key)
            + " method=" + Esc(Text(step, "method"))
            + " body=" + Esc(body)
            + " query=" + Esc(query)
            + " ip=" + Esc(ip)
            + " script=" + Esc(url.Url)
            + " hdr=" + Hdr(headers)
            + " item=" + url.Item.ToString()
            + " posted=" + request.ToString();
    }

    static string Content(Module module, JsonElement step)
    {
        Guid request = G(step, "id");
        if (!module.Requests.TryGetValue(request, out string key) || !module.Urls.TryGetValue(key, out UrlData url))
            return "content=missing";
        if (!url.Requests.TryGetValue(request, out RequestData data))
            return "content=missing";
        string type = Text(step, "type");
        data.ResponseType = type;
        return "content=set type=" + Esc(type);
    }

    static string Respond(Module module, JsonElement step)
    {
        Guid request = G(step, "id");
        if (!module.Requests.TryGetValue(request, out string key) || !module.Urls.TryGetValue(key, out UrlData url))
            return "respond=missing";
        if (!url.Requests.TryGetValue(request, out RequestData data))
            return "respond=ignored";
        if (data.ResponseSent)
            return "respond=ignored";
        string body = Text(step, "body");
        string response = body;
        if (data.ResponseType == "text/plain")
        {
            foreach (var header in data.Headers)
            {
                if (header.Name == "user-agent" && header.Value != null
                    && header.Value.Contains("MSIE", StringComparison.InvariantCultureIgnoreCase))
                {
                    response = "<html>" + HttpUtility.HtmlEncode(body) + "</html>";
                    break;
                }
            }
        }
        data.ResponseCode = step.GetProperty("status").GetInt32();
        data.ResponseBody = response;
        data.RequestDone = true;
        data.ResponseSent = true;
        return "respond=sent body=" + Esc(response);
    }

    static string Header(Module module, JsonElement step)
    {
        Guid request = G(step, "id");
        string lookup = Text(step, "name").ToLowerInvariant();
        if (!module.Requests.TryGetValue(request, out string key) || !module.Urls.TryGetValue(key, out UrlData url))
            return "httpheader= found=no";
        if (!url.Requests.TryGetValue(request, out RequestData data))
            return "httpheader= found=no";
        foreach (var header in data.Headers)
        {
            if (header.Name == lookup)
                return "httpheader=" + Esc(header.Value) + " found=yes";
        }
        return "httpheader= found=no";
    }

    static bool Has(Module module, JsonElement step)
    {
        if (!TryRequest(module, G(step, "id"), out RequestData data))
            return false;
        int now = step.GetProperty("tick").GetInt32();
        if (unchecked(now - data.Start) > PollMs)
            return true;
        return data.RequestDone;
    }

    static string None(Module module, JsonElement step)
    {
        Guid request = G(step, "id");
        if (!TryRequest(module, request, out RequestData data))
            return "none=empty";
        int now = step.GetProperty("tick").GetInt32();
        if (unchecked(now - data.Start) < PollMs)
            return "none=empty";
        module.Drop(request);
        return "none=timeout";
    }

    static string Events(Module module, JsonElement step, CultureInfo culture)
    {
        Guid request = G(step, "id");
        if (!TryRequest(module, request, out RequestData data))
            return "events=empty";
        int now = step.GetProperty("tick").GetInt32();
        bool timedOut = unchecked(now - data.Start) > PollMs;
        if (!data.RequestDone && !timedOut)
            return "events=empty";
        bool done = data.RequestDone;
        int code = data.ResponseCode;
        string body = data.ResponseBody;
        string type = data.ResponseType;
        string key = module.Requests[request];
        UrlData url = module.Urls[key];
        bool ssl = url.Ssl;
        bool scene = url.Scene;
        bool xss = url.AllowXss;
        module.Drop(request);
        if (timedOut || !done)
            return "events=timeout";
        var headers = new List<(string Name, string Value)>();
        if (scene && step.TryGetProperty("part", out JsonElement part) && part.ValueKind == JsonValueKind.Object)
        {
            float[] pos = Floats(part.GetProperty("pos"), culture);
            float[] vel = Floats(part.GetProperty("vel"), culture);
            float[] rot = Floats(part.GetProperty("rot"), culture);
            headers.Add(("X-SecondLife-Object-Name", part.GetProperty("name").GetString()));
            headers.Add(("X-SecondLife-Object-Key", G(part, "id").ToString()));
            headers.Add(("X-SecondLife-Region", string.Format(culture, "{0} ({1}, {2})",
                part.GetProperty("region").GetString(), part.GetProperty("x").GetUInt32(), part.GetProperty("y").GetUInt32())));
            headers.Add(("X-SecondLife-Local-Position", string.Format(culture, "({0:0.000000}, {1:0.000000}, {2:0.000000})", pos[0], pos[1], pos[2])));
            headers.Add(("X-SecondLife-Local-Velocity", string.Format(culture, "({0:0.000000}, {1:0.000000}, {2:0.000000})", vel[0], vel[1], vel[2])));
            headers.Add(("X-SecondLife-Local-Rotation", string.Format(culture, "({0:0.000000}, {1:0.000000}, {2:0.000000}, {3:0.000000})", rot[0], rot[1], rot[2], rot[3])));
            headers.Add(("X-SecondLife-Owner-Key", G(part, "owner").ToString()));
        }
        if (!string.IsNullOrWhiteSpace(module.Shard))
            headers.Add(("X-SecondLife-Shard", module.Shard));
        if (!string.IsNullOrWhiteSpace(module.Agent))
            headers.Add(("User-Agent", module.Agent));
        if (ssl)
            headers.Add(("Accept-CH", "UA"));
        return "events=code=" + code
            + " body=" + Esc(body)
            + " type=" + Esc(type)
            + " keep=no origin=" + (xss ? "*" : "-")
            + " hdr=" + Hdr(headers);
    }

    static bool Drop(Module module, JsonElement step)
    {
        return module.Drop(G(step, "id"));
    }

    static string Fixed(JsonElement step, CultureInfo culture)
    {
        var texts = new List<string>();
        foreach (JsonElement bits in step.GetProperty("bits").EnumerateArray())
        {
            uint pattern = Convert.ToUInt32(bits.GetString(), 16);
            float value = BitConverter.UInt32BitsToSingle(pattern);
            texts.Add(string.Format(culture, "{0:0.000000}", value));
        }
        return "fixed=" + string.Join(",", texts);
    }

    static string Encode(JsonElement step)
    {
        string text = step.GetProperty("text").GetString() ?? "";
        string http = HttpUtility.HtmlEncode(text) ?? "";
        string web = WebUtility.HtmlEncode(text) ?? "";
        if (!string.Equals(http, web, StringComparison.Ordinal))
            Console.Error.WriteLine("html differs");
        return "encode=" + Esc(http);
    }

    static bool TryRequest(Module module, Guid request, out RequestData data)
    {
        data = null;
        if (!module.Requests.TryGetValue(request, out string key))
            return false;
        if (!module.Urls.TryGetValue(key, out UrlData url))
            return false;
        return url.Requests.TryGetValue(request, out data);
    }

    static int Free(this Module module)
    {
        return unchecked(module.Total - module.Urls.Count);
    }

    static int Count(this Module module, Guid group)
    {
        if (!module.Enabled)
            return 0;
        module.Counts.TryGetValue(group, out int count);
        return count;
    }

    static int Script(this Module module, Guid item)
    {
        var keys = new List<string>();
        foreach (var pair in module.Urls)
        {
            if (pair.Value.Item == item)
                keys.Add(pair.Key);
        }
        foreach (string key in keys)
            module.Detach(key);
        return module.Urls.Count;
    }

    static int Object(this Module module, Guid host)
    {
        var keys = new List<string>();
        foreach (var pair in module.Urls)
        {
            if (pair.Value.Host == host)
                keys.Add(pair.Key);
        }
        foreach (string key in keys)
            module.Detach(key);
        return module.Urls.Count;
    }

    static string Detach(this Module module, string key)
    {
        UrlData url = module.Urls[key];
        string handler = (url.Ssl ? "/lslhttps/" : "/lslhttp/") + url.Code.ToString();
        foreach (Guid id in url.Requests.Keys)
            module.Requests.Remove(id);
        module.Bump(url.Group, -1);
        module.Urls.Remove(key);
        return handler;
    }

    static bool Drop(this Module module, Guid request)
    {
        if (!module.Requests.TryGetValue(request, out string key))
            return false;
        module.Requests.Remove(request);
        if (module.Urls.TryGetValue(key, out UrlData url))
            url.Requests.Remove(request);
        return true;
    }

    static void Bump(this Module module, Guid group, int delta)
    {
        module.Counts.TryGetValue(group, out int count);
        count = unchecked(count + delta);
        if (count <= 0)
            module.Counts.Remove(group);
        else
            module.Counts[group] = count;
    }

    static List<(string Name, string Value)> CopyHeaders(JsonElement step)
    {
        var nvc = new NameValueCollection();
        if (step.TryGetProperty("headers", out JsonElement headers))
        {
            foreach (JsonElement pair in headers.EnumerateArray())
                nvc.Add(pair[0].GetString(), pair[1].GetString());
        }
        var list = new List<(string Name, string Value)>();
        for (int i = 0; i < nvc.Count; i++)
        {
            string name = nvc.GetKey(i);
            if (!string.IsNullOrEmpty(name))
                list.Add((name, nvc[i] ?? ""));
        }
        return list;
    }

    static void SetHeader(List<(string Name, string Value)> headers, string name, string value)
    {
        for (int i = 0; i < headers.Count; i++)
        {
            if (headers[i].Name == name)
            {
                headers[i] = (name, value);
                return;
            }
        }
        headers.Add((name, value));
    }

    static string QueryText(string query)
    {
        if (string.IsNullOrEmpty(query))
            return "";
        NameValueCollection nvc = HttpUtility.ParseQueryString(query);
        if (nvc.Count == 0)
            return "";
        var sb = new StringBuilder();
        for (int i = 0; i < nvc.Count; i++)
        {
            string key = nvc.GetKey(i);
            if (string.IsNullOrEmpty(key))
                sb.AppendFormat("{0}&", nvc[i]);
            else
                sb.AppendFormat("{0}={1}&", key, nvc[i]);
        }
        if (sb.Length > 1)
            sb.Remove(sb.Length - 1, 1);
        return sb.ToString();
    }

    static string Body(JsonElement step)
    {
        if (step.TryGetProperty("bytes", out JsonElement bytes))
        {
            var raw = new byte[bytes.GetArrayLength()];
            int index = 0;
            foreach (JsonElement item in bytes.EnumerateArray())
                raw[index++] = (byte)item.GetInt32();
            return Encoding.UTF8.GetString(raw);
        }
        return Text(step, "body");
    }

    static float[] Floats(JsonElement array, CultureInfo culture)
    {
        var values = new List<float>();
        foreach (JsonElement item in array.EnumerateArray())
            values.Add(float.Parse(item.GetString(), culture));
        return values.ToArray();
    }

    static string Hdr(List<(string Name, string Value)> headers)
    {
        return string.Join(";", headers.Select(header => Esc(header.Name) + "=" + Esc(header.Value)));
    }

    static string Text(JsonElement step, string name)
    {
        if (!step.TryGetProperty(name, out JsonElement value) || value.ValueKind == JsonValueKind.Null)
            return "";
        return value.GetString() ?? "";
    }

    static Guid G(JsonElement step, string name)
    {
        return new Guid(step.GetProperty(name).GetString());
    }

    static string Esc(string text)
    {
        if (text == null)
            return "";
        return text.Replace("\\", "\\\\").Replace("\n", "\\n").Replace("\r", "\\r").Replace("|", "\\|").Replace(";", "\\;");
    }
}
