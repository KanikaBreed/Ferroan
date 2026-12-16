// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Collections;
using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using System.Xml;
using Microsoft.Extensions.Logging;
using Microsoft.Extensions.Logging.Abstractions;
using Nini.Config;
using Nwc.XmlRpc;
using OpenMetaverse;
using OpenSim.ApplicationPlugins.RemoteController;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.CoreModules.World.Land;
using OpenSim.Region.Framework.Scenes;

/// <summary>
/// The remote-admin listener and auth fixtures for P5.74 (Q688), recorded from
/// the pinned C# and not from any Ferroan code.
///
/// Four recordings, all from the pin's checkout: the compiled assemblies from
/// the root the <c>FerroanRef</c> property names, the source readings from the
/// root the environment names, which <c>Main</c> verifies is a clean checkout
/// at the revision the fixtures record before any reading is lifted:
///
/// <c>auth.json</c> runs the plugin's own <c>InvokeXmlRpcMethod</c>
/// (<c>RemoteAdminPlugin.cs</c> 215-242), which is the only place the password
/// and the address list are tested (<c>FailIfRemoteAdminNotAllowed</c> 244-259,
/// <c>CheckStringParameters</c> 2431-2446). The plugin is never constructed:
/// its constructor needs a whole <c>IOpenSimBase</c>, and none of the three
/// methods reads one. Each case gets an uninitialised instance, the two private
/// fields the checks read, and the pinned reply serialized exactly as
/// <c>BaseHttpServer.HandleXmlRpcRequests</c> serializes it (1272-1283).
///
/// <c>http.json</c> starts the pinned <c>BaseHttpServer</c> on a loopback port,
/// registers a handler through <c>AddXmlRPCHandler</c> and posts real requests
/// to it, so the dispatch, the faults, the status codes, the content type and
/// the connection policy come from the pinned server and not from a reading of
/// it.
///
/// <c>methods.json</c> is the two-way cross-read of the registered name table:
/// the names are lifted out of the pinned <c>RemoteAdminPlugin.cs</c> source in
/// the order the plugin adds them, because the table is a local of
/// <c>Initialise</c> and cannot be read from a running instance.
///
/// <c>ini.json</c> reads the shipped <c>RegionServerDefaults.ini</c> with the
/// pin's own Nini, and probes Nini's <c>GetBoolean</c>, <c>GetInt</c> and
/// <c>GetString</c> so the config reader Ferroan writes is checked against the
/// reader the pin uses rather than against a guess. It also records the address
/// list <c>Initialise</c> builds at 102-115 from those <c>GetString</c> values,
/// through the pin's own <c>Util.SplitCommaArray</c>.
///
/// A reply's struct members are written in ordinal key order. A <c>Hashtable</c>
/// of strings enumerates in a per-process order because .NET randomises string
/// hashes, so the pin's own member order is not reproducible between runs;
/// <see cref="Ordered"/> makes the order the fixture records, as
/// <c>tools/login-oracle</c> does for the same reason. Ferroan writes ordinal
/// order to match.
/// </summary>
static class Program
{
    /// <summary>The method names the fixture registers, in the plugin's order.</summary>
    const string FixtureMethod = "admin_broadcast";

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
            Console.Error.WriteLine("usage: RemoteAdminOracle generate|verify <dir> --revision <sha>");
            return 2;
        }
        if (!Directory.Exists(fixtures))
            Directory.CreateDirectory(fixtures);

        var root = ReferenceRoot();
        if (root.Length == 0)
        {
            Console.Error.WriteLine("remote-admin: pass the checkout root as FERROAN_REMOTE_ADMIN_REF");
            return 2;
        }

        // One revision for both halves of the fixture. The build compiles the
        // pin from the root the FerroanRef property names — the xtask passes
        // the scratch clone it prepared — while the name table and the shipped
        // ini below are lifted from the root the environment names. The two
        // need not be the same directory, but they must be at the same
        // revision, or a fixture would carry one revision's readings under
        // another revision's name with nothing to show it; this check is what
        // makes that mismatch impossible to record silently (Q688's
        // self-review, the root-resolution family ObjectSayOracle already
        // closed).
        var checkout = Path.Combine(root, "OpenSim-Tranquillity");
        var head = Git(checkout, "rev-parse", "HEAD");
        if (head is null)
        {
            Console.Error.WriteLine($"remote-admin: {checkout} is not a readable git checkout");
            return 1;
        }
        if (!string.Equals(head, revision, StringComparison.Ordinal))
        {
            Console.Error.WriteLine(
                $"remote-admin: {checkout} is at {head}, the fixtures record {revision} — point FERROAN_REMOTE_ADMIN_REF or FERROAN_REF at the pin the build used");
            return 1;
        }
        var status = Git(checkout, "status", "--porcelain");
        if (status is not null && status.Length != 0)
        {
            Console.Error.WriteLine(
                $"remote-admin: {checkout} is dirty, and the name table and the ini reading come from its files as they are");
            return 1;
        }

        var outputs = new SortedDictionary<string, byte[]>(StringComparer.Ordinal)
        {
            ["auth.json"] = Json(AuthCases(revision)),
            ["http.json"] = Json(HttpCases(revision)),
            ["methods.json"] = Json(MethodCases(root, revision)),
            ["ini.json"] = Json(InICases(root, revision)),
            ["reset-land.json"] = Json(ResetLandCases(revision)),
        };
        var failed = false;
        foreach (var (name, bytes) in outputs)
        {
            var path = Path.Combine(fixtures, name);
            if (writing)
            {
                File.WriteAllBytes(path, bytes);
                Console.WriteLine($"remote-admin: wrote {path}");
            }
            else if (!File.Exists(path) || !File.ReadAllBytes(path).AsSpan().SequenceEqual(bytes))
            {
                Console.Error.WriteLine($"remote-admin: {name} does not match the pinned C#");
                failed = true;
            }
        }
        return failed ? 1 : 0;
    }

    /// <summary>
    /// Where the pinned checkout is for the source readings: the environment
    /// variable, first <c>FERROAN_REMOTE_ADMIN_REF</c> then <c>FERROAN_REF</c>,
    /// naming a directory that holds <c>OpenSim-Tranquillity</c>. The build's
    /// root is the <c>FerroanRef</c> property, which the xtask sets to the
    /// scratch clone it prepared; <c>Main</c> requires the two roots to be at
    /// the same revision before any reading is recorded.
    /// </summary>
    static string ReferenceRoot()
    {
        foreach (var name in new[] { "FERROAN_REMOTE_ADMIN_REF", "FERROAN_REF" })
        {
            var value = Environment.GetEnvironmentVariable(name);
            if (!string.IsNullOrEmpty(value) && Directory.Exists(Path.Combine(value, "OpenSim-Tranquillity")))
                return Path.GetFullPath(value);
        }
        return "";
    }

    /// <summary>
    /// Runs git in the checkout and returns its trimmed stdout, or null when
    /// git failed — the failure's stderr reaches the console. The shape is
    /// <c>tools/event-queue-oracle</c>'s helper minus its exit: the caller
    /// decides the message and the code.
    /// </summary>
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
            return null;
        }
        return output;
    }

    static byte[] Json(JsonNode node) => Encoding.UTF8.GetBytes(node.ToJsonString(new System.Text.Json.JsonSerializerOptions { WriteIndented = true }) + "\n");

    // ---------------------------------------------------------------- auth

    /// <summary>One configured password, one address list, one request, one reply.</summary>
    sealed class AuthCase
    {
        public string Label;
        public string ConfiguredPassword;
        public string[] AccessIps;
        public string CallerAddress = "127.0.0.1";
        public byte[] Body;
    }

    static JsonNode AuthCases(string revision)
    {
        var root = new JsonObject { ["revision"] = revision };
        var cases = new JsonArray();
        foreach (var test in AuthCaseList())
        {
            var plugin = Plugin(test.ConfiguredPassword, test.AccessIps);
            var request = Parse(test.Body);
            // BaseHttpServer.HandleXmlRpcRequests 1216-1220 hands the handler the
            // caller, the URL and the forwarded-for header as Params 1 to 3.
            var caller = new IPEndPoint(IPAddress.Parse(test.CallerAddress), 50000);
            request.Params.Add(caller);
            request.Params.Add(new Uri("http://192.0.2.1:9000/"));
            request.Params.Add(null);

            var ran = new[] { false };
            var reply = Invoke(plugin, request, caller, ran);
            var bytes = Serialize(reply);

            var entry = new JsonObject
            {
                ["label"] = test.Label,
                ["configured_password"] = test.ConfiguredPassword,
                ["access_ip_addresses"] = new JsonArray(test.AccessIps.Select(ip => (JsonNode)ip).ToArray()),
                ["caller"] = test.CallerAddress,
                ["request"] = Encoding.UTF8.GetString(test.Body),
                ["body_ran"] = ran[0],
                ["reply_hex"] = Convert.ToHexStringLower(bytes),
                ["reply"] = Encoding.UTF8.GetString(bytes),
                ["reply_members"] = Members(reply),
            };
            cases.Add(entry);
        }
        root["cases"] = cases;
        return root;
    }

    static IEnumerable<AuthCase> AuthCaseList()
    {
        const string good = "s3cret-pass";

        yield return new AuthCase
        {
            Label = "password matches and no address list is configured",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = Call(FixtureMethod, ("password", good), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "wrong password",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = Call(FixtureMethod, ("password", "not-the-password"), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the caller is not in the address list",
            ConfiguredPassword = good,
            AccessIps = ["192.0.2.7"],
            Body = Call(FixtureMethod, ("password", good), ("message", "hello")),
        };
        yield return new AuthCase
        {
            // FailIfRemoteAdminNotAllowed tests the address list at 246 and the
            // password at 253, so a caller that fails both receives the address's
            // failure. No other case fails both, and one that checked the password
            // first would match every recording without it.
            Label = "the caller is not in the address list and the password is wrong too",
            ConfiguredPassword = good,
            AccessIps = ["192.0.2.7"],
            Body = Call(FixtureMethod, ("password", "not-the-password"), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the address list admits the caller and the password is wrong",
            ConfiguredPassword = good,
            AccessIps = ["127.0.0.1", "192.0.2.7"],
            Body = Call(FixtureMethod, ("password", "not-the-password"), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the address list is empty and the caller is refused by nothing",
            ConfiguredPassword = good,
            AccessIps = [],
            CallerAddress = "203.0.113.9",
            Body = Call(FixtureMethod, ("password", good), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the password key is missing",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = Call(FixtureMethod, ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the password is empty",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = Call(FixtureMethod, ("password", "")),
        };

        // The rule above the empty member is the deserializer's and not the
        // method's: it captures no text node for a `<string>` whose text is
        // empty or made only of characters XML calls whitespace, the `</value>`
        // arm then assigns the null `_text` still holds, and the member boxes
        // as null. `reset-land.json` records that face for the reset's `music`
        // member — case "the music member is a single space", where the pin
        // logs `musicURL=unchanged` and writes no parcel — so the password
        // check, which reads the same `Hashtable` the same deserializer filled,
        // reads the same null: `CheckStringParameters`' `Contains` at 2435 is
        // true, `(string)null` does not throw at 228, and `String.IsNullOrEmpty`
        // at 2440 answers "parameter password is empty". A reader that kept the
        // space as the member's text would reach the comparison at 253 and
        // answer "wrong password" instead, a reply no recording contains.
        yield return new AuthCase
        {
            Label = "the password member is a single space, which the deserializer captures no text for",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = RawCall(
                FixtureMethod,
                "<member><name>password</name><value><string> </string></value></member>"
                + "<member><name>message</name><value><string>hello</string></value></member>"
            ),
        };

        // A non-breaking space is not a character XML calls whitespace, so the
        // reader captures it and the member boxes as the string itself: the
        // password check compares it, fails, and answers "wrong password".
        // This is the case that tells the pin's rule apart from a Rust
        // `char::is_whitespace` trim, which would call U+00A0 whitespace and
        // box the member as null — answering the empty member's message for a
        // password the pin compares. `reset-land.json` records the same face
        // for `music`, where the pin writes the character it captured. The
        // request carries it as a character reference, the spelling
        // `reset-land.json`'s own case uses, so the recording also settles
        // that the reference decodes to the character before the rule reads
        // it.
        yield return new AuthCase
        {
            Label = "the password member is a non-breaking space, which the deserializer captures",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = RawCall(
                FixtureMethod,
                "<member><name>password</name><value><string>&#160;</string></value></member>"
                + "<member><name>message</name><value><string>hello</string></value></member>"
            ),
        };
        yield return new AuthCase
        {
            Label = "no password is configured and any non-empty one is accepted (TB226)",
            ConfiguredPassword = "",
            AccessIps = [],
            Body = Call(FixtureMethod, ("password", "anything-at-all"), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "no password is configured and the request carries none",
            ConfiguredPassword = "",
            AccessIps = [],
            Body = Call(FixtureMethod, ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the shipped password word is configured and the request carries it",
            ConfiguredPassword = "unknown",
            AccessIps = [],
            Body = Call(FixtureMethod, ("password", "unknown"), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the shipped password word is configured and the request carries another",
            ConfiguredPassword = "unknown",
            AccessIps = [],
            Body = Call(FixtureMethod, ("password", "s3cret-pass"), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the address list holds one entry and the caller matches it exactly",
            ConfiguredPassword = good,
            AccessIps = ["127.0.0.1"],
            Body = Call(FixtureMethod, ("password", good), ("message", "hello")),
        };
        // 228 compares `remoteClient.Address.ToString()`. The form .NET
        // prints for an IPv4-mapped IPv6 address is recorded, not read: a
        // probe against the oracle's own runtime prints `::ffff:127.0.0.1`
        // — the IPv6 form, `IsIPv4MappedToIPv6` notwithstanding — so the
        // IPv4-written list entry below misses and the not-authorized
        // rejection is the pin's answer. A comparison that mapped the caller
        // to IPv4 first would accept where the pin refuses.
        yield return new AuthCase
        {
            Label = "an IPv4-mapped IPv6 caller is compared as the pin's ToString prints it",
            ConfiguredPassword = good,
            AccessIps = ["127.0.0.1"],
            CallerAddress = "::ffff:127.0.0.1",
            Body = Call(FixtureMethod, ("password", good), ("message", "hello")),
        };
        // The membership check reads the field as written: with the entry
        // spaced and untrimmed — a state only a reflection-set field can
        // hold, because the construction at 102-115 trims every split part
        // and so does Ferroan's reader — the caller is refused. The case
        // records the check's boundary on a raw field, not a listener a
        // region can present; the reader side of the seam is covered by
        // `a_spaced_entry_reaches_the_listener_trimmed` in `config.rs`.
        yield return new AuthCase
        {
            Label = "the address list holds a raw spaced entry the membership check compares as written",
            ConfiguredPassword = good,
            AccessIps = [" 127.0.0.1 "],
            Body = Call(FixtureMethod, ("password", good), ("message", "hello")),
        };
        yield return new AuthCase
        {
            Label = "the password is an integer, not a string",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = IntCall(FixtureMethod, 7),
        };
        yield return new AuthCase
        {
            Label = "the request carries no parameter at all",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = "<methodCall><methodName>admin_broadcast</methodName></methodCall>"u8.ToArray(),
        };
        yield return new AuthCase
        {
            Label = "the first parameter is not a struct",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = "<methodCall><methodName>admin_broadcast</methodName><params><param><value><string>plain</string></value></param></params></methodCall>"u8.ToArray(),
        };

        // The cast at 224 succeeds on a null Hashtable, so the throw comes from
        // inside CheckStringParameters instead, and the reply carries only the
        // two members the catch at 232-239 writes.
        yield return new AuthCase
        {
            Label = "the first parameter is nil",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = "<methodCall><methodName>admin_broadcast</methodName><params><param><value><nil/></value></param></params></methodCall>"u8.ToArray(),
        };

        // What a `<nil/>` member becomes in the `Hashtable` the cast at 224
        // produces is decided by `XmlRpcRequestDeserializer`, which is in
        // `Library/xmlrpc.dll` and whose source is not in the checkout, so it is
        // recorded rather than read. `(string)null` does not throw at 228, and
        // `CheckStringParameters` tests `Contains` at 2435 before
        // `IsNullOrEmpty` at 2440, so the two readings of a nil member — a null
        // value under the key, or no key at all — give different messages.
        //
        // A repeated member name is deliberately not a case here. The pin's own
        // deserializer throws on it before `InvokeXmlRpcMethod` is reached, so
        // this method never answers it; the http cases below record what the
        // server answers instead.
        yield return new AuthCase
        {
            Label = "the password member is nil",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = RawCall(
                FixtureMethod,
                "<member><name>password</name><value><nil/></value></member>"
                + "<member><name>message</name><value><string>hello</string></value></member>"
            ),
        };

        // What a `<base64>` member becomes in the `Hashtable` the cast at 224
        // produces is decided by `XmlRpcRequestDeserializer`, whose source is
        // not in the checkout, so the recording says: the member arrives as the
        // decoded bytes of its text, and the cast at 2440 to `string` makes of
        // them what it makes of the integer member above. A reader that kept
        // the base64 text instead would answer `wrong password` here, a reply
        // no recording contains.
        yield return new AuthCase
        {
            Label = "the password member is base64, which the deserializer decodes to bytes",
            ConfiguredPassword = good,
            AccessIps = [],
            Body = RawCall(
                FixtureMethod,
                "<member><name>password</name><value><base64>" + B64("not-the-password") + "</base64></value></member>"
                + "<member><name>message</name><value><string>hello</string></value></member>"
            ),
        };

        // The deserializer boxes a `<boolean>` member as a Boolean for 0 and 1
        // and keeps the raw text for every other integer, so a configured
        // password of " 2 " with its spaces is the member's own text and the
        // comparison passes. The word `true` is not this: the deserializer
        // throws on it, which `http.json` records.
        yield return new AuthCase
        {
            Label = "the password member is a boolean an integer other than 0 or 1, and its raw text is the password",
            ConfiguredPassword = " 2 ",
            AccessIps = [],
            Body = RawCall(
                FixtureMethod,
                "<member><name>password</name><value><boolean> 2 </boolean></value></member>"
                + "<member><name>message</name><value><string>hello</string></value></member>"
            ),
        };
    }

    /// <summary>
    /// A struct whose members are given as raw markup, for the cases a
    /// <c>(name, value)</c> pair cannot express: a member whose value is
    /// <c>&lt;nil/&gt;</c> rather than a string, and a member name that appears
    /// twice. <c>Call</c> writes <c>&lt;string&gt;</c> around every value and
    /// cannot produce either.
    /// </summary>
    static byte[] RawCall(string method, string members) => Encoding.UTF8.GetBytes(
        "<methodCall><methodName>" + method + "</methodName><params><param><value><struct>"
        + members + "</struct></value></param></params></methodCall>");

    /// <summary>The base64 text of <c>text</c>, which a <c>&lt;base64&gt;</c> member carries.</summary>
    static string B64(string text) => Convert.ToBase64String(Encoding.UTF8.GetBytes(text));

    /// <summary>
    /// An uninitialised plugin carrying the two fields the checks read. The
    /// constructor needs an <c>IOpenSimBase</c> and binds a server; neither is
    /// reachable here, and <c>InvokeXmlRpcMethod</c>,
    /// <c>FailIfRemoteAdminNotAllowed</c> and <c>CheckStringParameters</c> read
    /// only <c>m_requiredPassword</c>, <c>m_accessIP</c> and the static logger.
    /// </summary>
    static object Plugin(string password, string[] accessIps)
    {
        var type = typeof(RemoteAdminPlugin);
        var plugin = RuntimeHelpers.GetUninitializedObject(type);
        type.GetField("m_requiredPassword", BindingFlags.Instance | BindingFlags.NonPublic)
            .SetValue(plugin, password);
        type.GetField("m_accessIP", BindingFlags.Instance | BindingFlags.NonPublic)
            .SetValue(plugin, new HashSet<string>(accessIps));
        return plugin;
    }

    /// <summary>
    /// The bytes of the <c>faultString</c> member's text, which do not depend on
    /// the Hashtable order of the reply they sit in.
    /// </summary>
    static string FaultStringHex(byte[] reply)
    {
        const string marker = "<name>faultString</name><value><string>";
        string text = Encoding.UTF8.GetString(reply);
        int start = text.IndexOf(marker, StringComparison.Ordinal);
        if (start < 0)
            return "";
        start += marker.Length;
        int end = text.IndexOf("</string>", start, StringComparison.Ordinal);
        return end < 0 ? "" : Convert.ToHexStringLower(Encoding.UTF8.GetBytes(text.Substring(start, end - start)));
    }

    static XmlRpcRequest Parse(byte[] body)
    {
        using var reader = new StreamReader(new MemoryStream(body), Encoding.UTF8);
        return (XmlRpcRequest)new XmlRpcRequestDeserializer().Deserialize(reader);
    }

    /// <summary>
    /// <c>RemoteAdminPlugin.InvokeXmlRpcMethod</c> (215-242) with a body that
    /// records that it ran and adds one value, so a reply that reached the body
    /// is told from one that stopped at the checks.
    /// </summary>
    static XmlRpcResponse Invoke(object plugin, XmlRpcRequest request, IPEndPoint caller, bool[] ran)
    {
        var method = typeof(RemoteAdminPlugin).GetMethod(
            "InvokeXmlRpcMethod", BindingFlags.Instance | BindingFlags.NonPublic);
        if (method is null)
            throw new InvalidOperationException("InvokeXmlRpcMethod is not on RemoteAdminPlugin");
        Action<XmlRpcRequest, XmlRpcResponse, IPEndPoint> body = (_, response, _) =>
        {
            ran[0] = true;
            ((Hashtable)response.Value)["body_ran"] = true;
        };
        try
        {
            return (XmlRpcResponse)method.Invoke(plugin, [request, caller, body]);
        }
        catch (TargetInvocationException error) when (error.InnerException is not null)
        {
            // The method catches Exception around the checks, so anything that
            // reaches here is the logger or the cast itself. Record it as the
            // fixture's failure rather than guessing at a reply.
            throw error.InnerException;
        }
    }

    /// <summary>
    /// The reply's struct members as ordinal key/value pairs, in the order the
    /// serializer wrote them, for a recording that does not depend on the
    /// per-process hash order of a <c>Hashtable</c>.
    /// </summary>
    static JsonNode Members(XmlRpcResponse reply)
    {
        if (reply.IsFault)
        {
            var fault = new JsonArray();
            fault.Add(new JsonObject { ["fault"] = true, ["code"] = reply.FaultCode, ["string"] = reply.FaultString });
            return fault;
        }
        return reply.Value is IDictionary table ? MembersOf(table) : new JsonArray();
    }

    /// <summary>
    /// One member per entry, with the CLR type the plugin stored beside the
    /// value. The type is what decides the XML-RPC element the serializer
    /// writes, so a recording without it cannot say whether Ferroan wrote
    /// <c>boolean</c> or <c>i4</c> for the same answer.
    /// </summary>
    static JsonNode MembersOf(IDictionary table)
    {
        var node = new JsonArray();
        foreach (DictionaryEntry entry in table)
        {
            node.Add(new JsonObject
            {
                ["name"] = (string)entry.Key,
                ["type"] = entry.Value?.GetType().Name ?? "null",
                ["value"] = Value(entry.Value),
            });
        }
        return node;
    }

    static JsonNode Value(object value) => value switch
    {
        null => null,
        bool flag => flag ? 1 : 0,
        string text => text,
        int number => number,
        long number => number,
        double number => number,
        IDictionary table => MembersOf(table),
        ArrayList list => new JsonArray(list.Cast<object>().Select(Value).ToArray()),
        _ => value.ToString(),
    };

    // ---------------------------------------------------------------- http

    static JsonNode HttpCases(string revision)
    {
        var root = new JsonObject { ["revision"] = revision };
        var cases = new JsonArray();
        var port = FreePort();
        var plugin = Plugin("s3cret-pass", []);
        var server = new BaseHttpServer((uint)port) { ListenIPAddress = IPAddress.Loopback };
        // The plugin registers every method with keepAlive false (185, 192).
        server.AddXmlRPCHandler(FixtureMethod, (request, client) => Invoke(plugin, request, client, new[] { false }), false);
        server.Start(false, false);
        try
        {
            using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(10) };
            void Post(string label, string path, string contentType, byte[]? body, HttpMethod? method = null,
                string? contentEncoding = null, string encodingHeader = "Content-Encoding")
            {
                using var request = new HttpRequestMessage(method ?? HttpMethod.Post, "http://127.0.0.1:" + port + path);
                if (body is null)
                {
                    using var empty = client.Send(request);
                    byte[] bare = empty.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                    cases.Add(Record(label, (method ?? HttpMethod.Post).Method, path, contentType, [], empty, bare,
                        contentEncoding ?? "", encodingHeader));
                    return;
                }
                var content = new ByteArrayContent(body);
                if (contentType is not null)
                {
                    if (!content.Headers.TryAddWithoutValidation("Content-Type", contentType))
                        throw new InvalidOperationException("the client refused the Content-Type header");
                }
                // A content header belongs on the content: `HttpRequestHeaders`
                // refuses `Content-Encoding` and `TryAddWithoutValidation` then
                // returns false, which would silently record a request the pin
                // never saw the header on.
                if (contentEncoding is not null)
                {
                    if (!content.Headers.TryAddWithoutValidation(encodingHeader, contentEncoding))
                        throw new InvalidOperationException($"the client refused the {encodingHeader} header");
                }
                request.Content = content;
                using var response = client.Send(request);
                byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                // The reply's struct member order is the per-process hash order
                // of a Hashtable, so the raw bytes are not reproducible between
                // runs and are not recorded. What the dispatch decides is: the
                // status, the content type, the connection policy, the CORS
                // header, and the reply's contents read back as XML-RPC.
                cases.Add(Record(label, (method ?? HttpMethod.Post).Method, path, contentType, body, response, reply,
                    contentEncoding ?? "", encodingHeader));
            }

            // The reply's member order is the per-process hash order of a
            // Hashtable, so the whole reply is not reproducible. The fault
            // string is one member's own text and is: it carries the requested
            // method name, which a caller controls, so the writer's escaping of
            // it is the pin's escaping of caller-supplied text.
            JsonObject Record(string label, string method, string path, string contentType, byte[] body,
                HttpResponseMessage response, byte[] reply, string contentEncoding = "",
                string encodingHeader = "Content-Encoding") => new()
            {
                ["label"] = label,
                ["method"] = method,
                ["path"] = path,
                ["content_type"] = contentType ?? "",
                ["content_encoding"] = contentEncoding,
                ["encoding_header"] = contentEncoding.Length == 0 ? "" : encodingHeader,
                ["request_hex"] = Convert.ToHexStringLower(body),
                ["status"] = (int)response.StatusCode,
                ["reply_content_type"] = response.Content.Headers.ContentType?.ToString() ?? "",
                ["connection"] = string.Join(",", response.Headers.TryGetValues("Connection", out var values) ? values : []),
                ["access_control_allow_origin"] = string.Join(",", response.Headers.TryGetValues("Access-Control-Allow-Origin", out var origins) ? origins : []),
                ["reply_length"] = reply.Length,
                ["fault_string_hex"] = FaultStringHex(reply),
                ["reply"] = ParseReply(reply),
            };

            // HandleXmlRpcRequests 1155-1171 inflates a body whose Content-Encoding
            // says gzip before it deserializes, and answers 400 one the stream
            // refuses.
            byte[] Gzip(string text)
            {
                using var buffer = new MemoryStream();
                var bytes = Encoding.UTF8.GetBytes(text);
                using (var gzip = new System.IO.Compression.GZipStream(buffer,
                           System.IO.Compression.CompressionLevel.Optimal, true))
                {
                    gzip.Write(bytes, 0, bytes.Length);
                }
                return buffer.ToArray();
            }

            string Call(string password) =>
                "<methodCall><methodName>" + FixtureMethod + "</methodName><params><param><value><struct>"
                + "<member><name>password</name><value><string>" + password + "</string></value></member>"
                + "</struct></value></param></params></methodCall>";

            Post("a registered method with the right password", "/", "text/xml", Encoding.UTF8.GetBytes(Call("s3cret-pass")));
            Post("a registered method with the wrong password", "/", "text/xml", Encoding.UTF8.GetBytes(Call("nope")));
            Post("a method nobody registered", "/", "text/xml",
                Encoding.UTF8.GetBytes("<methodCall><methodName>admin_not_a_method</methodName><params><param><value><struct><member><name>password</name><value><string>s3cret-pass</string></value></member></struct></value></param></params></methodCall>"));
            Post("an empty body", "/", "text/xml", []);
            Post("a body that is not XML-RPC", "/", "text/xml", Encoding.UTF8.GetBytes("<html><body>no</body></html>"));
            Post("a body with no method name", "/", "text/xml", Encoding.UTF8.GetBytes("<methodCall><params/></methodCall>"));
            // The lookup at 1212 takes the deserializer's `MethodName` as it is,
            // and the fault at 1267 writes it back inside brackets, but the
            // deserializer is in `Library/xmlrpc.dll` and its source is not in
            // the checkout, so whether the name arrives trimmed is recorded
            // rather than read: a registered method posted padded answers the
            // body if it arrives trimmed and the not-found fault if it does
            // not, and the padded unregistered name carries the name's own
            // bytes in the fault string either way.
            Post("a registered method with a padded name", "/", "text/xml",
                RawCall(" " + FixtureMethod + " ",
                    "<member><name>password</name><value><string>s3cret-pass</string></value></member>"));
            Post("a method nobody registered with a padded name", "/", "text/xml",
                RawCall(" admin_not_a_method ",
                    "<member><name>password</name><value><string>s3cret-pass</string></value></member>"));
            // A repeated member name is not a value the pin keeps. Its own
            // deserializer builds the struct through `Hashtable.Insert` in add
            // mode and throws `ArgumentException: Item has already been added.
            // Key in dictionary: 'password'`, which the catch at 1176-1189 takes,
            // leaving the request null and the answer the 404 already set at 1137
            // — so `InvokeXmlRpcMethod` and the checks inside it are never
            // reached, which is why this is not an `auth.json` case. Both orders
            // are recorded because a caller cannot tell which member the server
            // would have kept, and a first-match scan and a last-match scan
            // disagree about one of them.
            Post("a struct with the password member twice, the right one first", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><string>s3cret-pass</string></value></member>"
                    + "<member><name>password</name><value><string>not-the-password</string></value></member>"));
            Post("a struct with the password member twice, the wrong one first", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><string>not-the-password</string></value></member>"
                    + "<member><name>password</name><value><string>s3cret-pass</string></value></member>"));
            // What a `<base64>` member becomes is decided by the pin's
            // deserializer, whose source is not in the checkout, so all four
            // outcomes are recorded rather than read: a member the deserializer
            // decodes reaches the plugin as bytes and takes the answer the cast
            // at 2440 and the catch at 232-239 write, one it refuses takes the
            // 404 path the repeated-member cases above record, and the
            // trailing-bits member separates a decoder that ignores non-zero
            // trailing bits from one that refuses them.
            Post("a base64 password member that decodes to bytes, not to text", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><base64>" + B64("not-the-password") + "</base64></value></member>"));
            Post("a base64 password member that is not base64", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><base64>not-valid!</base64></value></member>"));
            Post("a base64 password member with no padding", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><base64>aGk</base64></value></member>"));
            Post("a base64 password member whose trailing bits are not zero", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><base64>aGl=</base64></value></member>"));
            // The `<i4>`, `<boolean>` and `<double>` grammars decide the same
            // way: which texts the deserializer converts and which it refuses,
            // and what it boxes the converted member as. Its source is not in
            // the checkout, so all seven are recorded rather than read — a
            // member the deserializer refuses takes the 404 path above, and
            // one it converts reaches the cast at 2440, whose fault names the
            // type it boxed. The reader Ferroan writes is compared against
            // these, not against the XML-RPC spec's wording.
            Post("an i4 password member past the Int32 range", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><i4>2147483648</i4></value></member>"));
            Post("an i4 password member that is not a number", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><i4>abc</i4></value></member>"));
            Post("a boolean password member reading yes", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><boolean>yes</boolean></value></member>"));
            Post("a boolean password member reading 1", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><boolean>1</boolean></value></member>"));
            Post("a boolean password member reading true", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><boolean>true</boolean></value></member>"));
            Post("a double password member that overflows", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>1e999</double></value></member>"));
            Post("a double password member in range", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>7.5</double></value></member>"));
            // What the seven cases above leave open: whether the boolean rule
            // is the whole integer and not merely the word `1`, what a
            // `<double>` the deserializer cannot convert becomes, whether
            // `<int>` is a name the deserializer knows at all, and whether
            // whitespace around an `<i4>` survives — `Int32.Parse` allows it,
            // and a reader that trims and one that does not disagree.
            Post("a boolean password member reading 0", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><boolean>0</boolean></value></member>"));
            Post("a boolean password member reading 2", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><boolean>2</boolean></value></member>"));
            Post("a double password member that is not a number", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>abc</double></value></member>"));
            Post("an int password member under the alias name", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><int>7</int></value></member>"));
            Post("an i4 password member with whitespace around it", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><i4> 7 </i4></value></member>"));
            // The two word literals are the last of the grammar: the pinned
            // reader takes `NaN` and `Infinity` in any case and throws on the
            // abbreviation `inf`, so the abbreviation is a 404 here even
            // though a Rust float reader would take it as infinity.
            Post("a double password member written INFINITY", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>INFINITY</double></value></member>"));
            Post("a double password member written inf", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>inf</double></value></member>"));
            // The boolean width's edge: the pinned converter is an Int16 one,
            // so a member past it throws and answers the 404 even though a
            // wider parse would have taken the text.
            Post("a boolean password member past the Int16 range", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><boolean>32768</boolean></value></member>"));
            // The comma rule's three faces, measured against the dll and
            // recorded: a comma inside the integer part is stripped and the
            // member converts, while a leading comma and a comma after the
            // decimal point are both refused.
            Post("a double password member with a thousands separator", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>1,000</double></value></member>"));
            Post("a double password member whose comma leads", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>,100</double></value></member>"));
            Post("a double password member with a comma after the decimal point", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>1.000,5</double></value></member>"));
            // The underscore texts, recorded rather than argued. The self-review
            // claimed Rust's `FromStr` takes underscore digit separators where
            // the pinned parser throws, so an `<i4>1_0</i4>` member would reach
            // the cast fault here while the pin answers 404. Measured on the
            // toolchain this branch builds with, the claim's Rust half is
            // false: `"1_0".parse::<i32>()` and `"1_0".parse::<i16>()` answer
            // `InvalidDigit` and `"1_0.5".parse::<f64>()` answers `Invalid`, so
            // the three arms already refuse the text the claim said they wrongly
            // took, and there is no divergence to close. The gap the claim named
            // is still real: the deserializer is a dll whose source is not in
            // the checkout, and no recorded case carried an underscore, so what
            // the dll answers for these texts is the capture's to state. The
            // four cases below record the socket answer and `double_probes` the
            // boxing answer beside them.
            Post("an i4 password member written with an underscore", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><i4>1_0</i4></value></member>"));
            Post("an int password member written with an underscore", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><int>1_0</int></value></member>"));
            Post("a boolean password member written with an underscore", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><boolean>1_0</boolean></value></member>"));
            Post("a double password member written with an underscore", "/", "text/xml",
                RawCall(FixtureMethod,
                    "<member><name>password</name><value><double>1_0.5</double></value></member>"));
            Post("no content type at all", "/", null, Encoding.UTF8.GetBytes(Call("s3cret-pass")));
            Post("application/xml", "/", "application/xml", Encoding.UTF8.GetBytes(Call("s3cret-pass")));
            Post("text/html", "/", "text/html", Encoding.UTF8.GetBytes(Call("s3cret-pass")));
            Post("a path that is not the root", "/RPC_2", "text/xml", Encoding.UTF8.GetBytes(Call("s3cret-pass")));
            // HandleRequest tests the path at 639 and never the method, so a GET
            // at the root reaches HandleXmlRpcRequests like a POST does.
            Post("a GET at the root with a body", "/", "text/xml", Encoding.UTF8.GetBytes(Call("s3cret-pass")), HttpMethod.Get);
            Post("a GET at the root with no body", "/", "text/xml", null, HttpMethod.Get);
            // The OPTIONS test at 622 comes before the path test at 639.
            using (var optionsElsewhere = new HttpRequestMessage(HttpMethod.Options, "http://127.0.0.1:" + port + "/RPC_2"))
            {
                optionsElsewhere.Content = new ByteArrayContent([]);
                using var optionsResponse = client.Send(optionsElsewhere);
                byte[] optionsReply = optionsResponse.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                cases.Add(Record("OPTIONS on a path that is not the root", "OPTIONS", "/RPC_2", "", [], optionsResponse, optionsReply));
            }
            // The method name a caller controls is written back into the fault
            // (1262-1270). The request is XML, so `&`, `<` and `>` are escaped
            // here and the parser hands the writer the raw characters; a CR in
            // element text is normalised to LF before the writer sees it.
            string specials = "a&b<c>d\"e'f\tg\nh\ri é 中 \U0001F600";
            string escaped = specials.Replace("&", "&amp;").Replace("<", "&lt;").Replace(">", "&gt;");
            Post("a gzip body", "/", "text/xml", Gzip(Call("s3cret-pass")), null, "gzip");
            Post("a gzip body that is not gzip", "/", "text/xml", Encoding.UTF8.GetBytes("<html>no</html>"), null, "gzip");
            // 1158 reads either header, so the second one has a case of its own.
            Post("a gzip body sent as X-Content-Encoding", "/", "text/xml", Gzip(Call("s3cret-pass")), null, "gzip",
                "X-Content-Encoding");
            Post("a method name the writer must escape", "/", "text/xml",
                Encoding.UTF8.GetBytes("<methodCall><methodName>" + escaped + "</methodName><params><param><value><struct>"
                    + "<member><name>password</name><value><string>s3cret-pass</string></value></member>"
                    + "</struct></value></param></params></methodCall>"));
            var options = new HttpRequestMessage(HttpMethod.Options, "http://127.0.0.1:" + port + "/");
            using (options)
            {
                options.Content = new ByteArrayContent([]);
                using var response = client.Send(options);
                byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                cases.Add(Record("OPTIONS on the root", "OPTIONS", "/", "", [], response, reply));
            }
        }
        finally
        {
            server.Stop(true);
        }
        root["cases"] = cases;
            root["error_codes"] = ErrorCodes();
        return root;
    }


    /// <summary>
    /// Every code <c>Nwc.XmlRpc.XmlRpcErrorCodes</c> declares. The fault a
    /// server answers for a method nobody registered carries
    /// <c>SERVER_ERROR_METHOD</c> (BaseHttpServer 1265-1269), and the reply's
    /// member order is the per-process hash order, so the number is recorded
    /// here rather than read back out of a reply.
    /// </summary>
    static JsonObject ErrorCodes()
    {
        var node = new JsonObject();
        foreach (var field in typeof(XmlRpcErrorCodes).GetFields(BindingFlags.Public | BindingFlags.Static))
            node[field.Name] = field.GetValue(null)?.ToString() ?? "";
        return node;
    }
    /// <summary>A loopback port nothing is listening on, found by binding it.</summary>
    static int FreePort()
    {
        for (var port = 19400; port < 19600; port++)
        {
            try
            {
                using var probe = new TcpListener(IPAddress.Loopback, port);
                probe.Start();
                probe.Stop();
                return port;
            }
            catch (SocketException)
            {
                // Taken; try the next one.
            }
        }
        throw new InvalidOperationException("no free loopback port in 19400-19599");
    }

    /// <summary>
    /// A reply read back as XML-RPC. The struct members come out in ordinal key
    /// order, so the recording does not depend on the per-process hash order the
    /// server happened to write them in.
    /// </summary>
    static JsonNode ParseReply(byte[] body)
    {
        if (body.Length == 0)
            return new JsonObject { ["empty"] = true };
        XmlDocument document;
        try
        {
            document = new XmlDocument();
            document.LoadXml(Encoding.UTF8.GetString(body));
        }
        catch (Exception error)
        {
            return new JsonObject
            {
                ["unparseable"] = true,
                ["error"] = error.GetType().Name,
                ["message"] = error.Message,
            };
        }
        var root = document.DocumentElement;
        if (root is null)
            return new JsonObject { ["no_root"] = true };
        var node = new JsonObject { ["root"] = root.Name };
        var attributes = new JsonObject();
        foreach (XmlAttribute attribute in root.Attributes)
            attributes[attribute.Name] = attribute.Value;
        node["root_attributes"] = attributes;

        var fault = root["fault"];
        if (fault is not null)
        {
            node["fault"] = true;
            // The member names are the text of a <name> element, not element
            // names, so the struct is read the way a params struct is read.
            var value = Child(fault, "value");
            node["members"] = value is null ? new JsonArray() : XmlValue(value);
            return node;
        }
        var paramsNode = new JsonArray();
        var paramsElement = root["params"];
        if (paramsElement is not null)
        {
            foreach (XmlNode child in paramsElement.ChildNodes)
            {
                if (child is not XmlElement param || param.Name != "param")
                    continue;
                var value = param["value"];
                paramsNode.Add(value is null ? new JsonObject { ["none"] = true } : XmlValue(value));
            }
        }
        node["params"] = paramsNode;
        return node;
    }

    /// <summary>
    /// One <c>&lt;value&gt;</c> element read as JSON. The type is the name of
    /// its first child element, so a struct comes back with its members in
    /// ordinal key order and a reply's contents can be compared field by field
    /// rather than as one flattened string.
    /// </summary>
    static JsonNode XmlValue(XmlNode node)
    {
        if (node is not XmlElement element)
            return new JsonObject { ["type"] = "text", ["text"] = node?.InnerText ?? "" };
        var kind = FirstChild(element);
        if (kind is null)
            return new JsonObject { ["type"] = "bare", ["text"] = element.InnerText };
        switch (kind.Name)
        {
            case "array":
            {
                var items = new JsonArray();
                var data = Child(kind, "data");
                if (data is not null)
                {
                    foreach (XmlNode child in data.ChildNodes)
                        if (child is XmlElement value && value.Name == "value")
                            items.Add(XmlValue(value));
                }
                return new JsonObject { ["type"] = "array", ["items"] = items };
            }
            case "struct":
            {
                var entries = new List<(string Name, JsonNode Value)>();
                foreach (XmlNode child in kind.ChildNodes)
                {
                    if (child is not XmlElement member || member.Name != "member")
                        continue;
                    var name = Child(member, "name")?.InnerText ?? "";
                    var value = Child(member, "value");
                    entries.Add((name, value is null ? new JsonObject { ["none"] = true } : XmlValue(value)));
                }
                entries.Sort((left, right) => string.CompareOrdinal(left.Name, right.Name));
                var members = new JsonArray();
                foreach (var (name, value) in entries)
                    members.Add(new JsonObject { ["name"] = name, ["value"] = value });
                return new JsonObject { ["type"] = "struct", ["members"] = members };
            }
            case "nil":
                return new JsonObject { ["type"] = "nil" };
            default:
                return new JsonObject { ["type"] = kind.Name, ["text"] = kind.InnerText };
        }
    }

    static XmlElement FirstChild(XmlElement element)
    {
        foreach (XmlNode child in element.ChildNodes)
            if (child is XmlElement found)
                return found;
        return null;
    }

    static XmlElement Child(XmlElement element, string name)
    {
        foreach (XmlNode child in element.ChildNodes)
            if (child is XmlElement found && found.Name == name)
                return found;
        return null;
    }

    // ------------------------------------------------------------- methods

    /// <summary>
    /// The names the plugin puts in its <c>availableMethods</c> table, in source
    /// order, lifted from the pinned file. The table is a local of
    /// <c>Initialise</c> (123-177), so a running instance cannot be asked for
    /// it; this is the cross-read the row's whitelist behaviour is checked
    /// against.
    /// </summary>
    static JsonNode MethodCases(string root, string revision)
    {
        var path = Path.Combine(root, "OpenSim-Tranquillity/Source/OpenSim.ApplicationPlugins.RemoteController/RemoteAdminPlugin.cs");
        var text = File.ReadAllText(path);
        var node = new JsonObject { ["revision"] = revision, ["source"] = "RemoteAdminPlugin.cs" };
        var names = new JsonArray();
        var match = new Regex("availableMethods\\[\"([^\"]+)\"\\]\\s*=");
        foreach (Match found in match.Matches(text))
        {
            var line = text[..found.Index].CountNewlines() + 1;
            names.Add(new JsonObject { ["name"] = found.Groups[1].Value, ["line"] = line });
        }
        node["names"] = names;
        node["count"] = names.Count();

        // The two registration branches and the conditional console command.
        // `anchor_lines` records the text of each line beside its number, because
        // a number alone cannot show what the line says: 181 registers every name
        // for an empty key *and* for "all", and only the text separates that from
        // a reading of the needle the number was found by.
        var source = text.Replace("\r\n", "\n").Split('\n');
        var anchors = new JsonObject();
        var anchorLines = new JsonObject();
        foreach (var (key, needle) in new[]
        {
            ("enabled_methods_default", "GetString(\"enabled_methods\""),
            ("console_command_guard", "if (!String.IsNullOrEmpty(enabledMethods))"),
            ("all_branch", "enabledMethods.ToLower() == \"all\""),
            ("whitelist_branch", "enabledMethods.Split('|')"),
            ("add_handler_all", "AddXmlRPCHandler(method, availableMethods[method], false)"),
            ("add_handler_whitelist", "AddXmlRPCHandler(enabledMethod, availableMethods[enabledMethod], false)"),
            ("catch_null_reference", "catch (NullReferenceException)"),
        })
        {
            for (var i = 0; i < source.Length; i++)
            {
                if (source[i].Contains(needle))
                {
                    anchors[key] = i + 1;
                    anchorLines[key] = source[i].Trim();
                    break;
                }
            }
        }
        node["anchors"] = anchors;
        node["anchor_lines"] = anchorLines;
        return node;
    }

    // ----------------------------------------------------------------- ini

    /// <summary>
    /// What the pin's own Nini answers for the shipped file and for the probes
    /// below, so the config reader Ferroan writes is checked against Nini and
    /// not against a reading of its documentation.
    /// </summary>
    static JsonNode InICases(string root, string revision)
    {
        var path = Path.Combine(root, "OpenSim-Tranquillity/Source/OpenSim.Server.RegionServer/AppData/RegionServerDefaults.ini");
        var node = new JsonObject { ["revision"] = revision, ["source"] = "RegionServerDefaults.ini" };

        var shipped = new IniConfigSource(path);
        var section = shipped.Configs["RemoteAdmin"];
        var values = new JsonObject { ["section_present"] = section is not null };
        if (section is not null)
        {
            foreach (var (key, def) in new (string, object)[]
                     {
                         ("enabled", false),
                         ("port", 0),
                         ("access_password", ""),
                         ("access_ip_addresses", ""),
                         ("bind_ip_address", ""),
                         ("enabled_methods", "all"),
                     })
            {
                values[key] = Read(section, key, def);
            }
            var keys = new JsonArray();
            foreach (string name in section.GetKeys())
                keys.Add(name);
            values["keys"] = keys;
        }
        node["shipped"] = values;

        // Nini's GetBoolean, GetInt and GetString on values an operator writes.
        var probes = new JsonArray();
        foreach (var text in new[] { "true", "false", "TRUE", "False", "True", "1", "0", "yes", "no", "on", "off", "", "ture", " true " })
            probes.Add(BooleanProbe(text));
        node["boolean_probes"] = probes;

        var integers = new JsonArray();
        foreach (var text in new[] { "0", "8080", "65535", "65536", "-1", "abc", "", " 9000 ", "9000.0" })
            integers.Add(IntProbe(text));
        node["int_probes"] = integers;

        var strings = new JsonArray();
        foreach (var text in new[] { "", "  spaced  ", "a,b , c", "unknown" })
            strings.Add(StringProbe(text));
        node["string_probes"] = strings;

        // The address list `Initialise` builds at 102-115 from the key the
        // probes above read. The recording runs the construction as written:
        // the empty guard that skips the split, the split on the pin's own
        // `Util.SplitCommaArray` (Util.cs 166), the trim per part and the
        // non-empty parts kept in split order. The pin adds what it keeps to a
        // `HashSet`, so a repeated address collapses to one membership; the
        // recorded entries keep the split order with repeats visible.
        var addressLists = new JsonArray();
        foreach (var text in new[]
                 {
                     "", "  spaced  ", "a,b , c", "unknown",
                     " 127.0.0.1 , 192.0.2.7 ,", "192.0.2.7",
                     ",,", " , , ", "127.0.0.1,,127.0.0.1", "192.0.2.7 , 127.0.0.1",
                 })
            addressLists.Add(AddressListProbe(text));
        node["address_list_probes"] = addressLists;

        // The values the pinned deserializer boxes for <double> member texts:
        // the comma rule's faces, the fraction spellings and the saturations,
        // recorded in the invariant culture so the capture does not depend on
        // the machine that runs it. A password member's reply is the cast
        // fault, which names the type and never the value, so the
        // deserializer's own boxing is the only place the converted number
        // can show.
        var doubles = new JsonArray();
        foreach (var text in new[]
                 {
                     "7.5", "0.5", "1.5", "1.000", ".5", "5.", "1.e2", "1.5e2",
                     "-.5", "+7.5", "1,000.5", "1,000", "1,000,", "1,,000",
                     "12,34,567", "1,000e2", "1e999", "-1e999",
                     ",100", "-,100", "+,100", "1.000,5", ".5,", "1 ,000", "1, 000",
                     // The underscore face of the same separator family the
                     // comma probes above cover: the recording carries no other
                     // underscore text, and the deserializer's answer for it is
                     // the capture's to state (the self-review's claim that
                     // Rust's `FromStr` takes it is measured false — see the
                     // four socket cases beside the comma rule's).
                     "1_0.5",
                 })
            doubles.Add(DoubleProbe(text));
        node["double_probes"] = doubles;

        // The acceptance boundary of <dateTime.iso8601> member texts. The
        // pinned deserializer parses with `DateTime.ParseExact` under the
        // format literal `yyyyMMdd\THH\:mm\:ss` carried in
        // `Library/xmlrpc.dll` (`strings -el` finds it): every recorded
        // answer matches that format's strictness — the surrounding-spaces
        // refusal among them, which the lenient `DateTime.Parse` would not
        // make, it trimming leading and trailing whitespace — while the
        // culture argument is not readable from the binary and the probe
        // runtime ran invariant globalization, so the boundary is recorded
        // under invariant semantics. The format is the compact date of the
        // spec's own example, `19980717T14:14:55`: a literal `T`, coloned
        // time, exactly 17 characters, a real calendar moment from year 1
        // up. Dashed ISO-8601, a fraction, a zone designator, a
        // lowercase `t`, short fields, out-of-range components, a year 0000
        // and empty text all throw rather than box, and the leap rule is
        // .NET's (1900 and 2000 sit on either side of the century exception).
        // The strictness probes place one non-conforming character at each
        // position that decides acceptance — an `X` where a colon belongs, a
        // non-digit year, a day of 0 — so every check the arm's validator
        // makes is pinned by a recorded refusal. `ini.json` records the
        // boundary, so Ferroan's arm validation is compared against the
        // capture and not against a reading of it.
        var dateTimes = new JsonArray();
        foreach (var text in new[]
                 {
                     "20261214T01:00:00", "19980717T14:14:55", "20240229T01:00:00",
                     "20261214T00:00:00", "99991231T23:59:59",
                     "19000229T12:00:00", "20000229T12:00:00", "00010101T00:00:00",
                     "2026-12-14T01:00:00", "20261214T010000", "20261214T01:00:00.000",
                     "20261214T01:00:00Z", " 20261214T01:00:00 ", "20261214t01:00:00",
                     "20261214T01:00", "2026121T01:00:00", "not a date", "",
                     "20261214T01X00:00", "20261214T01:00X00", "X0261214T01:00:00",
                     "20261314T01:00:00", "20260229T01:00:00", "20261214T24:00:00",
                     "20261214T01:60:00", "20261214T01:00:60", "20260100T01:00:00",
                     "00000101T00:00:00",
                 })
            dateTimes.Add(DateTimeProbe(text));
        node["dateTime_probes"] = dateTimes;
        return node;
    }

    static JsonNode Read(IConfig section, string key, object fallback)
    {
        try
        {
            object value = fallback switch
            {
                bool => section.GetBoolean(key, (bool)fallback),
                int => section.GetInt(key, (int)fallback),
                _ => section.GetString(key, (string)fallback),
            };
            return new JsonObject { ["ok"] = true, ["value"] = value?.ToString() ?? "" };
        }
        catch (Exception error)
        {
            return new JsonObject { ["ok"] = false, ["error"] = error.GetType().Name, ["message"] = error.Message };
        }
    }

    static JsonNode BooleanProbe(string text)
    {
        var config = new IniConfigSource();
        var section = config.AddConfig("RemoteAdmin");
        section.Set("enabled", text);
        var node = Read(section, "enabled", false);
        node["text"] = text;
        node["default_when_absent"] = new IniConfigSource().AddConfig("RemoteAdmin").GetBoolean("enabled", false);
        return node;
    }

    static JsonNode IntProbe(string text)
    {
        var config = new IniConfigSource();
        var section = config.AddConfig("RemoteAdmin");
        section.Set("port", text);
        var node = Read(section, "port", 0);
        node["text"] = text;
        return node;
    }

    static JsonNode StringProbe(string text)
    {
        var config = new IniConfigSource();
        var section = config.AddConfig("RemoteAdmin");
        section.Set("access_ip_addresses", text);
        var node = Read(section, "access_ip_addresses", "");
        node["text"] = text;
        return node;
    }

    /// <summary>
    /// One <c>access_ip_addresses</c> value through the construction at
    /// <c>RemoteAdminPlugin.Initialise</c> 102-115: <c>GetString</c> with the
    /// empty default, the <c>String.Empty</c> guard, the split on the pin's own
    /// <c>Util.SplitCommaArray</c>, a <c>Trim</c> per part and the non-empty
    /// parts kept in split order.
    /// </summary>
    static JsonNode AddressListProbe(string text)
    {
        var config = new IniConfigSource();
        var section = config.AddConfig("RemoteAdmin");
        section.Set("access_ip_addresses", text);
        string accessIP = section.GetString("access_ip_addresses", String.Empty);
        var node = new JsonObject { ["text"] = text };
        var split = new JsonArray();
        var entries = new JsonArray();
        string[] parts = [];
        if (accessIP != String.Empty)
            parts = accessIP.Split(OpenSim.Framework.Util.SplitCommaArray);
        foreach (string part in parts)
            split.Add(part);
        foreach (string part in parts)
        {
            string current = part.Trim();
            if (current != String.Empty)
                entries.Add(current);
        }
        node["split"] = split;
        node["entries"] = entries;
        return node;
    }

    /// <summary>
    /// One <c>&lt;double&gt;</c> member text through the pinned
    /// <c>XmlRpcRequestDeserializer</c>: the value it boxes, in the invariant
    /// culture, or the exception it throws. The deserializer's own boxing is
    /// recorded because the reply a password member earns is the cast fault,
    /// which names the type and never the value.
    /// </summary>
    static JsonNode DoubleProbe(string text)
    {
        var node = new JsonObject { ["text"] = text };
        try
        {
            var body = "<methodCall><methodName>m</methodName><params><param><value><struct>"
                + "<member><name>password</name><value><double>" + text + "</double></value></member>"
                + "</struct></value></param></params></methodCall>";
            var request = Parse(Encoding.UTF8.GetBytes(body));
            var table = (Hashtable)request.Params[0]!;
            var value = table["password"];
            node["boxed"] = value is null
                ? "<null>"
                : $"{value.GetType().Name} = [{Convert.ToString(value, CultureInfo.InvariantCulture)}]";
        }
        catch (Exception error)
        {
            node["throw"] = error.GetType().Name;
        }
        return node;
    }

    /// <summary>
    /// The value the pinned deserializer boxes for a <c>&lt;dateTime.iso8601&gt;</c>
    /// member text: the boxed <c>DateTime</c> in its round-trip spelling, or
    /// the exception the format parse throws. The arm validation in
    /// <c>remote_admin.rs</c> is compared against this capture.
    /// </summary>
    static JsonNode DateTimeProbe(string text)
    {
        var node = new JsonObject { ["text"] = text };
        try
        {
            var body = "<methodCall><methodName>m</methodName><params><param><value><struct>"
                + "<member><name>password</name><value><dateTime.iso8601>" + text + "</dateTime.iso8601></value></member>"
                + "</struct></value></param></params></methodCall>";
            var request = Parse(Encoding.UTF8.GetBytes(body));
            var table = (Hashtable)request.Params[0]!;
            var value = table["password"];
            node["boxed"] = value is null
                ? "<null>"
                : $"{value.GetType().Name} = [{((DateTime)value).ToString("O", CultureInfo.InvariantCulture)}]";
        }
        catch (Exception error)
        {
            node["throw"] = error.GetType().Name;
        }
        return node;
    }

    // ------------------------------------------------------------- helpers

    static byte[] Call(string method, params (string, string)[] members)
    {
        var builder = new StringBuilder();
        builder.Append("<methodCall><methodName>").Append(method).Append("</methodName><params><param><value><struct>");
        foreach (var (name, value) in members)
        {
            builder.Append("<member><name>").Append(name).Append("</name><value><string>")
                .Append(WebUtility.HtmlEncode(value)).Append("</string></value></member>");
        }
        builder.Append("</struct></value></param></params></methodCall>");
        return Encoding.UTF8.GetBytes(builder.ToString());
    }

    static byte[] IntCall(string method, int value) => Encoding.UTF8.GetBytes(
        "<methodCall><methodName>" + method + "</methodName><params><param><value><struct>"
        + "<member><name>password</name><value><i4>" + value + "</i4></value></member>"
        + "</struct></value></param></params></methodCall>");

    /// <summary>Serialize as BaseHttpServer does: UTF-8 without a BOM, no formatting.</summary>
    static byte[] Serialize(XmlRpcResponse response)
    {
        if (response.Value is Hashtable table)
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
    /// The same contents with members in ordinal key order, because a
    /// <c>Hashtable</c> of strings enumerates in a per-process order.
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

    // ---------------------------------------------------------------- reset land

    /// <summary>The password every reset case carries, as the checks require.</summary>
    const string ResetPassword = "s3cret-pass";

    /// <summary>The group every writing case writes: distinct from the three seeds.</summary>
    const string ResetGroup = "00000000-0000-4000-8000-0000000000c1";

    /// <summary>The music URL every writing case writes.</summary>
    const string ResetMusic = "http://reset.test/stream";

    /// <summary>The flags value every writing case writes, 0xDEADBEEF.</summary>
    const string ResetFlags = "3735928559";

    /// <summary>The log lines the fixture captures, installed before the cases run.</summary>
    static readonly CapturingLoggerFactory s_resetLogs = new();

    /// <summary>
    /// <c>reset-land.json</c>: <c>XmlRpcResetLand</c>
    /// (<c>RemoteAdminPlugin.cs</c> 2265-2309) run through the plugin's own
    /// <c>InvokeXmlRpcMethod</c> against a real pinned <c>Scene</c> whose
    /// <c>LandChannel</c> is a pinned <c>LandManagementModule</c> holding three
    /// seeded parcels, so the reply, the two log lines and the written store
    /// all come from the pinned code and not from a reading of it. Each case
    /// builds a fresh world, posts one request struct and records the reply's
    /// bytes and members, the captured log lines, and every parcel's state
    /// after the call — the fields the method writes and the identity of each
    /// <c>LandData</c>, which <c>UpdateLandObject</c> (LandManagementModule.cs
    /// 252-275) swaps for a copy.
    ///
    /// The two culture-shaped outputs — a <c>DateTime</c> member's
    /// <c>ToString()</c> and a <c>UInt32.TryParse</c> — are recorded under
    /// en-US, fixed here so the recording is the same on every host. The pin
    /// in production reads the machine's culture; Ferroan matches the fixed one
    /// and docs/found/Q696.md records the choice.
    /// </summary>
    static JsonNode ResetLandCases(string revision)
    {
        CultureInfo.CurrentCulture = new CultureInfo("en-US");
        CultureInfo.CurrentUICulture = new CultureInfo("en-US");
        LoggerProvider.LoggerFactory = s_resetLogs;

        var root = new JsonObject
        {
            ["revision"] = revision,
            ["culture"] = "en-US",
        };
        root["world"] = new JsonObject
        {
            ["region_size_metres"] = 16,
            ["parcels"] = WorldSeed(),
        };
        var cases = new JsonArray();
        foreach (var (label, members, secondParam) in ResetCaseList())
        {
            var world = BuildResetWorld();
            var plugin = Plugin(ResetPassword, []);
            // The real method writes through `m_application.SceneManager.ForEachScene`
            // (2291), and the uninitialised plugin carries null there: the stub
            // below answers that one read with a scene holding the fixture's world.
            InstallResetApplication(plugin, world.Scene);
            var body = secondParam ? ResetCallWithSecond(members) : ResetCall(members);
            var request = Parse(body);
            var caller = new IPEndPoint(IPAddress.Loopback, 50000);
            // BaseHttpServer.HandleXmlRpcRequests 1220-1233 hands the handler
            // the caller, the URL and the forwarded-for header as Params 1 to 3.
            request.Params.Add(caller);
            request.Params.Add(new Uri("http://192.0.2.1:9000/"));
            request.Params.Add(null);
            // The LandData references before the call: UpdateLandObject swaps
            // each for a copy (265), so the swap shows as a changed reference.
            var before = world.Land.AllParcels().ToDictionary(land => land, land => land.LandData);
            s_resetLogs.Lines.Clear();
            var ran = new[] { false };
            var reply = InvokeReset(plugin, request, caller, ran);
            var bytes = Serialize(reply);
            cases.Add(new JsonObject
            {
                ["label"] = label,
                ["request"] = Encoding.UTF8.GetString(body),
                ["body_ran"] = ran[0],
                ["reply_hex"] = Convert.ToHexStringLower(bytes),
                ["reply"] = Encoding.UTF8.GetString(bytes),
                ["reply_members"] = Members(reply),
                ["logs"] = new JsonArray(s_resetLogs.Lines.Select(line => (JsonNode)line).ToArray()),
                ["parcels"] = ParcelStates(world, before),
            });
        }
        root["cases"] = cases;
        root["uuid_probes"] = UuidProbes();
        root["u32_probes"] = U32Probes();
        return root;
    }

    /// <summary>One request struct per case: the members beyond the password.</summary>
    static IEnumerable<(string Label, string Members, bool SecondParam)> ResetCaseList()
    {
        yield return ("all three members are written",
            Str("group", ResetGroup) + Str("music", ResetMusic) + Str("flags", ResetFlags), false);
        yield return ("only the group member is written", Str("group", ResetGroup), false);
        yield return ("only the music member is written", Str("music", ResetMusic), false);
        yield return ("only the flags member is written", Str("flags", ResetFlags), false);
        yield return ("no member beyond the password is written", "", false);

        // The group's parse: a failure leaves the flag false and the parcel
        // untouched (2274-2275), which the zero-uuid case tells apart from a
        // write of zero.
        yield return ("the group text is not a uuid", Str("group", "not-a-uuid"), false);
        yield return ("the group is the zero uuid", Str("group", "00000000-0000-0000-0000-000000000000"), false);
        yield return ("the group is the dashed spelling in upper case", Str("group", ResetGroup.ToUpperInvariant()), false);
        yield return ("the group is the compact spelling", Str("group", "000000000000400080000000000000c1"), false);
        yield return ("the group carries a trailing space", Str("group", ResetGroup + " "), false);
        yield return ("the group carries a leading space", Str("group", " " + ResetGroup), false);
        yield return ("the group carries a trailing tab", Str("group", ResetGroup + "\t"), false);
        yield return ("the group is a compact id with a tail", Str("group", "000000000000400080000000000000c10"), false);
        yield return ("the group is braced", Str("group", "{" + ResetGroup + "}"), false);
        yield return ("the group member is empty", Str("group", ""), false);
        yield return ("the group is an integer member", Raw("group", "<i4>5</i4>"), false);
        yield return ("the group is a boolean member", Raw("group", "<boolean>1</boolean>"), false);
        yield return ("the group member is nil", Raw("group", "<nil/>"), false);

        // The flags' parse: UInt32.TryParse (2283-2284), the NUL and Unicode
        // faces the shared rule carries, and the width edges.
        yield return ("the flags are the uint32 maximum", Str("flags", "4294967295"), false);
        yield return ("the flags are past the uint32 maximum", Str("flags", "4294967296"), false);
        yield return ("the flags are negative", Str("flags", "-1"), false);
        yield return ("the flags are minus zero", Str("flags", "-0"), false);
        yield return ("the flags carry a leading plus", Str("flags", "+305419896"), false);
        yield return ("the flags carry surrounding spaces", Str("flags", " 305419896 "), false);
        yield return ("the flags are decimal text", Str("flags", "5.5"), false);
        yield return ("the flags are hex text", Str("flags", "0x10"), false);
        yield return ("the flags member is empty", Str("flags", ""), false);
        yield return ("the flags are an integer member", Raw("flags", "<i4>305419896</i4>"), false);
        yield return ("the flags are a boolean member", Raw("flags", "<boolean>1</boolean>"), false);
        yield return ("the flags member is nil", Raw("flags", "<nil/>"), false);
        yield return ("the flags are a whole double member", Raw("flags", "<double>7</double>"), false);
        yield return ("the flags are a double member with a fraction", Raw("flags", "<double>305419896.75</double>"), false);
        // A NUL travels as a character reference: the wire refuses the literal
        // character, and the pinned reader decodes the reference to it (the
        // login fixture records the same grammar on <i4> text).
        yield return ("the flags carry a trailing NUL", Raw("flags", "<string>305419896&#0;</string>"), false);
        yield return ("the flags carry an interior NUL", Raw("flags", "<string>305&#0;19896</string>"), false);
        yield return ("the flags are Unicode digits", Str("flags", "١٢٣"), false);

        // The music's faces: any member that is present and not null is a
        // write (2276-2281), its text however the deserializer boxed it — and
        // the empty element above is not one, the deserializer boxing it as
        // the null the guard skips (docs/found/Q696.md).
        yield return ("the music member is empty", Str("music", ""), false);
        yield return ("the music member is nil", Raw("music", "<nil/>"), false);
        // The whitespace faces beside the empty ones: the deserializer
        // captures text only from Text nodes, and the recording shows the
        // pinned reader capturing none for whitespace-only content — these
        // members box null exactly as the empty one does. The
        // non-breaking-space face pins the whitespace set (a character XML
        // does not call whitespace is captured, and the member is a write of
        // it), and the padded face pins the capture as verbatim.
        yield return ("the music member is a single space", Str("music", " "), false);
        yield return ("the music member is whitespace bare value",
            Raw("music", "  "), false);
        yield return ("the music member is a non-breaking space",
            Str("music", "\u00a0"), false);
        yield return ("the music member is space-padded text", Str("music", " x "), false);
        yield return ("the music is a boolean member", Raw("music", "<boolean>0</boolean>"), false);
        yield return ("the music is an integer member", Raw("music", "<i4>5</i4>"), false);
        yield return ("the music is a double member", Raw("music", "<double>2.5</double>"), false);
        yield return ("the music is a dateTime member", Raw("music", "<dateTime.iso8601>20261215T10:30:00</dateTime.iso8601>"), false);
        yield return ("the music is a base64 member", Raw("music", "<base64>aGVsbG8=</base64>"), false);
        yield return ("the music is an array member",
            Raw("music", "<array><data><value><string>x</string></value></data></array>"), false);
        yield return ("the music is a struct member",
            Raw("music", "<struct><member><name>a</name><value><string>b</string></value></member></struct>"), false);

        yield return ("a second parameter is ignored", Str("group", ResetGroup), true);
    }

    /// <summary>One reset request: the password first, then the case's members.</summary>
    static byte[] ResetCall(string members) => Encoding.UTF8.GetBytes(
        "<methodCall><methodName>admin_reset_land</methodName><params><param><value><struct>"
        + Str("password", ResetPassword) + members
        + "</struct></value></param></params></methodCall>");

    /// <summary>The same struct with a second parameter, which Params[0] ignores.</summary>
    static byte[] ResetCallWithSecond(string members) => Encoding.UTF8.GetBytes(
        "<methodCall><methodName>admin_reset_land</methodName><params>"
        + "<param><value><struct>" + Str("password", ResetPassword) + members + "</struct></value></param>"
        + "<param><value><string>ignored</string></value></param>"
        + "</params></methodCall>");

    /// <summary>A string member, escaped as the wire escapes it.</summary>
    static string Str(string name, string value) =>
        "<member><name>" + name + "</name><value><string>" + WebUtility.HtmlEncode(value) + "</string></value></member>";

    /// <summary>A member whose value is raw XML: one the string helper cannot write.</summary>
    static string Raw(string name, string valueXml) =>
        "<member><name>" + name + "</name><value>" + valueXml + "</value></member>";

    /// <summary>
    /// <c>InvokeXmlRpcMethod</c> with the plugin's own <c>XmlRpcResetLand</c>
    /// as the body, so the reply is what the server answers and a throw inside
    /// the method lands in the pin's catch (232-239) rather than in the fixture.
    /// </summary>
    static XmlRpcResponse InvokeReset(object plugin, XmlRpcRequest request, IPEndPoint caller, bool[] ran)
    {
        var invoke = typeof(RemoteAdminPlugin).GetMethod(
            "InvokeXmlRpcMethod", BindingFlags.Instance | BindingFlags.NonPublic);
        if (invoke is null)
            throw new InvalidOperationException("InvokeXmlRpcMethod is not on RemoteAdminPlugin");
        var reset = typeof(RemoteAdminPlugin).GetMethod(
            "XmlRpcResetLand", BindingFlags.Instance | BindingFlags.NonPublic);
        if (reset is null)
            throw new InvalidOperationException("XmlRpcResetLand is not on RemoteAdminPlugin");
        Action<XmlRpcRequest, XmlRpcResponse, IPEndPoint> body = (req, resp, ep) =>
        {
            ran[0] = true;
            try
            {
                reset.Invoke(plugin, [req, resp, ep]);
            }
            catch (TargetInvocationException error) when (error.InnerException is not null)
            {
                throw error.InnerException;
            }
        };
        try
        {
            return (XmlRpcResponse)invoke.Invoke(plugin, [request, caller, body]);
        }
        catch (TargetInvocationException error) when (error.InnerException is not null)
        {
            throw error.InnerException;
        }
    }

    /// <summary>Every parcel's state after the call, in local-id order.</summary>
    static JsonArray ParcelStates(FixtureWorld world, Dictionary<ILandObject, LandData> before)
    {
        var array = new JsonArray();
        foreach (var land in world.Land.AllParcels().OrderBy(p => p.LandData.LocalID))
        {
            array.Add(new JsonObject
            {
                ["local_id"] = land.LandData.LocalID,
                ["name"] = land.LandData.Name,
                ["owner"] = land.LandData.OwnerID.ToString(),
                ["group"] = land.LandData.GroupID.ToString(),
                ["music_url"] = land.LandData.MusicURL,
                ["flags"] = (long)land.LandData.Flags,
                ["is_group_owned"] = land.LandData.IsGroupOwned,
                ["landdata_replaced"] = !ReferenceEquals(before.GetValueOrDefault(land), land.LandData),
            });
        }
        return array;
    }

    /// <summary>The three seeded parcels, as the world is built and as the fixture records them.</summary>
    static JsonArray WorldSeed()
    {
        var array = new JsonArray();
        var localId = 1;
        foreach (var spec in ResetSeeds())
        {
            array.Add(new JsonObject
            {
                ["local_id"] = localId++,
                ["name"] = spec.Name,
                ["owner"] = spec.Owner.ToString(),
                ["group"] = spec.Group.ToString(),
                ["music_url"] = spec.Music,
                ["flags"] = (int)spec.Flags,
                ["is_group_owned"] = false,
            });
        }
        return array;
    }

    /// <summary>
    /// The fixture's world: a 16 m region — four cells per side at the four-metre
    /// land unit — and three parcels in X bands, each with its own owner, group,
    /// music and flags so a write to any one field of any one parcel is
    /// observable. The East band seeds the empty music URL, so a music write and
    /// a music clear are both distinguishable from every other seed.
    /// </summary>
    static FixtureWorld BuildResetWorld()
    {
        // `RegionInfo` is qualified: `System.Globalization` — in scope for the
        // fixed culture — carries a type of the same name.
        var info = new OpenSim.Framework.RegionInfo();
        info.RegionName = "ResetLandFixture";
        info.RegionSizeX = 16;
        info.RegionSizeY = 16;
        var scene = new Scene(info);
        var land = new LandManagementModule();
        // AddRegion's last call registers the two land console commands through
        // MainConsole.Instance; the stock host installs it at startup and the
        // fixture is not the host, so a stub stands in. Nothing the reset
        // touches reads the commands back.
        MainConsole.Instance = new StubConsole();
        land.AddRegion(scene);
        var parcels = new List<ILandObject>();
        foreach (var spec in ResetSeeds())
        {
            var parcel = new LandObject(spec.Owner, false, scene);
            parcel.LandData.Name = spec.Name;
            parcel.LandData.GroupID = spec.Group;
            parcel.LandData.MusicURL = spec.Music;
            parcel.LandData.Flags = spec.Flags;
            var bitmap = new bool[4, 4];
            for (var x = spec.FirstColumn; x < spec.LastColumnExclusive; x++)
                for (var y = 0; y < 4; y++)
                    bitmap[x, y] = true;
            parcel.SetLandBitmap(bitmap);
            land.AddLandObject(parcel);
            parcels.Add(parcel);
        }
        return new FixtureWorld { Scene = scene, Land = land, Parcels = parcels };
    }

    /// <summary>The seeds, in the order AddLandObject gives them local ids 1 to 3.</summary>
    static ResetSeed[] ResetSeeds() =>
    [
        new()
        {
            Name = "West Band",
            Owner = new UUID("00000000-0000-4000-8000-0000000000a1"),
            Group = new UUID("00000000-0000-4000-8000-0000000000b1"),
            Music = "http://west.test/stream",
            Flags = 0x101,
            FirstColumn = 0,
            LastColumnExclusive = 1,
        },
        new()
        {
            Name = "Middle Band",
            Owner = new UUID("00000000-0000-4000-8000-0000000000a2"),
            Group = new UUID("00000000-0000-4000-8000-0000000000b2"),
            Music = "http://middle.test/stream",
            Flags = 0x202,
            FirstColumn = 1,
            LastColumnExclusive = 2,
        },
        new()
        {
            Name = "East Band",
            Owner = new UUID("00000000-0000-4000-8000-0000000000a3"),
            Group = new UUID("00000000-0000-4000-8000-0000000000b3"),
            Music = "",
            Flags = 0x404,
            FirstColumn = 2,
            LastColumnExclusive = 4,
        },
    ];

    /// <summary>
    /// Installs the stub <c>m_application</c> the reset cases need: the field is
    /// null on an uninitialised plugin, and <c>XmlRpcResetLand</c> writes
    /// through <c>m_application.SceneManager.ForEachScene</c> (2291). A real
    /// <c>SceneManager</c> holding the fixture's scene answers that walk — the
    /// same class the region's own host installs — and a proxy for the interface
    /// answers the one property the method reads; any other member throws, so an
    /// unnoticed dependency cannot pass silently.
    /// </summary>
    static void InstallResetApplication(object plugin, Scene scene)
    {
        var manager = new SceneManager();
        manager.Add(scene);
        var application = SceneProxy.For<OpenSim.Region.Framework.Interfaces.IOpenSimBase>(
            (method, args) => method switch
            {
                "get_SceneManager" => manager,
                _ => throw new NotSupportedException(
                    $"IOpenSimBase.{method} is not part of the reset fixture"),
            });
        typeof(RemoteAdminPlugin)
            .GetField("m_application", BindingFlags.Instance | BindingFlags.NonPublic)
            .SetValue(plugin, application);
    }

    /// <summary>
    /// <c>UUID.TryParse</c>'s acceptance over the spellings the reset cases and
    /// Ferroan's port meet, recorded from the pinned
    /// <c>UtopiaSkye.OpenMetaverse</c> 1.2.9 itself: the text, whether it
    /// parsed, and the parsed id's <c>ToString()</c>.
    /// </summary>
    static JsonArray UuidProbes()
    {
        var array = new JsonArray();
        foreach (var text in new[]
        {
            ResetGroup,
            ResetGroup.ToUpperInvariant(),
            "000000000000400080000000000000c1",
            " " + ResetGroup + " ",
            ResetGroup + " ",
            ResetGroup + "\t",
            "\t" + ResetGroup,
            ResetGroup + "x",
            "000000000000400080000000000000c10",
            "{" + ResetGroup + "}",
            "urn:uuid:" + ResetGroup,
            "",
            " ",
            "not-a-uuid",
            "00000000-0000-4000-8000-0000000000c",
            "0000000-0000-4000-8000-0000000000c1",
            "zzzzzzzz-zzzz-4zzz-8zzz-zzzzzzzzzzzz",
            "00000000-0000-0000-0000-000000000000",
        })
        {
            var entry = new JsonObject { ["text"] = text };
            if (UUID.TryParse(text, out var id))
            {
                entry["parsed"] = true;
                entry["value"] = id.ToString();
            }
            else
            {
                entry["parsed"] = false;
            }
            array.Add(entry);
        }
        return array;
    }

    /// <summary>
    /// <c>UInt32.TryParse</c>'s acceptance over the same faces, under the fixed
    /// en-US culture: the text, whether it parsed, and the value.
    /// </summary>
    static JsonArray U32Probes()
    {
        var array = new JsonArray();
        foreach (var text in new[]
        {
            "0",
            "5",
            "+5",
            "-0",
            "-00",
            "-1",
            " 5 ",
            "5 ",
            " 5",
            "5\0",
            "5 \0",
            "\05",
            "5\0 ",
            "5.5",
            ".5",
            "5.",
            "0x10",
            "1,024",
            "4294967295",
            "4294967296",
            "99999999999999999999",
            "\u0661\u0662\u0663",
            "\uff11\uff12\uff13",
            "",
            " ",
            "+",
            "-",
            "1e3",
            "1_0",
            "\u00a05",
            "5\u00a0",
        })
        {
            var entry = new JsonObject { ["text"] = text };
            if (uint.TryParse(text, out var value))
            {
                entry["parsed"] = true;
                entry["value"] = (long)value;
            }
            else
            {
                entry["parsed"] = false;
            }
            array.Add(entry);
        }
        return array;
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

static class SourceExtensions
{
    public static int CountNewlines(this string text)
    {
        var count = 0;
        foreach (var c in text)
            if (c == '\n')
                count++;
        return count;
    }
}

/// <summary>
/// The fixture world: the pinned scene, the pinned land module its
/// <c>LandChannel</c> answers with, and the three seeded parcels.
/// </summary>
sealed class FixtureWorld
{
    public Scene Scene { get; init; }
    public LandManagementModule Land { get; init; }
    public List<ILandObject> Parcels { get; init; }
}

/// <summary>One seeded parcel: the fields the world gives it and the cells it covers.</summary>
sealed class ResetSeed
{
    public string Name { get; init; }
    public UUID Owner { get; init; }
    public UUID Group { get; init; }
    public string Music { get; init; }
    public uint Flags { get; init; }
    /// <summary>First four-metre cell column the parcel covers.</summary>
    public int FirstColumn { get; init; }
    /// <summary>One past the last cell column it covers.</summary>
    public int LastColumnExclusive { get; init; }
}

/// <summary>
/// The console <c>LandManagementModule.RegisterCommands</c> adds its two land
/// commands to: the stock host installs <c>MainConsole.Instance</c> at startup
/// and the fixture is not the host, so a stub stands in. Nothing the reset
/// touches reads a command back, so every member is a no-op or a default.
/// </summary>
sealed class StubCommands : ICommands
{
    public void FromXml(XmlElement root, CommandDelegate fn) => throw new NotSupportedException("the fixture never reads command XML");
    public List<string> GetHelp(string[] cmd) => new List<string>();
    public void AddCommand(string module, bool shared, string command, string help, string longhelp, CommandDelegate fn) { }
    public void AddCommand(string module, bool shared, string command, string help, string longhelp, string descriptivehelp, CommandDelegate fn) { }
    public bool HasCommand(string command) => false;
    public string[] FindNextOption(string[] command, bool term) => new string[0];
    public string[] Resolve(string[] command) => command;
    public XmlElement GetXml(XmlDocument doc) => throw new NotSupportedException("the fixture never writes command XML");
}

/// <summary>The <see cref="ICommandConsole"/> half of the console stub.</summary>
sealed class StubConsole : ICommandConsole
{
    private readonly StubCommands m_commands = new StubCommands();

    public event OnOutputDelegate OnOutput;
    public ICommands Commands => m_commands;
    public string DefaultPrompt { get; set; } = "> ";
    public IScene ConsoleScene { get; set; }
    public void Output(string format) { }
    public void Output(string format, params object[] components) { }
    public string Prompt(string p) => "";
    public string Prompt(string p, string def) => def;
    public string Prompt(string p, List<char> excludedCharacters) => "";
    public string Prompt(string p, string def, List<char> excludedCharacters, bool echo = true) => def;
    public string Prompt(string prompt, string defaultresponse, List<string> options) => defaultresponse;
    public void Prompt() { }
    public void RunCommand(string cmd) { }
    public string ReadLine(string p, bool isCommand, bool e) => "";
    public void WriteLine(string s) { }
    public void ReadConfig(IConfigSource configSource) { }
    public void SetCntrCHandler(OnCntrCCelegate handler) { }
}

/// <summary>
/// The log factory the reset cases install through
/// <c>LoggerProvider.LoggerFactory</c>. The plugin's static <c>m_log</c> is a
/// <c>DeferredLogger</c>, which rebinds whenever the factory is swapped, so
/// installing this before the cases run captures the lines the method writes
/// and nothing before.
/// </summary>
sealed class CapturingLoggerFactory : ILoggerFactory
{
    public List<string> Lines { get; } = new List<string>();

    public ILogger CreateLogger(string categoryName) => new CapturingLogger(this);

    public void AddProvider(ILoggerProvider provider) { }

    public void Dispose() { }
}

/// <summary>One capturing logger: every rendered line lands in the factory's list.</summary>
sealed class CapturingLogger : ILogger
{
    private readonly CapturingLoggerFactory m_factory;

    public CapturingLogger(CapturingLoggerFactory factory)
    {
        m_factory = factory;
    }

    public IDisposable BeginScope<TState>(TState state) where TState : notnull => new NoScope();

    // `LogLevel` is qualified: the referenced xmlrpc.dll carries a
    // `Nwc.XmlRpc.LogLevel` of its own, and the bare name is ambiguous between
    // the two.
    public bool IsEnabled(Microsoft.Extensions.Logging.LogLevel logLevel) => true;

    public void Log<TState>(
        Microsoft.Extensions.Logging.LogLevel logLevel,
        EventId eventId,
        TState state,
        Exception exception,
        Func<TState, Exception, string> formatter)
    {
        m_factory.Lines.Add(formatter(state, exception));
    }

    private sealed class NoScope : IDisposable
    {
        public void Dispose() { }
    }
}

/// <summary>
/// The minimal <c>DispatchProxy</c> the reset fixture's <c>m_application</c>
/// stands on: the members the code under test reads answer by name, everything
/// else throws, so an unnoticed dependency cannot pass silently. Not sealed —
/// <c>DispatchProxy.Create</c> generates a subclass of this type at runtime,
/// and a sealed type is refused with an <c>ArgumentException</c> on the first
/// call.
/// </summary>
public class SceneProxy : DispatchProxy
{
    private Func<string, object[], object> m_read;

    /// <summary>Builds the proxy; <paramref name="read"/> answers each member by name.</summary>
    public static T For<T>(Func<string, object[], object> read) where T : class
    {
        var proxy = Create<T, SceneProxy>();
        ((SceneProxy)(object)proxy).m_read = read;
        return proxy;
    }

    protected override object Invoke(MethodInfo method, object[] args) => m_read(method.Name, args);
}