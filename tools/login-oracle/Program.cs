// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Collections;
using System.Globalization;
using System.Net;
using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Xml;
using Nini.Config;
using Nwc.XmlRpc;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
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
///
/// Q36a extends the recording with every reply class the login wire layer
/// answers: the eight <c>LLFailedLoginResponse</c> statics through both
/// serializers, the two handler failures (XML-RPC and LLSD), the
/// <c>set_login_level</c> parse faults, the cast and missing-parameter
/// faults, the not-found fault with the assembly's own error code, a type
/// probe of the deserializer's CLR mapping, the double grammar, the double
/// spellings and the string rows, the forwarded-for address
/// cases, the credential-rule cases, the param count's effect on the three
/// values <c>BaseHttpServer</c> appends, and the LLSD login form (input bytes,
/// arguments, reply bytes, and the missing-key exception).
/// </summary>
static class Program
{
    /// <summary>The fixed caller address the recordings carry.</summary>
    const string CallerAddress = "192.0.2.10";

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

        // BaseHttpServer.HandleRequest sets the en-US culture before it
        // dispatches, and every ToString() in the recordings follows it.
        Culture.SetCurrentCulture();

        // The runtime version is host-local metadata: the recordings
        // compare behaviour, not the toolchain, so it is named in the run
        // log and deliberately not written into a byte-compared fixture.
        Console.WriteLine("login: oracle runtime " + Environment.Version);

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
        Extend(outputs, revision);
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
        var caller = new IPEndPoint(IPAddress.Parse(CallerAddress), 50000);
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

    #region Q36a reply classes

    /// <summary>The eight statics, kebab-named as their fixture files are.</summary>
    static readonly (string Name, LLFailedLoginResponse Reply)[] FailedStatics =
    [
        ("user-problem", LLFailedLoginResponse.UserProblem),
        ("grid-problem", LLFailedLoginResponse.GridProblem),
        ("inventory-problem", LLFailedLoginResponse.InventoryProblem),
        ("dead-region-problem", LLFailedLoginResponse.DeadRegionProblem),
        ("login-blocked-problem", LLFailedLoginResponse.LoginBlockedProblem),
        ("unverified-account-problem", LLFailedLoginResponse.UnverifiedAccountProblem),
        ("already-logged-in-problem", LLFailedLoginResponse.AlreadyLoggedInProblem),
        ("internal-error", LLFailedLoginResponse.InternalError),
    ];

    /// <summary>
    /// Every recorded reply class: the eight statics through both
    /// serializers, the two handler failures, the parse, cast and
    /// parameter faults, the not-found fault, the deserializer's type
    /// mapping, the address and credential rules, and the LLSD login form.
    /// </summary>
    static void Extend(SortedDictionary<string, byte[]> outputs, string revision)
    {
        // The eight LLFailedLoginResponse statics, through ToHashtable over
        // XML-RPC and through ToOSDMap over LLSD XML (LLLoginResponse.cs
        // 96-114), each serialized the way BaseHttpServer serializes it.
        foreach (var (name, reply) in FailedStatics)
        {
            outputs[$"failed-{name}.xml"] = Serialize(
                new XmlRpcResponse { Value = reply.ToHashtable() });
            outputs[$"failed-{name}.llsd"] = OSDParser.SerializeLLSDXmlBytes(reply.ToOSDMap());
        }

        // FailedXMLRPCResponse (LLLoginHandlers.cs 284-295): the real
        // handler, a request without `first`.
        var credentials = Drive(Call("login_to_simulator", Param(Str("last", "Resident"))),
            new RecordingLoginService(), false, null, "login_to_simulator");
        outputs["failed-credentials-xmlrpc.xml"] = credentials;

        // FailedOSDResponse (297-306): the real LLSD handler, a map without
        // `first`, serialized as HandleLLSDLogin's caller serializes it.
        outputs["failed-credentials-llsd.llsd"] = LlsdFailedCredentials();

        // HandleXMLRPCSetLoginLevel's Int32.Parse (171): junk and overflow
        // both answer the BaseHttpServer fault (1247-1258) with the real
        // exception text. The third case settles the group separator:
        // Int32.Parse's default NumberStyles.Integer excludes thousands, so
        // "1,000" records the FormatException like junk does - a parser
        // that accepted separators would reach SetLevel and record the
        // recorder's NotSupportedException fault instead.
        outputs["fault-set-login-level.xml"] = SetLoginLevelFault("not-a-level");
        outputs["fault-set-login-level-overflow.xml"] = SetLoginLevelFault("99999999999999");
        outputs["fault-set-login-level-groups.xml"] = SetLoginLevelFault("1,000");
        // The FormatException's quoted text: padded, so a parser that
        // quotes the trimmed string differs from the runtime's.
        outputs["fault-set-login-level-padded.xml"] = SetLoginLevelFault(" junk ");
        // The level's white set is the parser's own: U+00A0 is not white
        // to Int32.Parse (the Q36a probe ran the matrix over it), so the
        // NBSP-padded level faults quoting the original, NBSP and all.
        outputs["fault-set-login-level-nbsp.xml"] = SetLoginLevelFault("\u00A05");
        // The writer's escapes: a level carrying the entities, a tab, a
        // carriage return, a line feed and a vertical tab - as the
        // character references and raw characters the wire carries, which
        // the probe recorded the reader decoding and keeping - faults
        // with all of them in the message, and the serializer writes what
        // the probe recorded: the entities, raw CR/TAB/LF and &#xB; for
        // the control.
        outputs["fault-set-login-level-escapes.xml"] = SetLoginLevelFault("&amp;\t&lt;&gt;\r\n&#11;");
        // The remaining forbidden controls and DEL, recorded whole: NUL,
        // backspace, form feed and unit separator become the uppercase hex
        // references, and DEL, legal in XML 1.0 content, goes raw, as the
        // serializer probe recorded both halves.
        outputs["fault-set-login-level-escapes-controls.xml"] =
            SetLoginLevelFault("&#0;&#8;&#12;&#31;" + (char)0x7F);
        // A whitespace-only level deserializes to null (request-types.json's
        // sp member), so the handler's null check answers the failure hash
        // instead of any fault.
        outputs["reply-set-login-level-blank.xml"] = SetLoginLevelFault(" ");
        // The successful SetLevel: the handler wraps the service's
        // Hashtable (175-180) and the serializer writes the real
        // service's success value - the bool `true` at LLLoginService.cs
        // 350 - as the wire's own spelling.
        outputs["reply-set-login-level.xml"] = Drive(
            Call("set_login_level", Param(
                Str("first", "Fixture") + Str("last", "Resident") +
                Str("passwd", "pw") + Str("level", "2"))),
            new RecordingLoginService(), false, null, "set_login_level");

        // The serializer's double spellings, byte for byte: the probe's
        // boundary rows (fixed through 1e16, exponent past it and below
        // -5), the range's ends, the subnormals, the repeated fraction
        // and the three specials, in the ordinal order that pins them.
        // The one double whose two shortest spellings tie is left out;
        // docs/found/Q36a.md records it.
        outputs["reply-doubles.xml"] = Serialize(new XmlRpcResponse { Value = DoublesTable() });

        // The (Hashtable) cast at 57 and the Params[0] index at 57: both
        // throw to the same fault.
        outputs["fault-login-bad-param.xml"] = Drive(
            Call("login_to_simulator", "<param><value><string>oops</string></value></param>"),
            new RecordingLoginService(), false, null, "login_to_simulator");
        outputs["fault-login-no-params.xml"] = Drive(
            Call("login_to_simulator", ""),
            new RecordingLoginService(), false, null, "login_to_simulator");

        // The not-found fault, with the assembly's own error code
        // (BaseHttpServer.cs 1264-1268).
        var notFound = new XmlRpcResponse();
        notFound.SetFault(XmlRpcErrorCodes.SERVER_ERROR_METHOD, "Requested method [no_such_method] not found");
        outputs["fault-method-not-found.xml"] = Serialize(notFound);

        // The deserializer's CLR mapping, member by member.
        var (typesXml, typesJson) = TypeProbe(revision);
        outputs["request-types.xml"] = typesXml;
        outputs["request-types.json"] = Encoding.UTF8.GetBytes(typesJson + "\n");

        // The deserializer's double grammar, text by text: the value the
        // pinned deserializer produced or the exception it threw, with
        // the character references the body carried. The comma-grouped
        // thousands are the deviation Ferroan's arm records, not matches.
        outputs["request-doubles.json"] =
            Encoding.UTF8.GetBytes(DoubleGrammar(revision) + "\n");

        // The deserializer's string rows, text by text: the CLR string
        // each <string> member produced as the hex of its UTF-8 bytes, or
        // the null a whitespace-only member maps to. The literal CR and
        // CRLF rows are the parity claim: the pinned reader performs no
        // end-of-line normalisation.
        outputs["request-strings.json"] =
            Encoding.UTF8.GetBytes(StringGrammar(revision) + "\n");

        // The deserializer's integer and boolean grammar, text by text:
        // the CLR type and value each arm produced, or the exception it
        // threw. Both arms run one parser, so every text is recorded under
        // <i4>, <int> and <boolean> alike, and the type is recorded beside
        // the value so an Int32 42 and a String "42" cannot be confused.
        outputs["request-integers.json"] =
            Encoding.UTF8.GetBytes(IntegerGrammar(revision) + "\n");

        // The first param's shape against both registered methods: the nil
        // the pin's cast accepts and then null-checks, the scalars, the date
        // and the array the cast refuses, and a struct as the control. The
        // reply is the serialized bytes the wire carries, so the fault text
        // the cast throws is recorded beside the shape that threw it.
        outputs["request-first-params.json"] =
            Encoding.UTF8.GetBytes(FirstParamGrammar(revision) + "\n");

        // The param count's effect on the three appended values: what
        // Params[0] and Params[3] hold as the wire carries none, one, two,
        // three, four or five params, marked or not, the header present on
        // the rows that tell a fourth param and the header apart.
        outputs["request-appended-params.json"] =
            Encoding.UTF8.GetBytes(AppendedParamGrammar(revision) + "\n");

        // The Nini Core tolerance the connector's reads run through: the
        // pinned reader's own trimming beside what GetBoolean and GetInt
        // answered or threw, so the rule open.rs reproduces rests on this
        // recording and not on a probe.
        outputs["request-nini.json"] =
            Encoding.UTF8.GetBytes(NiniGrammar(revision) + "\n");

        // The forwarded-for and classification rules (59-71).
        outputs["request-addresses.json"] =
            Encoding.UTF8.GetBytes(AddressCases(revision) + "\n");

        // The credential rule (89-105) and the scope_id UUID (108-109).
        outputs["request-credentials.json"] =
            Encoding.UTF8.GetBytes(CredentialCases(revision, credentials) + "\n");

        // The LLSD login form: input, arguments, reply, and the exceptions
        // the direct indexing (220-221) throws to BaseHttpServer's catch.
        var llsd = LlsdForm(revision);
        outputs["request-llsd.xml"] = llsd.Request;
        outputs["request-llsd.json"] = Encoding.UTF8.GetBytes(llsd.Json + "\n");
        outputs["reply-llsd.xml"] = llsd.Reply;
    }

