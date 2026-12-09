// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Collections;
using System.Net;
using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Xml;
using Nwc.XmlRpc;
using OpenMetaverse;
using OpenSim.Server.Handlers.Login;
using OpenSim.Services.Interfaces;
using OpenSim.Services.LLLoginService;

/// <summary>
/// XML-RPC login bodies from the pinned C#. The bot's request
/// (<c>request.xml</c>, written by the ferroan-bot tests) is read with
/// <c>XmlRpcRequestDeserializer</c> and passed to the real
/// <c>LLLoginHandlers.HandleXMLRPCLogin</c>, as <c>BaseHttpServer</c> does;
/// <c>request.json</c> records what the handler handed the login service.
/// Replies are serialized as <c>BaseHttpServer</c> serializes them: a
/// default <c>LLLoginResponse</c> with fixed identities, the handler's own
/// refusal, and a handler fault.
/// </summary>
static class Program
{
    static int Main(string[] args)
    {
        var writing = false;
        var revision = "";
        var fixtures = "";
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] == "generate")
                writing = true;
            else if (args[i] == "verify")
                writing = false;
            else if (args[i] == "--revision" && i + 1 < args.Length)
                revision = args[++i];
            else if (!args[i].StartsWith("--"))
                fixtures = args[i];
        }
        if (fixtures.Length == 0 || revision.Length == 0)
        {
            Console.Error.WriteLine("usage: LoginOracle generate|verify <dir> --revision <sha>");
            return 2;
        }

        var requestPath = Path.Combine(fixtures, "request.xml");
        if (!File.Exists(requestPath))
        {
            Console.Error.WriteLine("login: missing request.xml (cargo test -p ferroan-bot writes it with FERROAN_BLESS_LOGIN=1)");
            return 1;
        }
        var service = new RecordingLoginService();
        var refused = Handle(File.ReadAllBytes(requestPath), service);
        if (service.Calls != 1)
        {
            Console.Error.WriteLine("login: the handler did not call the login service once");
            return 1;
        }

        var outputs = new SortedDictionary<string, byte[]>(StringComparer.Ordinal)
        {
            ["request.json"] = Encoding.UTF8.GetBytes(service.Json(revision) + "\n"),
            ["reply-refused.xml"] = refused,
            ["reply-success.xml"] = Serialize(Success()),
            ["reply-fault.xml"] = Serialize(Fault()),
        };
        var failed = false;
        foreach (var (name, bytes) in outputs)
        {
            var path = Path.Combine(fixtures, name);
            if (writing)
            {
                File.WriteAllBytes(path, bytes);
                Console.WriteLine($"login: wrote {path}");
            }
            else if (!File.Exists(path) || !File.ReadAllBytes(path).AsSpan().SequenceEqual(bytes))
            {
                Console.Error.WriteLine($"login: {name} does not match the pinned C#");
                failed = true;
            }
        }
        return failed ? 1 : 0;
    }

    /// <summary>BaseHttpServer.HandleXmlRpcRequests for one login call.</summary>
    static byte[] Handle(byte[] body, RecordingLoginService service)
    {
        XmlRpcRequest request;
        using (var reader = new StreamReader(new MemoryStream(body), Encoding.UTF8))
            request = (XmlRpcRequest)new XmlRpcRequestDeserializer().Deserialize(reader);
        if (request.MethodName != "login_to_simulator")
            throw new InvalidOperationException("method " + request.MethodName);
        service.Capture((Hashtable)request.Params[0]);
        var caller = new IPEndPoint(IPAddress.Parse("192.0.2.10"), 50000);
        request.Params.Add(caller); // Param[1]
        request.Params.Add(new Uri("http://192.0.2.1:9000/")); // Param[2]
        request.Params.Add(null); // Param[3]: no X-Forwarded-For
        var handlers = new LLLoginHandlers(service, false);
        return Serialize(handlers.HandleXMLRPCLogin(request, caller));
    }

    /// <summary>A default LLLoginResponse with the identities a test login would carry.</summary>
    static XmlRpcResponse Success()
    {
        var reply = new LLLoginResponse
        {
            AgentID = new UUID("00000000-0000-4000-8000-000000000001"),
            SessionID = new UUID("00000000-0000-4000-8000-000000000002"),
            SecureSessionID = new UUID("00000000-0000-4000-8000-000000000003"),
            CircuitCode = 1966080123,
            Firstname = "Fixture",
            Lastname = "Resident",
            SimAddress = "127.0.0.1",
            SimPort = 9001,
            SimHttpPort = 9000,
            RegionX = 256000,
            RegionY = 256256,
            SeedCapability = "http://127.0.0.1:9000/CAPS/00000000000040008000000000000006/",
            StartLocation = "last",
        };
        typeof(LLLoginResponse).GetProperty("RegionSizeX").SetValue(reply, 512);
        typeof(LLLoginResponse).GetProperty("RegionSizeY").SetValue(reply, 256);
        var root = new Hashtable { ["folder_id"] = "00000000-0000-4000-8000-000000000010" };
        reply.InventoryRoot = new ArrayList { root };
        reply.InventorySkeleton = new ArrayList
        {
            new Hashtable
            {
                ["folder_id"] = "00000000-0000-4000-8000-000000000010",
                ["parent_id"] = UUID.Zero.ToString(),
                ["name"] = "My Inventory",
                ["type_default"] = 8,
                ["version"] = 3,
            },
        };
        var table = reply.ToHashtable();
        // The one wall-clock value in the reply.
        table["seconds_since_epoch"] = 1796000000;
        return new XmlRpcResponse { Value = Ordered(table) };
    }

    /// <summary>BaseHttpServer's reply when a registered method throws.</summary>
    static XmlRpcResponse Fault()
    {
        var response = new XmlRpcResponse();
        response.SetFault(-32603, "Requested method [login_to_simulator] from 192.0.2.10 threw exception: fixture");
        return response;
    }

    /// <summary>Serialize as BaseHttpServer does: UTF-8 without a BOM, no formatting.</summary>
    static byte[] Serialize(XmlRpcResponse response)
    {
        if (response.Value is Hashtable table && table is not OrderedTable)
            response.Value = Ordered(table);
        using var outs = new MemoryStream(64 * 1024);
        using (var writer = new XmlTextWriter(outs, new UTF8Encoding(false)))
        {
            writer.Formatting = Formatting.None;
            new XmlRpcResponseSerializer().Serialize(writer, response);
            writer.Flush();
        }
        return outs.ToArray();
    }

    /// <summary>
    /// The same contents with members in ordinal key order. A Hashtable of
    /// strings enumerates in a per-process order (string hashes are
    /// randomized), and the serializer writes members in that order.
    /// </summary>
    static object Ordered(object value)
    {
        switch (value)
        {
            case Hashtable table:
                var ordered = new OrderedTable();
                foreach (DictionaryEntry entry in table)
                    ordered[entry.Key] = Ordered(entry.Value);
                return ordered;
            case ArrayList list:
                var copy = new ArrayList();
                foreach (var item in list)
                    copy.Add(Ordered(item));
                return copy;
            default:
                return value;
        }
    }
}