    /// <summary>Build a methodCall around one param's inner XML.</summary>
    static string Call(string method, string paramXml) =>
        "<?xml version=\"1.0\"?><methodCall><methodName>" + method +
        "</methodName><params>" + paramXml + "</params></methodCall>";

    static string Param(string memberXml) =>
        "<param><value><struct>" + memberXml + "</struct></value></param>";

    /// <summary>One `<param>` around any value's inner XML.</summary>
    static string Value(string xml) => "<param><value>" + xml + "</value></param>";

    static string Str(string name, string value) =>
        $"<member><name>{name}</name><value><string>{value}</string></value></member>";

    static string Nil(string name) =>
        $"<member><name>{name}</name><value><nil/></value></member>";

    /// <summary>
    /// Drive the real XML-RPC handler with one body and record what it
    /// answers: the serialized reply, or the fault BaseHttpServer would
    /// write when the handler throws.
    /// </summary>
    static byte[] Drive(string body, RecordingLoginService service, bool proxy, string xff, string method) =>
        DriveParams(body, service, proxy, xff, false, method);

    /// <summary>
    /// The same drive with the caller's CLR type chosen.
    /// <c>BaseHttpServer.HandleXmlRpcRequests</c> appends three values after
    /// the wire params before it dispatches a registered method (1218-1233):
    /// the caller, <c>request.Url</c> and the <c>X-Forwarded-For</c> header.
    /// The caller is what <c>ScriptRequestEndPoint.Of</c> answers for the
    /// request - a <c>ScriptRequestEndPoint</c> when it carried the
    /// <c>X-SecondLife-Shard</c> marker, the connection's own
    /// <c>IPEndPoint</c> otherwise (ScriptRequestEndPoint.cs 47-53) - and it
    /// is also the handler's second argument (1247). A handler's
    /// <c>Params[0]</c> and <c>Params[3]</c> therefore move with the wire's
    /// param count.
    /// </summary>
    static byte[] DriveParams(string body, RecordingLoginService service, bool proxy, string xff, bool marked, string method)
    {
        XmlRpcRequest request;
        using (var reader = new StreamReader(new MemoryStream(Encoding.UTF8.GetBytes(body)), Encoding.UTF8))
            request = (XmlRpcRequest)new XmlRpcRequestDeserializer().Deserialize(reader);
        if (request.Params.Count > 0 && request.Params[0] is Hashtable table)
            service.Capture(table);
        var peer = new IPEndPoint(IPAddress.Parse(CallerAddress), 50000);
        var caller = marked ? new ScriptRequestEndPoint(peer) : peer;
        request.Params.Add(caller); // Param[1]
        request.Params.Add(new Uri("http://192.0.2.1:9000/")); // Param[2]
        request.Params.Add(xff); // Param[3]
        try
        {
            var handlers = new LLLoginHandlers(service, proxy);
            return method == "set_login_level"
                ? Serialize(handlers.HandleXMLRPCSetLoginLevel(request, caller))
                : Serialize(handlers.HandleXMLRPCLogin(request, caller));
        }
        catch (Exception e)
        {
            var response = new XmlRpcResponse();
            response.SetFault(-32603,
                $"Requested method [{method}] from {CallerAddress} threw exception: {e.Message}");
            return Serialize(response);
        }
    }

    static byte[] SetLoginLevelFault(string level) => Drive(
        Call("set_login_level", Param(
            Str("first", "Fixture") + Str("last", "Resident") +
            Str("passwd", "pw") + Str("level", level))),
        new RecordingLoginService(), false, null, "set_login_level");

    /// <summary>
    /// The doubles the write-side recording carries: the round-one
    /// probe's spellings, the boundary the round-four probe settled,
    /// the range's ends, the subnormals, the repeated fraction and the
    /// three specials.
    /// </summary>
    static Hashtable DoublesTable()
    {
        double[] values =
        {
            1.5, 3.0, 0.0, -0.0, 0.1, 1.0 / 3.0, 123456789.123456789,
            1e14, 1e15, 1e16, 1e17, 1e18, 1e20,
            9.999999999999999e14, 1.2345678901234567e15,
            123456789012345.6, 1234567890123456.75, 9007199254740992.0, 18014398509481984.0,
            1e-4, 1e-5, 5e-5, 1.5e-5, 9.99e-5, 1e-6, -2.5e-7, -1e-5,
            1e-100, 1e100, -1e100, 1e308, -1e308,
            1e-323, 5e-324, 0.000123, 1234.5678,
            double.MinValue, double.MaxValue,
            double.PositiveInfinity, double.NegativeInfinity, double.NaN,
        };
        var table = new Hashtable();
        for (var i = 0; i < values.Length; i++)
            table["d" + i.ToString("00")] = values[i];
        return table;
    }