/// <summary>A Hashtable that enumerates its keys in ordinal order.</summary>
sealed class OrderedTable : Hashtable
{
    List<DictionaryEntry> Entries()
    {
        var entries = new List<DictionaryEntry>();
        var keys = new List<string>();
        foreach (var key in base.Keys)
            keys.Add((string)key);
        keys.Sort(StringComparer.Ordinal);
        foreach (var key in keys)
            entries.Add(new DictionaryEntry(key, base[key]));
        return entries;
    }

    public override ICollection Keys => Entries().Select(entry => entry.Key).ToList();

    public override ICollection Values => Entries().Select(entry => entry.Value).ToList();

    public override IDictionaryEnumerator GetEnumerator() => new Enumerator(Entries());

    sealed class Enumerator : IDictionaryEnumerator
    {
        readonly List<DictionaryEntry> m_entries;
        int m_index = -1;

        public Enumerator(List<DictionaryEntry> entries) => m_entries = entries;
        public DictionaryEntry Entry => m_entries[m_index];
        public object Key => Entry.Key;
        public object Value => Entry.Value;
        public object Current => Entry;
        public bool MoveNext() => ++m_index < m_entries.Count;
        public void Reset() => m_index = -1;
    }
}

/// <summary>Records what HandleXMLRPCLogin passes to the login service.</summary>
sealed class RecordingLoginService : ILoginService
{
    public int Calls;
    readonly SortedDictionary<string, string> m_args = new(StringComparer.Ordinal);
    Hashtable m_request;

    public LoginResponse Login(string firstName, string lastName, string passwd, string startLocation, UUID scopeID,
        string clientVersion, string channel, string mac, string id0, IPEndPoint clientIP)
    {
        Calls++;
        m_args["firstName"] = firstName;
        m_args["lastName"] = lastName;
        m_args["passwd"] = passwd;
        m_args["startLocation"] = startLocation;
        m_args["scopeID"] = scopeID.ToString();
        m_args["clientVersion"] = clientVersion;
        m_args["channel"] = channel;
        m_args["mac"] = mac;
        m_args["id0"] = id0;
        return LLFailedLoginResponse.UserProblem;
    }

    public Hashtable SetLevel(string firstName, string lastName, string passwd, int level, IPEndPoint clientIP)
        => throw new NotSupportedException();

    public void Capture(Hashtable request) => m_request = request;

    /// <summary>The CLR type the deserializer produced, and the value as text.</summary>
    static void WriteValue(Utf8JsonWriter json, object value)
    {
        json.WriteStartObject();
        json.WriteString("type", value?.GetType().FullName ?? "null");
        if (value is ArrayList list)
        {
            json.WriteStartArray("items");
            foreach (var item in list)
                WriteValue(json, item);
            json.WriteEndArray();
        }
        else if (value is Hashtable)
        {
            throw new NotSupportedException("nested struct in the login request");
        }
        else
        {
            json.WriteString("value", Convert.ToString(value, System.Globalization.CultureInfo.InvariantCulture));
        }
        json.WriteEndObject();
    }

    public string Json(string revision)
    {
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteStartObject("login_service_args");
            foreach (var (key, value) in m_args)
                json.WriteString(key, value);
            json.WriteEndObject();
            json.WriteStartObject("members");
            var keys = new List<string>();
            foreach (var key in m_request.Keys)
                keys.Add((string)key);
            keys.Sort(StringComparer.Ordinal);
            foreach (var key in keys)
            {
                json.WritePropertyName(key);
                WriteValue(json, m_request[key]);
            }
            json.WriteEndObject();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }
}