    /// <summary>
    /// Q36a round four's grammar recording: every double text through
    /// the pinned deserializer, the value or the exception each
    /// answers, and the character references the body carried. The rows
    /// are the probes' own: the parser's white and its NUL tail, the
    /// comma-grouped thousands, the overflow and underflow, the words,
    /// the forms and the refusals.
    /// </summary>
    static string DoubleGrammar(string revision)
    {
        char tab = (char)0x09, cr = (char)0x0D, nul = (char)0x00, nbsp = (char)0xA0;
        string[] inputs =
        {
            "1.5",
            " 1.5 ",
            "" + tab + "1.5" + cr,
            "" + nbsp + "1.5",
            "1.5" + nbsp,
            "1,5",
            "1,000.5",
            "1,55",
            "12,345",
            "1,23,45",
            "-1,5",
            "1,5e2",
            "1e400",
            "1e-400",
            "Infinity",
            "-Infinity",
            "infinity",
            "nAn",
            "inf",
            "+inf",
            "-inf",
            "INF",
            "+Infinity",
            "-Infinity",
            "INFINITY",
            "NaN",
            "+NaN",
            "-NaN",
            ".5",
            "5.",
            "+1.5",
            "1.5" + cr,
            "0x10",
            "$5",
            "1 000.5",
            "",
            "1.5" + nul,
            "1.5" + nul + " ",
            "1.5" + nul + nul,
            "1.5" + nul + "7",
        };
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The value XmlRpcRequestDeserializer produced for each <double> text, or the exception it threw, and the character references the body carried. The comma-grouped thousands the pinned parse reads are the deviation Ferroan's arm records, not matches.");
            json.WriteStartArray("cases");
            foreach (var input in inputs)
            {
                var xml = EncodeGrammarCase(input);
                var body = "<methodCall><methodName>m</methodName><params><param><value><double>"
                    + xml + "</double></value></param></params></methodCall>";
                json.WriteStartObject();
                json.WriteString("input", input);
                json.WriteString("xml", xml);
                try
                {
                    using var ms = new MemoryStream(Encoding.UTF8.GetBytes(body));
                    var request = (XmlRpcRequest)new XmlRpcRequestDeserializer()
                        .Deserialize(new StreamReader(ms, Encoding.UTF8));
                    var value = request.Params.Count > 0 ? request.Params[0] : null;
                    json.WriteString("value", Convert.ToString(value, CultureInfo.InvariantCulture));
                }
                catch (Exception e)
                {
                    json.WriteString("exception", e.GetType().Name + ": " + e.Message);
                }
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>The character references a grammar text needs in the body:
    /// the controls the reader refuses raw and the structural characters,
    /// everything else as written. Every grammar recording shares it, so a
    /// reference decodes the same way in each.</summary>
    static string EncodeGrammarCase(string text)
    {
        var sb = new StringBuilder();
        foreach (var c in text)
        {
            if (c == '&') sb.Append("&amp;");
            else if (c == '<') sb.Append("&lt;");
            else if (c == '>') sb.Append("&gt;");
            else if (c < 0x20) sb.Append("&#" + ((int)c) + ";");
            else sb.Append(c);
        }
        return sb.ToString();
    }

    /// <summary>The deserializer's string rows, text by text: the CLR
    /// string each <c>&lt;string&gt;</c> member produced, as the hex of its
    /// UTF-8 bytes, or the null a whitespace-only member maps to. The
    /// literal CR and CRLF rows are the parity claim
    /// <c>request-strings.json</c> backs: the pinned reader performs no
    /// end-of-line normalisation, and a character reference arrives as the
    /// character it names. The whitespace-only rows map the null rule's
    /// extent: the ASCII controls one by one, and one representative of
    /// every Unicode white class the Rust reader would otherwise accept,
    /// with the NUL row the control that is not white.</summary>
    static string StringGrammar(string revision)
    {
        char tab = (char)0x09, cr = (char)0x0D, lf = (char)0x0A, nbsp = (char)0xA0;
        string[] inputs =
        {
            "A" + cr + "b",
            "C" + cr + lf + "D",
            "L" + lf + "in",
            "a" + tab + "b",
            "E&#13;F&#11;G",
            " " + cr + " ",
            "caf\u00E9 \u2028x",
            nbsp + "x" + nbsp,
            "\u00A0",
            "\u2028",
            "\u3000",
            "\u0085",
            "\u0000",
            "\u0009",
            "\u000A",
            "\u000B",
            "\u000C",
            "\u000D",
            "\u1680",
            "\u2000",
            "\u2029",
            "\u202F",
            "\u205F",
        };
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The value XmlRpcRequestDeserializer produced for each <string> member, as the hex of its UTF-8 bytes, or the null a whitespace-only member maps to, and the character references the body carried. The literal CR and CRLF rows are the parity claim: the pinned reader performs no end-of-line normalisation. The whitespace-only rows map the null rule's extent: the ASCII controls one by one and one representative of every Unicode white class, with the NUL row the control that is not white.");
            json.WriteStartArray("cases");
            foreach (var input in inputs)
            {
                var xml = EncodeStringCase(input);
                var body = "<methodCall><methodName>m</methodName><params><param><value><struct>"
                    + "<member><name>k</name><value><string>" + xml + "</string></value></member>"
                    + "</struct></value></param></params></methodCall>";
                json.WriteStartObject();
                json.WriteString("input", input);
                json.WriteString("xml", xml);
                using var ms = new MemoryStream(Encoding.UTF8.GetBytes(body));
                var request = (XmlRpcRequest)new XmlRpcRequestDeserializer()
                    .Deserialize(new StreamReader(ms, Encoding.UTF8));
                var value = request.Params.Count > 0 ? request.Params[0] : null;
                var member = value as Hashtable != null ? ((Hashtable)value)["k"] : value;
                if (member is string str)
                {
                    json.WriteString("type", "System.String");
                    json.WriteString("value", Convert.ToHexString(Encoding.UTF8.GetBytes(str)));
                }
                else
                {
                    json.WriteString("type", member?.GetType().FullName ?? "null");
                }
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>The body text a string row carries: the structural
    /// characters escaped, everything else - the literal CR, LF and TAB the
    /// rows are about - as written. The recorded inputs carry no bare
    /// ampersand: the character-reference row means its ampersands raw,
    /// and an escaped one would decode to the literal text. The NUL is the
    /// exception: the controls XML 1.0 forbids raw (NUL, VT, FF and the
    /// rest below 0x20 but tab, CR and LF) ride as decimal references, the
    /// form the controls fixture proved the reader accepts.</summary>
    static string EncodeStringCase(string text)
    {
        var sb = new StringBuilder();
        foreach (var c in text)
        {
            if (c == '<') sb.Append("&lt;");
            else if (c == '>') sb.Append("&gt;");
            else if (c < 0x20 && c != '\t' && c != '\r' && c != '\n')
                sb.Append("&#" + ((int)c) + ";");
            else sb.Append(c);
        }
        return sb.ToString();
    }
    /// <summary>
    /// Q36a round fourteen's grammar recording: every text through the
    /// pinned deserializer's <c>&lt;i4&gt;</c>, <c>&lt;int&gt;</c> and
    /// <c>&lt;boolean&gt;</c> arms, the CLR type and value each answers or
    /// the exception it threw, and the character references the body
    /// carried. These are the rows round two's probe read and no committed
    /// fixture carried, the class of claim this item retracted three times
    /// for <c>&lt;double&gt;</c> because no recording stood behind it: the
    /// parser's white set and its NUL tail, the sign, the digits, the group
    /// separator, the hex and currency refusals, the i32 range at both ends,
    /// the empty element, and the boolean arm's 0 and 1 against every other
    /// integer and every word-bool.
    /// </summary>
    static string IntegerGrammar(string revision)
    {
        char tab = (char)0x09, cr = (char)0x0D, lf = (char)0x0A, nul = (char)0x00;
        char vt = (char)0x0B, ff = (char)0x0C, soh = (char)0x01;
        char nbsp = (char)0xA0, nel = (char)0x85, ideo = (char)0x3000;
        string[] inputs =
        {
            "42",
            " 42 ",
            " 2 ",
            "" + tab + "42" + cr,
            "" + lf + "42",
            "" + vt + "42",
            "" + ff + "42",
            "" + nbsp + "42",
            "" + nel + "42",
            "" + ideo + "42",
            "" + soh + "42",
            "+42",
            "+2",
            "-42",
            "007",
            "02",
            "0",
            "1",
            "2",
            "-1",
            "-0",
            "00",
            "7",
            "0x10",
            "$5",
            "1,5",
            "1 000",
            "",
            " ",
            "" + tab + tab,
            "42" + nul,
            "42" + nul + " ",
            "" + nul + " " + "42",
            "2147483647",
            "2147483648",
            "-2147483648",
            "-2147483649",
            "99999999999999",
            "32767",
            "32768",
            "-32768",
            "-32769",
            "true",
            "false",
            "True",
        };
        string[] members = { "i4", "int", "boolean" };
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The CLR type and value XmlRpcRequestDeserializer produced for each <i4>, <int> and <boolean> text, or the exception it threw, and the character references the body carried. The two integer arms answer alike. The boolean arm's overflow rows name the narrower type it parses with, so every text is recorded under all three members and both ends of that range are carried.");
            json.WriteStartArray("cases");
            foreach (var member in members)
            {
                foreach (var input in inputs)
                {
                    var xml = EncodeGrammarCase(input);
                    var body = "<methodCall><methodName>m</methodName><params><param><value><"
                        + member + ">" + xml + "</" + member + "></value></param></params></methodCall>";
                    json.WriteStartObject();
                    json.WriteString("member", member);
                    json.WriteString("input", input);
                    json.WriteString("xml", xml);
                    try
                    {
                        using var ms = new MemoryStream(Encoding.UTF8.GetBytes(body));
                        var request = (XmlRpcRequest)new XmlRpcRequestDeserializer()
                            .Deserialize(new StreamReader(ms, Encoding.UTF8));
                        var value = request.Params.Count > 0 ? request.Params[0] : null;
                        json.WriteString("type", value?.GetType().FullName ?? "null");
                        json.WriteString("value", Convert.ToString(value, CultureInfo.InvariantCulture));
                    }
                    catch (Exception e)
                    {
                        json.WriteString("exception", e.GetType().Name + ": " + e.Message);
                    }
                    json.WriteEndObject();
                }
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>
    /// What each registered handler answers when the call's first param is
    /// not the Hashtable it casts to: the nil the cast accepts, the five
    /// scalar shapes and the array the cast refuses, and a struct that
    /// satisfies both credential rules as the control. BaseHttpServer
    /// appends the caller endpoint, the URI and the forwarded-for header, so
    /// Params[3] never runs off the end and every row below is the handler's
    /// own answer, not the dispatch's.
    /// </summary>
    static string FirstParamGrammar(string revision)
    {
        var shapes = new (string Label, string Xml)[]
        {
            ("nil", "<nil/>"),
            ("string", "<string>Fixture</string>"),
            ("i4", "<i4>7</i4>"),
            ("int", "<int>7</int>"),
            ("boolean", "<boolean>1</boolean>"),
            ("double", "<double>1.5</double>"),
            ("dateTime", "<dateTime.iso8601>20261210T09:05:07</dateTime.iso8601>"),
            ("array", "<array><data><value><string>a</string></value></data></array>"),
            ("struct", "<struct>" + Str("first", "Fixture") + Str("last", "Resident")
                + Str("passwd", "pw") + Str("level", "3") + "</struct>"),
        };
        string[] methods = { "login_to_simulator", "set_login_level" };
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The reply the real handler gives for each first-param shape, under both registered methods: the serialized methodResponse the wire carries, or the exception the recorder itself threw. A nil param is the one shape the pin's cast accepts and then null-checks, so it answers the failed reply; every other non-struct shape throws the cast, and the fault text names the runtime type the deserializer produced. The struct row satisfies both credential rules and drives the login service.");
            json.WriteStartArray("cases");
            foreach (var (label, shape) in shapes)
            {
                foreach (var method in methods)
                {
                    var body = Call(method, "<param><value>" + shape + "</value></param>");
                    json.WriteStartObject();
                    json.WriteString("shape", label);
                    json.WriteString("method", method);
                    json.WriteString("xml", body);
                    try
                    {
                        var reply = Drive(body, new RecordingLoginService(), false, null, method);
                        json.WriteString("reply", Encoding.UTF8.GetString(reply));
                        json.WriteNumber("reply_bytes", reply.Length);
                    }
                    catch (Exception e)
                    {
                        json.WriteString("exception", e.GetType().FullName + ": " + e.Message);
                    }
                    json.WriteEndObject();
                }
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>
    /// The param list <c>BaseHttpServer.HandleXmlRpcRequests</c> builds
    /// (1218-1233): the wire params, then the caller endpoint, the request
    /// URL and the <c>X-Forwarded-For</c> header. A handler's
    /// <c>Params[0]</c> and <c>Params[3]</c> therefore move with the wire's
    /// param count, and the <c>(string)</c> cast at LLLoginHandlers.cs 61
    /// names whatever the shift put at index 3 - a <c>System.Uri</c> for two
    /// params, the caller for three, the fourth wire param for four or more,
    /// which is why the header is then never read and a parsable fourth param
    /// becomes the recorded address. The caller is a
    /// <c>ScriptRequestEndPoint</c> when the request carried
    /// <c>X-SecondLife-Shard</c> (ScriptRequestEndPoint.cs 47-53), and a cast
    /// on it names that type instead of <c>System.Net.IPEndPoint</c>.
    ///
    /// Each row records the serialized reply under both registered methods,
    /// and beside it what the login service saw - the recorded address and
    /// the classified one - so a fourth param that changes the address is
    /// pinned by the value rather than described. The header is present on
    /// the four-param rows as well, which is what tells the two apart: the
    /// recorded address is the fourth param's, never the header's.
    /// </summary>
    static string AppendedParamGrammar(string revision)
    {
        // The struct satisfies both credential rules, so a call that reaches
        // the service drives it and the recording carries the address.
        string table = Param(
            Str("first", "Fixture") + Str("last", "Resident") +
            Str("passwd", "pw") + Str("level", "3"));
        string text(string value) => Value("<string>" + value + "</string>");
        string ignored = text("ignored");
        var cases = new (string Name, string[] Wire, bool Marked, string Xff, bool Proxy)[]
        {
            ("no-params", [], false, null, false),
            ("no-params-marked", [], true, null, false),
            ("one-param", [table], false, null, false),
            ("one-param-header", [table], false, "203.0.113.9", false),
            ("two-params", [table, ignored], false, null, false),
            // The cast at 61 runs before the requestData null check, so a nil
            // first param does not spare it: this row answers the URL's fault
            // where a handler that null-checked first, or that skipped the
            // read once the request data was null, would answer the failure.
            ("two-params-nil-first", [Value("<nil/>"), ignored], false, null, false),
            ("three-params", [table, ignored, ignored], false, null, false),
            ("three-params-marked", [table, ignored, ignored], true, null, false),
            ("four-params-ip", [table, ignored, ignored, text("203.0.113.7")], false, "203.0.113.9", false),
            ("four-params-ip-proxy", [table, ignored, ignored, text("203.0.113.7")], false, "203.0.113.9", true),
            ("four-params-not-an-address", [table, ignored, ignored, text("not-an-address")], false, "203.0.113.9", false),
            ("four-params-nil", [table, ignored, ignored, Value("<nil/>")], false, "203.0.113.9", false),
            ("four-params-whitespace", [table, ignored, ignored, text(" ")], false, "203.0.113.9", false),
            ("four-params-int", [table, ignored, ignored, Value("<i4>7</i4>")], false, "203.0.113.9", false),
            ("five-params-ip", [table, ignored, ignored, text("203.0.113.7"), ignored], false, null, false),
        };
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The reply the real handlers give as the wire param count moves the three values BaseHttpServer appends (1218-1233): the serialized methodResponse the wire carries, or the exception the recorder itself threw. Params[0] is the caller for a call whose wire carried none; Params[3] is the X-Forwarded-For header for one param, request.Url for two, the caller for three and the fourth wire param for four or more, so the (string) cast at 61 faults on System.Uri or on the caller's type, and a marked request's caller is a ScriptRequestEndPoint. The cast runs before the requestData null check, so two-params-nil-first faults on the URL where a null check first would answer the failure. The rows beside the reply are what the login service saw: service_calls, the recorded address, the address SetLevel received and the classified one, with the caller " + CallerAddress + ":50000.");
            json.WriteStartArray("cases");
            foreach (var (name, wire, marked, xff, proxy) in cases)
            {
                foreach (var method in new[] { "login_to_simulator", "set_login_level" })
                {
                    // One body and one service per row, so one method's
                    // drive cannot leave the other's recorded address.
                    var body = Call(method, string.Concat(wire));
                    var service = new RecordingLoginService();
                    var reply = DriveParams(body, service, proxy, xff, marked, method);
                    json.WriteStartObject();
                    json.WriteString("case", name);
                    json.WriteString("method", method);
                    json.WriteNumber("params", wire.Length);
                    json.WriteBoolean("marked", marked);
                    if (xff is null)
                        json.WriteString("xff", "null");
                    else
                        json.WriteString("xff", xff);
                    json.WriteBoolean("proxy", proxy);
                    json.WriteString("xml", body);
                    json.WriteString("reply", Encoding.UTF8.GetString(reply));
                    json.WriteNumber("reply_bytes", reply.Length);
                    json.WriteNumber("service_calls", service.Calls);
                    json.WriteString("client_ip", service.ClientIp);
                    json.WriteString("set_level_ip", service.LevelIp);
                    json.WriteString("viewer_source", service.ViewerSource);
                    json.WriteEndObject();
                }
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>
    /// The Nini Core tolerance the login connector's reads run through: the
    /// pinned <c>nini-core</c> reading an ini file this recorder writes, then
    /// <c>GetBoolean</c> and <c>GetInt</c> on the section
    /// <c>LLLoginServiceInConnector.ReadLocalServiceFromConfig</c> reads.
    /// <c>ServerBase</c> and <c>Util.LoadConfigFile</c> load Robust's ini
    /// through that reader, so the raw column - what the reader stored, after
    /// its own trimming - is recorded beside every verdict: the trim is half
    /// the rule, and <c>GetBoolean</c>'s half is the NUL strip and the alias
    /// table, which is why <c>on</c>, <c>1</c> and <c>yes</c> throw where the
    /// two words do not.
    /// </summary>
    static string NiniGrammar(string revision)
    {
        string[] bools =
        {
            "true", "TRUE", "True", "tRue", "false", "FALSE", "False", "fAlse",
            "on", "off", "yes", "no", "1", "0", "", " ", "  TRUE  ", "true\u00A0",
            "\u00A0true", "\ttrue", " true", "true ", "\u000Btrue", "\u000Ctrue",
            "t\u0000rue", "\u0000true", "true\u0000", "\u2000true", "\u3000true",
            "tru e", "2", "true,false",
            // The four the order of the two halves turns on. The reader trims
            // first and keeps the NUL, so white that becomes trailing or
            // leading only once GetBoolean strips the NUL is white the pin
            // never trims and its alias lookup never sees: the first three
            // answer a Boolean here and throw there. The fourth is the control
            // on the other side — the reader trims the trailing space while the
            // NUL is still last, so both halves agree and it reads.
            "true\u0000 ", "\u0000 true", "true \u0000", "true\t\u0000",
        };
        string[] ints =
        {
            "7", " 7 ", "5\u00A0", "7\u0000 ", "\u00007", "7\u00005", "1,000", "1 000",
            "42", "+42", "-1", "0", "2147483647", "2147483648", "-2147483648",
            "-2147483649", "", " ", "0x10", "7\u0000", "\u0000 7", "99999999999999",
            "007", "3.0", "7 ", " true", "\t9", "7\u00005 ",
        };
        // A name unique to this run, so the write below and the finally's
        // Delete touch only this invocation's own scratch file; a concurrent
        // generate, or a stale file from a killed run, cannot clobber or
        // delete it. The recorded content does not name the path, so the
        // fixtures are unchanged.
        var path = Path.Combine(
            Path.GetTempPath(),
            "q36a-login-nini-recording-" + Guid.NewGuid().ToString("N") + ".ini");
        var document = new StringBuilder();
        document.Append("[LoginService]\n");
        document.Append("LocalServiceModule = OpenSim.Server.Handlers.Login.LLLoginServiceInConnector\n");
        for (var i = 0; i < bools.Length; i++)
            document.Append("B").Append(i.ToString("00", CultureInfo.InvariantCulture)).Append(" = ").Append(bools[i]).Append('\n');
        for (var i = 0; i < ints.Length; i++)
            document.Append("I").Append(i.ToString("00", CultureInfo.InvariantCulture)).Append(" = ").Append(ints[i]).Append('\n');
        File.WriteAllText(path, document.ToString(), new UTF8Encoding(false));
        using var stream = new MemoryStream();
        try
        {
            var source = new IniConfigSource(path);
            var section = (ConfigBase)source.Configs["LoginService"];
            if (section == null)
                throw new InvalidOperationException("the reader dropped the section");
            using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
            {
                json.WriteStartObject();
                json.WriteString("revision", revision);
                json.WriteString("nini", typeof(IniConfigSource).Assembly.GetName().Version?.ToString() ?? "?");
                json.WriteString("note",
                    "What the pinned Nini Core reader stored and what GetBoolean and GetInt then answered, over the texts open.rs's reads run through. The raw column is the reader's own: it trims trailing white at Unicode width and a leading space or tab, and keeps a leading no-break space, VT, FF, the two spaces and every NUL, which is why the trim column and the verdict column differ. GetBoolean strips the NULs and resolves what is left against its alias table, so only the two words in any case reach a Boolean and everything else throws; GetInt runs Int32.Parse over the raw text, so a trailing NUL reads and a leading one, a separator, a hex or a fraction does not, and past the range throws Overflow rather than Format.");
                json.WriteStartArray("booleans");
                for (var i = 0; i < bools.Length; i++)
                {
                    var key = "B" + i.ToString("00", CultureInfo.InvariantCulture);
                    json.WriteStartObject();
                    json.WriteString("input", bools[i]);
                    json.WriteString("raw", section.Get(key) ?? "");
                    try
                    {
                        json.WriteBoolean("value", section.GetBoolean(key, false));
                    }
                    catch (Exception e)
                    {
                        json.WriteString("exception", e.GetType().Name + ": " + e.Message);
                    }
                    json.WriteEndObject();
                }
                json.WriteEndArray();
                json.WriteStartArray("integers");
                for (var i = 0; i < ints.Length; i++)
                {
                    var key = "I" + i.ToString("00", CultureInfo.InvariantCulture);
                    json.WriteStartObject();
                    json.WriteString("input", ints[i]);
                    json.WriteString("raw", section.Get(key) ?? "");
                    try
                    {
                        json.WriteNumber("value", section.GetInt(key, 0));
                    }
                    catch (Exception e)
                    {
                        json.WriteString("exception", e.GetType().Name + ": " + e.Message);
                    }
                    json.WriteEndObject();
                }
                json.WriteEndArray();
                json.WriteEndObject();
            }
        }
        finally
        {
            File.Delete(path);
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>The failed LLSD credentials reply, from the real handler.</summary>
    static byte[] LlsdFailedCredentials()
    {
        var map = new OSDMap();
        map["last"] = OSD.FromString("Resident");
        map["passwd"] = OSD.FromString("pw");
        var service = new RecordingLoginService();
        var handlers = new LLLoginHandlers(service, false);
        var caller = new IPEndPoint(IPAddress.Parse(CallerAddress), 50000);
        var reply = handlers.HandleLLSDLogin(map, caller);
        if (service.Calls != 0)
            throw new InvalidOperationException("the handler called the login service");
        return OSDParser.SerializeLLSDXmlBytes(reply);
    }

    /// <summary>
    /// A login request whose every member is one of the deserializer's
    /// value types, and the CLR type and ToString() each produced.
    /// </summary>
    static (byte[] Xml, string Json) TypeProbe(string revision)
    {
        var members =
            Str("s", "text") +
            "<member><name>empty</name><value><string></string></value></member>" +
            "<member><name>sp</name><value><string> </string></value></member>" +
            "<member><name>pad</name><value><string> a </string></value></member>" +
            "<member><name>bareempty</name><value></value></member>" +
            "<member><name>i</name><value><i4>42</i4></value></member>" +
            "<member><name>b1</name><value><boolean>1</boolean></value></member>" +
            "<member><name>b0</name><value><boolean>0</boolean></value></member>" +
            "<member><name>d</name><value><double>1.5</double></value></member>" +
            "<member><name>bin</name><value><base64>aGk=</base64></value></member>" +
            "<member><name>dt</name><value><dateTime.iso8601>20261210T09:05:07</dateTime.iso8601></value></member>" +
            Nil("n") +
            "<member><name>bare</name><value>plain</value></member>" +
            "<member><name>arr</name><value><array><data>" +
            "<value><string>x</string></value><value><i4>7</i4></value>" +
            "</data></array></value></member>" +
            "<member><name>st</name><value><struct>" +
            "<member><name>inner</name><value><string>y</string></value></member>" +
            "</struct></value></member>";
        var body = Call("login_to_simulator", Param(members));
        var service = new RecordingLoginService();
        Drive(body, service, false, null, "login_to_simulator");
        return (Encoding.UTF8.GetBytes(body), service.TypesJson(revision));
    }

    /// <summary>
    /// The recorded-versus-classified address rule: the X-Forwarded-For
    /// parameter with and without HasProxy, recorded as the two addresses
    /// the handler passed to the login service.
    /// </summary>
    static string AddressCases(string revision)
    {
        var cases = new (string Name, string Xff, bool Proxy)[]
        {
            ("no-header", null, false),
            ("header", "203.0.113.9", false),
            ("header-proxy", "203.0.113.9", true),
            ("no-header-proxy", null, true),
            ("garbage", "not-an-address", false),
            ("empty", "", false),
            ("list", "203.0.113.9, 198.51.100.1", false),
            ("ipv6", "::1", false),
            // The parse is the runtime's own IPAddress.Parse over the first
            // part as written, with no trim (Util.cs 3794-3799): every
            // padded form below is a parse failure, the handler logs the
            // warning and keeps the connection's own address.
            ("space", " ", false),
            ("padded", " 203.0.113.9", false),
            ("padded-trailing", "203.0.113.9 ", false),
            ("padded-both", " 203.0.113.9 ", false),
            ("padded-list", " 203.0.113.9, 198.51.100.1", false),
            ("tab", "\t203.0.113.9", false),
        };
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "Util.GetClientIPFromXFF takes the first comma-separated part as the recorded address (port 0); viewerSource is the classified address (LLLoginHandlers.cs 59-71). The parse is IPAddress.Parse over the first part as written - no trim - so a padded first part is a parse failure and the recorded address stays the caller's. The caller is " + CallerAddress + ":50000.");
            json.WriteStartArray("cases");
            foreach (var (name, xff, proxy) in cases)
            {
                var service = new RecordingLoginService();
                var body = Param(
                    Str("first", "Fixture") + Str("last", "Resident") + Str("passwd", "pw"));
                Drive(Call("login_to_simulator", body), service, proxy, xff, "login_to_simulator");
                json.WriteStartObject();
                json.WriteString("case", name);
                if (xff is null)
                    json.WriteString("xff", "null");
                else
                    json.WriteString("xff", xff);
                json.WriteBoolean("proxy", proxy);
                json.WriteString("client_ip", service.ClientIp);
                json.WriteString("viewer_source", service.ViewerSource);
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>
    /// The credential rule (89-105) and the scope_id UUID (108-109): each
    /// case records what the handler passed to the login service, the fault
    /// it threw to BaseHttpServer, or that it answered the failed reply.
    /// </summary>
    static string CredentialCases(string revision, byte[] failedBytes)
    {
        const string zero = "00000000-0000-0000-0000-000000000000";
        var cases = new (string Name, string Members)[]
        {
            ("passwd", Str("first", "Fixture") + Str("last", "Resident") + Str("passwd", "pw")),
            ("web-key", Str("first", "Fixture") + Str("last", "Resident") + Str("web_login_key", "abc123")),
            ("web-key-zero-dashed", Str("first", "Fixture") + Str("last", "Resident") + Str("web_login_key", zero)),
            ("web-key-zero-plain", Str("first", "Fixture") + Str("last", "Resident") + Str("web_login_key", "00000000000000000000000000000000")),
            ("web-key-empty", Str("first", "Fixture") + Str("last", "Resident") + Str("web_login_key", "")),
            ("web-key-and-passwd", Str("first", "Fixture") + Str("last", "Resident") + Str("passwd", "pw") + Str("web_login_key", "abc123")),
            ("no-first", Str("last", "Resident") + Str("passwd", "pw")),
            ("first-nil", Nil("first") + Str("last", "Resident") + Str("passwd", "pw")),
            ("last-nil", Str("first", "Fixture") + Nil("last") + Str("passwd", "pw")),
            ("passwd-nil", Str("first", "Fixture") + Str("last", "Resident") + Nil("passwd")),
            ("passwd-nil-and-web-key", Str("first", "Fixture") + Str("last", "Resident") + Nil("passwd") + Str("web_login_key", "abc123")),
            ("scope-garbage", Str("first", "Fixture") + Str("last", "Resident") + Str("passwd", "pw") + Str("scope_id", "not-a-uuid")),
            ("scope-plain-hex", Str("first", "Fixture") + Str("last", "Resident") + Str("passwd", "pw") + Str("scope_id", "00000000000000000000000000000001")),
            ("scope-braced", Str("first", "Fixture") + Str("last", "Resident") + Str("passwd", "pw") + Str("scope_id", "{" + zero + "}")),
            // A whitespace-only `start` deserializes to null (the sp member
            // in request-types.json), and 110-111 stringifies it without a
            // null check, so the handler throws to the BaseHttpServer fault.
            ("start-blank", Str("first", "Fixture") + Str("last", "Resident") + Str("passwd", "pw") + Str("start", " ")),
        };
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "LLLoginHandlers.cs 89-105: first and last non-null, passwd non-null, else web_login_key non-null and not UUID.ZeroString, and the key becomes \"$1$\" plus the key. The web_login_key branch requires the passwd member to be absent, not merely null, so a nil passwd with a web key fails the rule. An empty <string></string> member deserializes to null (request-types.json records the type), so an empty web_login_key fails it as a missing one does. A scope_id the UUID constructor refuses answers the BaseHttpServer fault.");
            json.WriteStartArray("cases");
            foreach (var (name, members) in cases)
            {
                var service = new RecordingLoginService();
                var reply = Drive(Call("login_to_simulator", Param(members)),
                    service, false, null, "login_to_simulator");
                json.WriteStartObject();
                json.WriteString("case", name);
                if (service.Calls == 1)
                {
                    json.WriteString("result", "service");
                    json.WriteStartObject("login_service_args");
                    foreach (var (key, value) in service.SortedArgs())
                        json.WriteString(key, value);
                    json.WriteEndObject();
                }
                else if (failedBytes.AsSpan().SequenceEqual(reply))
                {
                    json.WriteString("result", "failed-credentials-xmlrpc");
                }
                else
                {
                    json.WriteString("result", "fault");
                    json.WriteString("fault_bytes", Convert.ToHexString(reply));
                }
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>The LLSD login form, recorded whole.</summary>
    static LlsdFormResult LlsdForm(string revision)
    {
        var map = new OSDMap();
        map["first"] = OSD.FromString("Fixture");
        map["last"] = OSD.FromString("Resident");
        map["passwd"] = OSD.FromString("$1$c8bb92c7cea0c507b569cf2ddc73896c");
        map["start"] = OSD.FromString("last");
        map["version"] = OSD.FromString("Ferroan Bot 0.1.0");
        map["channel"] = OSD.FromString("Ferroan Bot");
        map["mac"] = OSD.FromString("0f5a39cc9a19df5fbd6964023ad37534");
        map["id0"] = OSD.FromString("48c037d88d22c5ee0d6dc1eb95091145");
        var requestBytes = OSDParser.SerializeLLSDXmlBytes(map);

        var caller = new IPEndPoint(IPAddress.Parse(CallerAddress), 50000);
        var service = new RecordingLoginService();
        var handlers = new LLLoginHandlers(service, false);
        OSD replyOsd;
        try
        {
            var request = OSDParser.DeserializeLLSDXml(new MemoryStream(requestBytes));
            replyOsd = handlers.HandleLLSDLogin(request, caller);
        }
        catch (Exception e)
        {
            throw new InvalidOperationException("the LLSD form failed: " + e, e);
        }
        if (service.Calls != 1)
            throw new InvalidOperationException($"the main form called Login {service.Calls} times");
        var replyBytes = OSDParser.SerializeLLSDXmlBytes(replyOsd);

        // The four directly-indexed members (220-221): the OpenMetaverse
        // OSDMap indexer answers a missing key with an OSD of type Unknown
        // whose AsString() is "", so Login is still called and no fault
        // follows. Each drive gets its own service instance so the recorded
        // arguments are the drive's own.
        var missing = new OSDMap();
        foreach (var key in new[] { "first", "last", "passwd", "start", "channel", "mac", "id0" })
            missing[key] = map[key];
        var missingService = new RecordingLoginService();
        var missingKeyJson = RecordMissingKey(missingService, missing, caller);

        // The present-but-null member: <undef/> parses to an OSD of type
        // Unknown whose AsString() is "", and TryGetValue (198-201) passes a
        // present member, so the three credential members arrive empty and
        // Login is still called. The drive goes over the wire form a
        // viewer's body takes: the map is serialized, parsed back and
        // handled.
        var undefMap = new OSDMap();
        undefMap["first"] = new OSD();
        undefMap["last"] = new OSD();
        undefMap["passwd"] = new OSD();
        var undefRequest = OSDParser.SerializeLLSDXmlBytes(undefMap);
        var undefService = new RecordingLoginService();
        var undefMembersJson = RecordUndefMembers(undefService, undefRequest, caller);

        // A non-map request: BaseHttpServer answers 400 before the handler;
        // the handler itself would answer FailedOSDResponse.
        string nonMapJson;
        try
        {
            var notAMap = OSD.FromString("x");
            var nonMapReply = handlers.HandleLLSDLogin(notAMap, caller);
            nonMapJson = JsonSerializer.Serialize(new
            {
                handler = "FailedOSDResponse",
                same_as = "failed-credentials-llsd.llsd",
                http = "BaseHttpServer.HandleLLSDLogin (1507-1508) returns 400 with no body before the handler for a non-map",
            });
        }
        catch (Exception e)
        {
            nonMapJson = JsonSerializer.Serialize(new { exception = e.GetType().FullName, message = e.Message });
        }

        var json = new StringBuilder();
        json.Append("{\n");
        json.Append("  \"revision\": ").Append(JsonSerializer.Serialize(revision)).Append(",\n");
        json.Append("  \"note\": \"HandleLLSDLogin (LLLoginHandlers.cs 193-227) reads the map and calls the ten-argument Login; the classified overload is the XML-RPC path's. The reply is the recording service's UserProblem through ToOSDMap, serialized as BaseHttpServer serializes an LLSD reply (application/llsd+xml, OSDParser.SerializeLLSDXmlBytes).\",\n");
        json.Append("  \"login_service_args\": ").Append(service.ArgsJson()).Append(",\n");
        json.Append("  \"client_ip\": ").Append(JsonSerializer.Serialize(service.ClientIp)).Append(",\n");
        json.Append("  \"missing_key\": ").Append(missingKeyJson).Append(",\n");
        json.Append("  \"undef_members\": ").Append(undefMembersJson).Append(",\n");
        json.Append("  \"non_map\": ").Append(nonMapJson).Append("\n");
        json.Append("}");
        return new LlsdFormResult(requestBytes, json.ToString(), replyBytes);
    }

    /// <summary>
    /// Drives HandleLLSDLogin with a map lacking the four directly-indexed
    /// members and records what the login service received, or the exception
    /// the handler threw.
    /// </summary>
    static string RecordMissingKey(RecordingLoginService service, OSDMap missing, IPEndPoint caller)
    {
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            try
            {
                new LLLoginHandlers(service, false).HandleLLSDLogin(missing, caller);
                json.WriteNull("exception");
                json.WriteNumber("calls", service.Calls);
                json.WriteString("note",
                    "The OpenMetaverse OSDMap indexer answers a missing key with an OSD of type Unknown whose AsString() is \"\": the four directly-indexed members arrive empty, Login is called and no fault follows. This contradicts the Q580 row's claim that a missing key throws to the fault; the recording is the truth.");
                json.WriteStartObject("login_service_args");
                foreach (var (key, value) in service.SortedArgs())
                    json.WriteString(key, value);
                json.WriteEndObject();
            }
            catch (Exception e)
            {
                json.WriteString("exception", e.GetType().FullName);
                json.WriteString("message", e.Message);
                json.WriteString("http", "BaseHttpServer.HandleLLSDLogin (1497-1521) catches it and answers 400 with no body");
            }
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>
    /// Drives HandleLLSDLogin with the serialized <undef/> request and
    /// records the wire form, what the login service received, or the
    /// exception the handler threw.
    /// </summary>
    static string RecordUndefMembers(RecordingLoginService service, byte[] requestXml, IPEndPoint caller)
    {
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("request_xml", Encoding.UTF8.GetString(requestXml));
            try
            {
                var request = OSDParser.DeserializeLLSDXml(new MemoryStream(requestXml));
                new LLLoginHandlers(service, false).HandleLLSDLogin(request, caller);
                json.WriteNull("exception");
                json.WriteNumber("calls", service.Calls);
                json.WriteString("note",
                    "The three credential members are present as <undef/>, which parses to an OSD of type Unknown whose AsString() is \"\": TryGetValue passes a present member, so Login is called with three empty strings and no fault follows.");
                json.WriteStartObject("login_service_args");
                foreach (var (key, value) in service.SortedArgs())
                    json.WriteString(key, value);
                json.WriteEndObject();
            }
            catch (Exception e)
            {
                json.WriteString("exception", e.GetType().FullName);
                json.WriteString("message", e.Message);
                json.WriteString("http", "BaseHttpServer.HandleLLSDLogin (1497-1521) catches it and answers 400 with no body");
            }
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    sealed record LlsdFormResult(byte[] Request, string Json, byte[] Reply);

    #endregion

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

/// <summary>Records what HandleXMLRPCLogin and HandleLLSDLogin pass to the login service.</summary>
sealed class RecordingLoginService : ILoginService
{
    public int Calls;
    readonly SortedDictionary<string, string> m_args = new(StringComparer.Ordinal);
    Hashtable m_request;
    IPEndPoint m_clientIP;
    IPEndPoint m_levelIP;
    IPAddress m_viewerSource;

    public LoginResponse Login(string firstName, string lastName, string passwd, string startLocation, UUID scopeID,
        string clientVersion, string channel, string mac, string id0, IPEndPoint clientIP)
    {
        Calls++;
        m_clientIP = clientIP;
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

    /// <summary>The classified overload the XML-RPC handler calls (ILoginService 11 arguments).</summary>
    public LoginResponse Login(string firstName, string lastName, string passwd, string startLocation, UUID scopeID,
        string clientVersion, string channel, string mac, string id0, IPEndPoint clientIP, IPAddress viewerSource)
    {
        m_viewerSource = viewerSource;
        return Login(firstName, lastName, passwd, startLocation, scopeID,
            clientVersion, channel, mac, id0, clientIP);
    }

    public Hashtable SetLevel(string firstName, string lastName, string passwd, int level, IPEndPoint clientIP)
    {
        Calls++;
        // The address SetLevel takes is the caller BaseHttpServer handed the
        // handler, which this handler never moves: it reads no Params[3].
        m_levelIP = clientIP;
        // The real service's success value (LLLoginService.cs 350): the
        // bool `true` under "success". The handler wraps it into the
        // XmlRpcResponse (175-180) and the serializer writes the spelling,
        // so this recording exists for reply-set-login-level.xml.
        return new Hashtable { ["success"] = true };
    }

    public void Capture(Hashtable request) => m_request = request;

    public string ClientIp => m_clientIP?.ToString() ?? "null";

    /// <summary>The address <c>SetLevel</c> received: the caller, unmoved.</summary>
    public string LevelIp => m_levelIP?.ToString() ?? "null";

    public string ViewerSource => m_viewerSource?.ToString() ?? "null";

    public IEnumerable<KeyValuePair<string, string>> SortedArgs() => m_args;

    public string ArgsJson()
    {
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            foreach (var (key, value) in m_args)
                json.WriteString(key, value);
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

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

    /// <summary>
    /// Q36a's type probe: the CLR type each member deserialized to and what
    /// its own ToString() returns, which is what the handlers stringify.
    /// </summary>
    public string TypesJson(string revision)
    {
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The CLR type XmlRpcRequestDeserializer produced for each member of the login struct, and the text the handler's .ToString() sees. The probe call fails the credential rule; only the deserialization is recorded.");
            json.WriteStartObject("members");
            var keys = new List<string>();
            foreach (var key in m_request.Keys)
                keys.Add((string)key);
            keys.Sort(StringComparer.Ordinal);
            foreach (var key in keys)
            {
                var value = m_request[key];
                json.WritePropertyName(key);
                json.WriteStartObject();
                json.WriteString("type", value?.GetType().FullName ?? "null");
                json.WriteString("to_string", value?.ToString() ?? "null");
                json.WriteEndObject();
            }
            json.WriteEndObject();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }
}