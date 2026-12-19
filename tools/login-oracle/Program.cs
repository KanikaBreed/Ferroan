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
///
/// Q36e extends it with the reply's sections, and Q36f with the reply's two
/// key sets: <c>ToHashtable</c> (492-610) and <c>ToOSDMap</c> (612-732) over
/// one fixed input set per case, the buddy list's three outcomes, the welcome
/// message's one pass, and the no-library case whose LLSD form is the catch's
/// <c>InternalError</c> rather than the reply.
/// </summary>
static class Program
{
    /// <summary>The fixed caller address the recordings carry.</summary>
    const string CallerAddress = "192.0.2.10";

    static int Main(string[] args)
    {
        // Q36b's flow mode records what LLLoginService itself decides — its
        // constructor's reads, its admission's reply and call order and its
        // exception path — and writes to fixtures/login/flow instead of to the
        // wire layer's fixtures beside it.
        if (args.Length > 0 && (args[0] == "flow-generate" || args[0] == "flow-verify"))
            return FlowOracle.Run(args);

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

        // The reply's sections (P1.13e, Q36e): each case builds the pin's
        // real LLLoginResponse through its twenty-nine-argument constructor
        // (238-316) over fixed inputs and records the reply it answers.
        Sections(outputs, revision);

        // The reply's two key sets and both serializers (P1.13f, Q36f): the
        // same constructor over one fixed input set per case, recorded through
        // ToHashtable (492-610) and ToOSDMap (612-732).
        Keys(outputs, revision);

        // The connector's number reads (Q36d): the shipped OSD package's
        // AsString spellings and AsReal parse beside the version branch's
        // float.Parse under Culture.FormatProvider, over the two table
        // tests' own inputs, so their expected spellings and grammars
        // regenerate with the fixture instead of resting on a probe left in
        // a scratch clone.
        outputs["osd-numbers.json"] = Encoding.UTF8.GetBytes(OsdNumbers(revision) + "\n");
    }

    #region Q36e reply sections

    /// <summary>
    /// The library root folder id <c>FillOutInventoryData</c> hardcodes
    /// (LLLoginResponse.cs 350), which the pin repeats as the library
    /// service's own root constant (LibraryService.cs 51-52).
    /// </summary>
    const string LibraryRootFolderId = "00000112-000f-0000-0000-000100bba000";

    /// <summary>`Constants.m_MrOpenSimID` (Constants.cs 84-85): the library owner.</summary>
    const string LibraryOwnerId = "11111111-1111-0000-0000-000100bba000";

    /// <summary>The pin's default `[LoginService] DSTZone` (LLLoginService.cs 195).</summary>
    const string DefaultDstZone = "America/Los_Angeles;Pacific Standard Time";

    /// <summary>The skeleton's root folder, the way `XInventoryService` makes one.</summary>
    static readonly UUID RootFolderId = new UUID("00000000-0000-4000-8000-000000000010");

    /// <summary>The fixed identities every case carries.</summary>
    static readonly UUID AgentId = new UUID("00000000-0000-4000-8000-000000000001");
    static readonly UUID SessionId = new UUID("00000000-0000-4000-8000-000000000002");
    static readonly UUID SecureSessionId = new UUID("00000000-0000-4000-8000-000000000003");
    static readonly UUID RealId = new UUID("00000000-0000-4000-8000-000000000004");

    /// <summary>The circuit's CAPS object path, which `FillOutSeedCap` (417) appends.</summary>
    const string CapsPath = "00000000000040008000000000000006";

    /// <summary>The circuit code the reply carries.</summary>
    const uint CircuitCode = 1966080123;

    /// <summary>
    /// The two members the recordings fix, both of which read the wall clock:
    /// `seconds_since_epoch` (525), as `reply-success.xml` already fixes it,
    /// and `daylight_savings`, which the DST switch (279-315) answers from
    /// `DateTime.Now`. The switch's own rule is recorded at the fixed
    /// instants below instead, because a Y or N depends on the day the
    /// recording ran. `daylight_savings` is fixed in every case but two: the
    /// `"none"` arm consults neither a zone nor the clock, and
    /// `"Nowhere/Nothing;Asia/Tokyo"` selects a zone that has not observed
    /// daylight time since 1951, so `dst-none` and `dst-list` leave the member
    /// for the pin's real switch to write.
    /// </summary>
    const int FixedSecondsSinceEpoch = 1796000000;

    const string FixedDaylightSavings = "fixed";

    /// <summary>
    /// The instants the DST rule is recorded at: the middle of January and of
    /// July, and the 2026 United States transitions either side of the hour,
    /// so a rule that answers one season and not the other, or that is an
    /// hour off at a transition, cannot match.
    /// </summary>
    static readonly (string Text, DateTime Instant)[] DstInstants =
    [
        ("2026-01-15T12:00:00Z", new DateTime(2026, 1, 15, 12, 0, 0, DateTimeKind.Utc)),
        ("2026-03-08T09:59:59Z", new DateTime(2026, 3, 8, 9, 59, 59, DateTimeKind.Utc)),
        ("2026-03-08T10:00:00Z", new DateTime(2026, 3, 8, 10, 0, 0, DateTimeKind.Utc)),
        ("2026-07-15T12:00:00Z", new DateTime(2026, 7, 15, 12, 0, 0, DateTimeKind.Utc)),
        ("2026-11-01T08:59:59Z", new DateTime(2026, 11, 1, 8, 59, 59, DateTimeKind.Utc)),
        ("2026-11-01T09:00:00Z", new DateTime(2026, 11, 1, 9, 0, 0, DateTimeKind.Utc)),
    ];

    /// <summary>The DSTZone values the rule is recorded over.</summary>
    static readonly string[] DstZones =
    [
        "none",
        "local",
        DefaultDstZone,
        "America/New_York;America/Los_Angeles",
        "Nowhere/Nothing;Also/Not",
        "Nowhere/Nothing;America/Los_Angeles",
        "",
    ];

    /// <summary>One case's inputs. Every field the constructor reads is fixed.</summary>
    sealed class SectionInput
    {
        public string DstZone = DefaultDstZone;
        public bool Library;
        public bool LibraryRootFolderNull;
        public bool Gestures;
        public bool Home;
        public bool NullSkeleton;
        public bool DuplicateRoot;
        public bool NoEndpoint;

        /// <summary>
        /// Whether the recording overwrites the reply's `daylight_savings`
        /// member with <see cref="FixedDaylightSavings"/>. Every case whose
        /// `DSTZone` reads the clock has to, because the switch answers Y or N
        /// from `DateTime.Now` (285, 308, 312) and `verify` re-derives the
        /// bytes on another day. A case whose arm answers the same text
        /// whatever the clock reads leaves the member alone, so the pin's real
        /// switch produces the recorded text and the recording is evidence for
        /// that arm and not a transcription of it: `dst-none` and `dst-list`
        /// are those two cases.
        /// </summary>
        public bool FixDaylightSavings = true;
        public Vector3 LookAt = new Vector3(0.75f, -0.25f, 12.5f);
        public Vector3 HomePosition = new Vector3(100, 200, 300);
        public Vector3 HomeLookAt = new Vector3(0.5f, -0.125f, 0);
    }

    /// <summary>
    /// The recorded cases. The first nine differ in one section each, so a
    /// wrong implementation that always fills a section, or never fills one,
    /// cannot match; the DST rows carry the switch's rule and share the
    /// `bare` reply, whose `daylight_savings` member the recording fixes. The
    /// last two are the cases whose `daylight_savings` member the recording
    /// does not fix, because their arms answer the same text whatever the
    /// clock reads: `dst-none` configures `"none"`, whose arm (281–283)
    /// consults neither a zone nor the clock, and `dst-list` configures
    /// `"Nowhere/Nothing;Asia/Tokyo"`, whose first entry resolves nowhere and
    /// whose second is a zone that has not observed daylight time since 1951.
    /// Those two files carry the pin's real switch through the split at 289,
    /// the `continue` at 299, the `break` at 301 and the read at 312, so the
    /// selection rule is captured and not only transcribed. The other six
    /// values' arms answer Y or N from `DateTime.Now` and cannot be captured
    /// in a file `verify` re-derives on another day.
    /// </summary>
    static List<(string Name, SectionInput Input)> CaseInputs() =>
    [
        ("bare", new SectionInput()),
        ("library", new SectionInput { Library = true }),
        ("library-null-root", new SectionInput { Library = true, LibraryRootFolderNull = true }),
        ("gestures", new SectionInput { Gestures = true }),
        ("home", new SectionInput { Home = true }),
        ("skeleton-null", new SectionInput { NullSkeleton = true }),
        ("no-endpoint", new SectionInput { NoEndpoint = true }),
        ("two-roots", new SectionInput { DuplicateRoot = true }),
        ("float-texts", new SectionInput
        {
            // The en-US general spelling's edges: the exponent at and either
            // side of the switch to scientific notation, the lower edge, a
            // value whose shortest round trip is shorter than its bits,
            // negative zero, two powers of two, the largest finite single and
            // the exponent boundary from the other side.
            LookAt = new Vector3(1e10f, -1e-5f, 0.3f),
            HomePosition = new Vector3(-0f, 1234567.875f, 1e-8f),
            HomeLookAt = new Vector3(16777216f, float.MaxValue, 1e9f),
        }),
        ("dst-none", new SectionInput { DstZone = "none", FixDaylightSavings = false }),
        ("dst-list", new SectionInput
        {
            DstZone = "Nowhere/Nothing;Asia/Tokyo",
            FixDaylightSavings = false,
        }),
    ];

    /// <summary>
    /// The pin's real `LLLoginResponse` built through its main constructor
    /// (238-316) over one case's inputs, serialized as `BaseHttpServer`
    /// serializes it with the two wall-clock members fixed.
    /// </summary>
    static XmlRpcResponse Reply(SectionInput input)
    {
        var reply = new LLLoginResponse(
            Account(), Circuit(), Info(input.HomePosition, input.HomeLookAt),
            Destination(input.NoEndpoint), Skeleton(input),
            Array.Empty<OpenSim.Services.Interfaces.FriendInfo>(), Library(input),
            "last", "start", Vector3.Zero, input.LookAt, Gestures(input.Gestures),
            "Welcome Fixture", Home(input.Home), ClientIp(),
            "", "", "", "", "",
            input.DstZone, "", "", RealId, "0", 60,
            null, null, true);
        var table = reply.ToHashtable();
        table["seconds_since_epoch"] = FixedSecondsSinceEpoch;
        if (input.FixDaylightSavings)
            ((Hashtable)((ArrayList)table["login-flags"])[0])["daylight_savings"] = FixedDaylightSavings;
        return new XmlRpcResponse { Value = Ordered(table) };
    }

    static void Sections(SortedDictionary<string, byte[]> outputs, string revision)
    {
        var cases = CaseInputs();
        foreach (var (name, input) in cases)
            outputs[$"reply-sections-{name}.xml"] = Serialize(Reply(input));
        outputs["request-sections.json"] =
            Encoding.UTF8.GetBytes(SectionsJson(revision, cases) + "\n");
    }

    static UserAccount Account() => new()
    {
        FirstName = "Fixture",
        LastName = "Resident",
        PrincipalID = AgentId,
    };

    static AgentCircuitData Circuit() => new()
    {
        circuitcode = CircuitCode,
        SessionID = SessionId,
        SecureSessionID = SecureSessionId,
        CapsPath = CapsPath,
    };

    static GridUserInfo Info(Vector3 position, Vector3 look) => new()
    {
        HomePosition = position,
        HomeLookAt = look,
    };

    static IPEndPoint ClientIp() => new(IPAddress.Parse("192.0.2.10"), 50000);

    /// <summary>
    /// The destination: a 512-by-256 region at (1000, 2000) metres, whose
    /// external endpoint is the literal address `Util.getEndPoint`
    /// (Util.cs 1835-1883) parses without a lookup. The `no-endpoint` case
    /// registers no host name, so `ExternalEndPoint` answers null and
    /// `FillOutRegionData` (400) returns before it writes any field.
    /// </summary>
    static OpenSim.Services.Interfaces.GridRegion Destination(bool noEndpoint)
    {
        var region = new OpenSim.Services.Interfaces.GridRegion
        {
            RegionLocX = 1000,
            RegionLocY = 2000,
            RegionSizeX = 512,
            RegionSizeY = 256,
            ExternalHostName = noEndpoint ? null : "192.0.2.20",
            InternalEndPoint = new IPEndPoint(IPAddress.Loopback, 9001),
            HttpPort = 9000,
        };
        region.ServerURI = "http://192.0.2.20:9000/";
        return region;
    }

    static OpenSim.Services.Interfaces.GridRegion Home(bool withHome) => withHome
        ? new OpenSim.Services.Interfaces.GridRegion { RegionLocX = 1000, RegionLocY = 1000 }
        : null;

    /// <summary>
    /// The skeleton. Four folders: the root, a child of it, a zero-parent
    /// folder whose name is not `ROOT_FOLDER_NAME` ("My Suitcase"), and a
    /// folder named "My Inventory" under a parent. Only the first satisfies
    /// both halves of the test at 803, so `inventory-root` is that folder.
    /// The `two-roots` case adds a second zero-parent "My Inventory", which
    /// the loop at 803-806 takes because it does not break: the last wins.
    /// The `skeleton-null` case passes no list at all, so the `foreach` at
    /// 801 throws the `NullReferenceException` the catch at 326-333 logs and
    /// ignores, and both arrays stay at the empty lists the parameterless
    /// constructor made (228-230).
    /// </summary>
    static List<InventoryFolderBase> Skeleton(SectionInput input)
    {
        if (input.NullSkeleton)
            return null;
        var folders = new List<InventoryFolderBase>
        {
            Folder("00000000-0000-4000-8000-000000000010", UUID.Zero, "My Inventory", 8, 3),
            Folder("00000000-0000-4000-8000-000000000011", RootFolderId, "Scripts", 6, 1),
            Folder("00000000-0000-4000-8000-000000000012", UUID.Zero, "My Suitcase", 9, 1),
            Folder("00000000-0000-4000-8000-000000000013", RootFolderId, "My Inventory", 8, 1),
        };
        if (input.DuplicateRoot)
            folders.Add(Folder("00000000-0000-4000-8000-000000000014", UUID.Zero, "My Inventory", 8, 7));
        return folders;
    }

    static InventoryFolderBase Folder(string id, UUID parent, string name, short type, ushort version) => new()
    {
        ID = new UUID(id),
        ParentID = parent,
        Name = name,
        Type = type,
        Version = version,
    };

    static List<InventoryItemBase> Gestures(bool withGestures) => withGestures
        ?
        [
            Gesture("00000000-0000-4000-8000-000000000020", "00000000-0000-4000-8000-000000000021"),
            Gesture("00000000-0000-4000-8000-000000000022", "00000000-0000-4000-8000-000000000023"),
        ]
        : null;

    static InventoryItemBase Gesture(string id, string asset) => new()
    {
        ID = new UUID(id),
        AssetID = new UUID(asset),
    };

    static ILibraryService Library(SectionInput input) =>
        input.Library ? new StubLibrary(input.LibraryRootFolderNull) : null;

    /// <summary>
    /// `ILibraryService`'s four members (ILibraryService.cs 33-40). The tree
    /// itself is Q28f's evidence, which `cargo xtask library compare` checks
    /// against the pin's `GetAllFolders`; this stub fixes the folder list and
    /// its insertion order, which is the order `GetAllFolders` answers and
    /// `GetInventoryLibrary` (824-843) walks. The order is the pin's own
    /// traversal shape - every direct child first, then each child's subtree
    /// (LibraryService.cs 273-296) - and not a plain pre-order, so the
    /// recording tells the two apart.
    ///
    /// What the capture does not do is run *this* tree through the pin.
    /// `LibraryService` needs the asset and folder layers the stub replaces,
    /// which is why the stub exists, so these four folders are the stub's own
    /// and their order is the captured rule applied to them rather than a
    /// recording of the pin answering for them. The capture is
    /// `tools/library-oracle/Program.cs` 18-19 and 184-188: line 188 calls
    /// `service.GetAllFolders()` and the recording carries the whole tree in
    /// the pin's order behind an order-sensitive digest.
    /// </summary>
    sealed class StubLibrary : ILibraryService
    {
        private readonly InventoryFolderImpl root;
        private readonly Dictionary<UUID, InventoryFolderImpl> folders = new();

        public StubLibrary(bool rootFolderNull)
        {
            if (rootFolderNull)
                return;
            root = LibraryFolder(LibraryRootFolderId, UUID.Zero, "TestLibrary", 8, 1);
            folders.Add(root.ID, root);
            var animations = LibraryFolder("00000112-000f-0000-0000-000100bba001", root.ID, "Animations", 8, 2);
            folders.Add(animations.ID, animations);
            var poses = LibraryFolder("00000112-000f-0000-0000-000100bba002", root.ID, "Poses", 8, 3);
            folders.Add(poses.ID, poses);
            var sit = LibraryFolder("00000112-000f-0000-0000-000100bba003", animations.ID, "Sit", 8, 1);
            folders.Add(sit.ID, sit);
        }

        public InventoryFolderImpl LibraryRootFolder => root;

        public Dictionary<UUID, InventoryFolderImpl> GetAllFolders() => folders;

        public InventoryItemBase GetItem(UUID itemID) => null;

        public InventoryItemBase[] GetMultipleItems(UUID[] itemIDs) => Array.Empty<InventoryItemBase>();

        static InventoryFolderImpl LibraryFolder(string id, UUID parent, string name, short type, ushort version) => new()
        {
            ID = new UUID(id),
            ParentID = parent,
            Name = name,
            Type = type,
            Version = version,
            Owner = new UUID(LibraryOwnerId),
        };
    }

    /// <summary>What the DST switch decides for one configured value.</summary>
    sealed class DstDecision
    {
        public string Arm = "";
        public List<(string Name, bool Resolved)> Entries = [];
        public string Winner;
        public bool FellBack;
        public Dictionary<string, string> DstAt = [];
    }

    /// <summary>
    /// What the DST switch (279-315) decides for one configured value, from
    /// the pinned `TimeZoneInfo`: which arm runs, which entries the split on
    /// ';' produces and which the host resolves, which one won, and whether
    /// the none-resolved path warns and falls back. The Y or N itself is
    /// `DateTime.Now` read through the winning zone, so it is recorded at the
    /// fixed instants above; for the "local" arm and for the fallback the
    /// answer is the host's own zone, and that is host-local metadata in a
    /// byte-compared gate, so it is not recorded. The pin's loop stops at the
    /// first entry that resolves; this resolves every entry to record all of
    /// them, which cannot change the winner.
    /// This is a transcription of the switch's control flow and not a capture
    /// of it: the arm order, the split, the first-resolved break and the
    /// fallback are re-implemented here, and the two zone reads go to the
    /// pinned `TimeZoneInfo`. Two arms are captured through the real class
    /// instead — `"none"` in `reply-sections-dst-none.xml`, and the list arm's
    /// selection in `reply-sections-dst-list.xml`, whose first entry resolves
    /// nowhere and whose second is a zone with no daylight time — and
    /// `request-sections.json`'s `dst` note names the split.
    /// </summary>
    static DstDecision Decide(string dstZone)
    {
        var decision = new DstDecision();
        if (dstZone == "none")
        {
            decision.Arm = "none";
            return decision;
        }
        if (dstZone == "local")
        {
            decision.Arm = "local";
            return decision;
        }
        decision.Arm = "list";
        TimeZoneInfo winner = null;
        foreach (string tzName in dstZone.Split(';'))
        {
            bool resolved;
            try
            {
                TimeZoneInfo found = TimeZoneInfo.FindSystemTimeZoneById(tzName);
                resolved = true;
                if (winner is null)
                    winner = found;
            }
            catch (Exception)
            {
                resolved = false;
            }
            decision.Entries.Add((tzName, resolved));
        }
        decision.FellBack = winner is null;
        decision.Winner = winner?.Id;
        if (winner is not null)
        {
            foreach (var (text, instant) in DstInstants)
                decision.DstAt[text] = winner.IsDaylightSavingTime(instant) ? "Y" : "N";
        }
        return decision;
    }

    static string SectionsJson(string revision, List<(string Name, SectionInput Input)> cases)
    {
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The reply's sections (P1.13e, Q36e), built from the pin's real LLLoginResponse " +
                "through its twenty-nine-argument constructor (LLLoginResponse.cs 238-316) over the " +
                "fixed inputs each case records. Each case's reply is reply-sections-<case>.xml, " +
                "serialized as BaseHttpServer serializes it. Two members read the wall clock: " +
                "seconds_since_epoch (525), which every file fixes as reply-success.xml already fixes " +
                "it, and daylight_savings, which the DST switch (279-315) answers from DateTime.Now. " +
                "Every case fixes the second one except dst-none and dst-list: the first's DSTZone is " +
                "\"none\" and its arm (281-283) consults neither a zone nor the clock, and the second's " +
                "is \"Nowhere/Nothing;Asia/Tokyo\", whose first entry resolves nowhere and whose second " +
                "has not observed daylight time since 1951, so those two files carry the pin's own " +
                "answer and the split at 289, the skip at 299 and the first-resolved selection at 301 " +
                "are captured through the real class rather than transcribed beside it. The rule the " +
                "other values take is recorded under \"dst\" at the fixed instants instead, and what " +
                "\"dst\" transcribes rather than captures is named in its own note. The " +
                "friend list is empty, so buddy-list is the empty array ConvertFriendListItem (777-794) " +
                "answers for none; the key sets and both serializers are P1.13f (Q36f). The viewer-address " +
                "selector is not passed, following D65: the reply carries the address the region registered.");
            json.WriteStartObject("fixed_members");
            json.WriteNumber("seconds_since_epoch", FixedSecondsSinceEpoch);
            json.WriteString("daylight_savings", FixedDaylightSavings);
            json.WriteStartArray("daylight_savings_captured");
            foreach (var (name, input) in cases)
                if (!input.FixDaylightSavings)
                    json.WriteStringValue(name);
            json.WriteEndArray();
            json.WriteEndObject();
            json.WriteStartArray("cases");
            foreach (var (name, input) in cases)
            {
                json.WriteStartObject();
                json.WriteString("case", name);
                json.WriteString("reply", $"reply-sections-{name}.xml");
                json.WriteString("dst_zone", input.DstZone);
                json.WriteBoolean("daylight_savings_fixed", input.FixDaylightSavings);
                json.WriteBoolean("library", input.Library);
                json.WriteBoolean("library_root_folder_null", input.LibraryRootFolderNull);
                json.WriteBoolean("gestures", input.Gestures);
                json.WriteBoolean("home", input.Home);
                json.WriteBoolean("null_skeleton", input.NullSkeleton);
                json.WriteBoolean("duplicate_root", input.DuplicateRoot);
                json.WriteBoolean("no_endpoint", input.NoEndpoint);
                Vector(json, "look_at", input.LookAt);
                Vector(json, "home_position", input.HomePosition);
                Vector(json, "home_look_at", input.HomeLookAt);
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteStartObject("dst");
            json.WriteString("note",
                "The DST switch (LLLoginResponse.cs 279-315) over the configured values below. " +
                "\"none\" answers N without consulting any zone; \"local\" reads TimeZoneInfo.Local; " +
                "every other value is split on ';' and the first entry TimeZoneInfo resolves wins, " +
                "with a warning and the system zone when none does. \"winner\" is the resolved zone's " +
                "Id, \"null\" when none resolved. dst_at answers IsDaylightSavingTime for the winning " +
                "zone at each fixed instant; the local arm and the fallback are the host's own zone " +
                "and carry no recording. " +
                "WHAT THIS BLOCK IS: a transcription of the switch's control flow, with two captures. " +
                "Decide re-implements the arm order (279-287), the split on ';' (289), the break at " +
                "the first entry that resolves (295 and 301) and the none-resolved warning and " +
                "fallback (304-309); it calls the pinned TimeZoneInfo for FindSystemTimeZoneById " +
                "(295) and IsDaylightSavingTime (285, 308, 312), so those two are the pin's own and " +
                "not a re-implementation. Two arms are captured through the real class instead, both " +
                "unfixed: reply-sections-dst-none.xml carries the N the constructor wrote for \"none\", " +
                "and reply-sections-dst-list.xml carries the N it wrote for \"Nowhere/Nothing;Asia/Tokyo\", " +
                "which runs the split, the continue past the entry that throws and the break on the one " +
                "that resolves before the read at 312. A misreading of the arm order, of the split or " +
                "of the break therefore lands the same on both sides for the six values whose arms read " +
                "the clock, and the two captured files are what tell the none arm and the list arm's " +
                "selection apart; docs/found/Q36e.md records the same split.");
            json.WriteStartArray("instants");
            foreach (var (text, _) in DstInstants)
                json.WriteStringValue(text);
            json.WriteEndArray();
            json.WriteStartArray("zones");
            foreach (var zone in DstZones)
            {
                var decision = Decide(zone);
                json.WriteStartObject();
                json.WriteString("dst_zone", zone);
                json.WriteString("arm", decision.Arm);
                if (decision.Entries.Count > 0)
                {
                    json.WriteStartArray("entries");
                    foreach (var (entryName, resolved) in decision.Entries)
                    {
                        json.WriteStartObject();
                        json.WriteString("name", entryName);
                        json.WriteBoolean("resolved", resolved);
                        json.WriteEndObject();
                    }
                    json.WriteEndArray();
                }
                json.WriteString("winner", decision.Winner ?? "null");
                json.WriteBoolean("fell_back", decision.FellBack);
                if (decision.DstAt.Count > 0)
                {
                    json.WriteStartObject("dst_at");
                    foreach (var (text, answer) in decision.DstAt)
                        json.WriteString(text, answer);
                    json.WriteEndObject();
                }
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteEndObject();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    /// <summary>One vector as its three shortest round-trip spellings.</summary>
    static void Vector(Utf8JsonWriter json, string name, Vector3 value)
    {
        json.WriteStartObject(name);
        json.WriteString("x", value.X.ToString("R", CultureInfo.InvariantCulture));
        json.WriteString("y", value.Y.ToString("R", CultureInfo.InvariantCulture));
        json.WriteString("z", value.Z.ToString("R", CultureInfo.InvariantCulture));
        json.WriteEndObject();
    }

    #endregion

    #region Q36f reply key sets

    /// <summary>
    /// One case's inputs for the two key-set recordings. The section-shaped
    /// knobs live in a <see cref="SectionInput"/> so the Q36e helpers below can
    /// read them; every case fixes <c>DstZone</c> to <c>"none"</c>, whose arm
    /// (281-283) consults neither a zone nor the clock, so
    /// <c>login-flags[0].daylight_savings</c> is the <c>N</c> the constructor
    /// wrote and no member of these files reads the wall clock but
    /// <c>seconds_since_epoch</c>.
    /// </summary>
    sealed class KeyInput
    {
        /// <summary>
        /// The section-shaped knobs. <c>Library</c> is true by default here and
        /// false in <see cref="SectionInput"/>, because a reply with no library
        /// service answers the LLSD form's catch and would hide the key set
        /// every other case records; <c>no-library</c> is the case that turns it
        /// off. <c>DstZone</c> is <c>"none"</c> and
        /// <c>FixDaylightSavings</c> false, so the arm (281-283) that consults
        /// neither a zone nor the clock writes the member.
        /// </summary>
        public SectionInput Sections =
            new() { DstZone = "none", FixDaylightSavings = false, Library = true };

        // The inputs behind the ten conditionals. Nine are texts the pin
        // writes only when they are not String.Empty (557-597): the seven
        // URLs and the classified fee. OpenIdUrl is the one that writes two
        // keys, openid_url and openid_token (580-584), and
        // AgentAppearanceUrl is the one the service assigns after the
        // constructor returns (LLLoginService.cs 684-685). The tenth
        // conditional is buddy-list, which is the friends list and not a text.
        public string SearchUrl = "";
        public string MapTileUrl = "";
        public string ProfileUrl = "";
        public string OpenIdUrl = "";
        public string DestinationsUrl = "";
        public string AvatarsUrl = "";
        public string Currency = "";
        public string ClassifiedFee = "0";
        public string AgentAppearanceUrl = "";

        /// <summary>
        /// The friends fetch (LLLoginService.cs 656-662). <see cref="NoFriendsService"/>
        /// is the <c>m_FriendsService is not null</c> test's false arm, which
        /// leaves <c>friendsList</c> at <c>Array.Empty&lt;OpenSim.Services.Interfaces.FriendInfo&gt;()</c>
        /// whatever <see cref="Friends"/> holds, so a case can show the rule
        /// and not only the list.
        /// </summary>
        public bool NoFriendsService;
        public OpenSim.Services.Interfaces.FriendInfo[] Friends = Array.Empty<OpenSim.Services.Interfaces.FriendInfo>();

        /// <summary>
        /// The <c>BuddList</c> setter (1117-1120) to null. The constructor
        /// always answers a list (259), so this is the only way to reach the
        /// null the tests at 586 and 717 read.
        /// </summary>
        public bool NullBuddyList;

        /// <summary>The welcome message's template (LLLoginService.cs 664-667).</summary>
        public string WelcomeTemplate = "Welcome <USERNAME>!";
        public string First = "Fixture";
        public string Last = "Resident";

        /// <summary>
        /// A destination whose external endpoint is null, so
        /// <c>FillOutRegionData</c> returns at 400 and <c>SimAddress</c> stays
        /// null: a nil member at 517 and an empty String at 624.
        /// </summary>
        public bool NoEndpoint;

        /// <summary>
        /// The region coordinates. The negative case is what the
        /// <c>(uint)</c> cast at 409-410 and the <c>(Int32)</c> at 551-552 and
        /// <c>FromInteger</c> at 690-691 carry as bits.
        /// </summary>
        public int RegionLocX = 1000;
        public int RegionLocY = 2000;
    }

    /// <summary>
    /// The recorded cases. <c>bare</c> is the minimal key set with a library
    /// and the full buddy list, so every conditional key is absent and the LLSD
    /// form is the reply rather than the catch's answer; the nine single-key
    /// cases each turn one conditional on beside it, so an implementation that
    /// writes a key for the wrong field, or writes every conditional
    /// unconditionally, differs from at least one file. <c>all-urls</c> is the
    /// other end: every conditional at once, which is what tells "the first
    /// conditional only" from "each one on its own test".
    /// </summary>
    static List<(string Name, KeyInput Input)> KeyCases() =>
    [
        ("bare", new KeyInput { Friends = BuddyFriends() }),
        ("all-urls", new KeyInput
        {
            Friends = BuddyFriends(),
            SearchUrl = "http://search.example/grid/",
            MapTileUrl = "http://map.example/tiles/",
            ProfileUrl = "http://profiles.example/",
            OpenIdUrl = "http://openid.example/server",
            DestinationsUrl = "http://guide.example/",
            AvatarsUrl = "http://avatars.example/",
            Currency = "USD",
            AgentAppearanceUrl = "http://appearance.example/caps/",
        }),
        ("search", new KeyInput { Friends = BuddyFriends(), SearchUrl = "http://search.example/grid/" }),
        ("agent-appearance", new KeyInput { Friends = BuddyFriends(), AgentAppearanceUrl = "http://appearance.example/caps/" }),
        ("map-server", new KeyInput { Friends = BuddyFriends(), MapTileUrl = "http://map.example/tiles/" }),
        ("profile-server", new KeyInput { Friends = BuddyFriends(), ProfileUrl = "http://profiles.example/" }),
        ("destination-guide", new KeyInput { Friends = BuddyFriends(), DestinationsUrl = "http://guide.example/" }),
        ("avatar-picker", new KeyInput { Friends = BuddyFriends(), AvatarsUrl = "http://avatars.example/" }),
        ("openid", new KeyInput { Friends = BuddyFriends(), OpenIdUrl = "http://openid.example/server" }),
        ("currency", new KeyInput { Friends = BuddyFriends(), Currency = "EUR" }),
        // ClassifiedFee's default is "0" (487), so the absent half of this key
        // is the empty text the service's config answer can be (136).
        ("classified-fee-empty", new KeyInput { Friends = BuddyFriends(), ClassifiedFee = "" }),
        // The case's own two rows, not the shared seven: stored identifiers in
        // upper and mixed-case hex, so BuddyID is the canonical lower-case text
        // 788's ToString answers and not the stored spelling. Every other case's
        // identifiers are lower-case already, so this is the only recording that
        // tells a case-keeping BuddyID apart.
        ("buddies", new KeyInput { Friends = BuddyCaseFriends() }),
        // The fetch's false arm (656-662): a configured list the service never
        // read, so the reply carries the empty one ConvertFriendListItem
        // answers for none.
        ("no-friends-service", new KeyInput { Friends = BuddyFriends(), NoFriendsService = true }),
        ("no-buddy-list", new KeyInput { Friends = BuddyFriends(), NullBuddyList = true }),
        // No library service: inventoryLibRoot stays null (141), so 675's walk
        // throws and the LLSD form is InternalError while the XML-RPC form
        // carries the reply with a nil inventory-lib-root (541).
        ("no-library", new KeyInput { Friends = BuddyFriends(), Sections = new SectionInput { DstZone = "none", FixDaylightSavings = false, Library = false } }),
        ("no-endpoint", new KeyInput { Friends = BuddyFriends(), NoEndpoint = true }),
        ("negative-region", new KeyInput { Friends = BuddyFriends(), RegionLocX = -1, RegionLocY = int.MinValue }),
        ("welcome-twice", new KeyInput { Friends = BuddyFriends(), WelcomeTemplate = "Hello <USERNAME> and <USERNAME>!" }),
        // String.Replace is one pass and does not revisit what it wrote, so the
        // name's own token survives.
        ("welcome-token-in-name", new KeyInput { Friends = BuddyFriends(), First = "<USERNAME>" }),
        ("welcome-none", new KeyInput { Friends = BuddyFriends(), WelcomeTemplate = "Welcome!" }),
    ];

    /// <summary>
    /// The seven friends rows the shared buddy list carries: every case but
    /// <c>buddies</c>, which has its own two (<see cref="BuddyCaseFriends"/>).
    /// Three of the seven reach the reply: <c>TheirFlags == -1</c> is skipped
    /// at 782-783, the three junk identifiers at 785-786 (the short one, the
    /// long one whose head is not a uuid, and the thirty-two-character flat
    /// spelling the length test refuses), and the two rows with the same
    /// identifier and the same flags are both kept, because
    /// <c>AddNewBuddy</c>'s <c>Contains</c> test (1168) compares references on
    /// a class that overrides neither <c>Equals</c> nor <c>GetHashCode</c>
    /// (TB384).
    /// </summary>
    static OpenSim.Services.Interfaces.FriendInfo[] BuddyFriends() =>
    [
        // TheirFlags -1, so 782-783 skips it before the identifier test.
        Friend("00000000-0000-4000-8000-000000000030", myFlags: 7, theirFlags: -1),
        // A valid entry whose stored text carries the universal identifier's
        // other halves: BuddyID is the parsed uuid's text (788), not this, and
        // the two rights come from TheirFlags (789) and MyFlags (790).
        Friend(
            "00000000-0000-4000-8000-000000000031;http://grid.example/;Fixture;Resident;secret",
            myFlags: 5,
            theirFlags: 3),
        // A junk identifier: fewer than 36 characters, refused at 785-786.
        Friend("not-a-uuid", myFlags: 1, theirFlags: 1),
        // A junk identifier that is long enough but whose head is not a uuid.
        Friend("zzzzzzzz-zzzz-4zzz-8zzz-zzzzzzzzzzzz", myFlags: 1, theirFlags: 1),
        // The duplicate: the same identifier and the same two flags again. The
        // Contains test at 1168 compares references on a class that overrides
        // neither Equals nor GetHashCode, so both reach the reply (TB384).
        Friend("00000000-0000-4000-8000-000000000032", myFlags: 4, theirFlags: 2),
        Friend("00000000-0000-4000-8000-000000000032", myFlags: 4, theirFlags: 2),
        // Thirty-two characters, so the length test at 4335-4338 refuses it
        // before any parse: a flat spelling is junk to this method.
        Friend("00000000000040008000000000000033", myFlags: 1, theirFlags: 6),
    ];

    /// <summary>
    /// The two friends rows the <c>buddies</c> case carries, apart from the
    /// seven <see cref="BuddyFriends"/> rows every other case shares. Both
    /// stored identifiers are uuids the length test accepts and the parse
    /// accepts, written in upper and mixed-case hex: the first is thirty-six
    /// characters, so <c>ParseUniversalUserIdentifier</c> (4333-4340) parses
    /// the whole string, and the second carries the universal identifier's
    /// other halves, so it parses the head. The pin's <c>BuddyID</c> is
    /// <c>friendID.ToString()</c> (788), which answers the canonical lower-case
    /// text whatever case the stored identifier was written in, and the
    /// recording is the measurement: <c>request-keys.json</c> carries the upper
    /// and mixed-case spellings and <c>reply-keys-buddies.xml</c> and
    /// <c>.llsd</c> carry the lower-case <c>BuddyID</c>s the pin answered,
    /// re-derivable by <c>cargo xtask login verify</c>. Every other case's
    /// identifiers are lower-case already, so an implementation that echoed the
    /// stored text or kept its case matches all nineteen of them and differs
    /// from this recording alone.
    /// </summary>
    static OpenSim.Services.Interfaces.FriendInfo[] BuddyCaseFriends() =>
    [
        // Upper-case hex, thirty-six characters: the whole-string parse path.
        Friend("00000000-0000-4000-8000-00000000003A", myFlags: 7, theirFlags: 2),
        // A mixed-case head beside the universal identifier's name, URL and
        // secret halves: the head-slice parse path.
        Friend(
            "0000000A-000b-4000-8000-00000000003C;http://grid.example/;Fixture;Resident;secret",
            myFlags: 6,
            theirFlags: 5),
    ];

    /// <summary>
    /// One friends row. The two flags are named at every call site because the
    /// method under test reads <c>TheirFlags</c> first (782) and stores it as
    /// <c>BuddyRightsHave</c> (789) while <c>MyFlags</c> becomes
    /// <c>BuddyRightsGiven</c> (790) — the two are easy to transpose and the
    /// recording is what tells them apart.
    /// </summary>
    static OpenSim.Services.Interfaces.FriendInfo Friend(
        string friend,
        int myFlags,
        int theirFlags) => new()
    {
        PrincipalID = AgentId,
        Friend = friend,
        MyFlags = myFlags,
        TheirFlags = theirFlags,
    };

    static UserAccount KeyAccount(KeyInput input) => new()
    {
        FirstName = input.First,
        LastName = input.Last,
        PrincipalID = AgentId,
    };

    /// <summary>
    /// The destination, as <see cref="Destination"/> builds it but with the
    /// case's own coordinates and endpoint switch.
    /// </summary>
    static OpenSim.Services.Interfaces.GridRegion KeyDestination(KeyInput input)
    {
        var region = new OpenSim.Services.Interfaces.GridRegion
        {
            RegionLocX = input.RegionLocX,
            RegionLocY = input.RegionLocY,
            RegionSizeX = 512,
            RegionSizeY = 256,
            ExternalHostName = input.NoEndpoint ? null : "192.0.2.20",
            InternalEndPoint = new IPEndPoint(IPAddress.Loopback, 9001),
            HttpPort = 9000,
        };
        region.ServerURI = "http://192.0.2.20:9000/";
        return region;
    }

    /// <summary>
    /// LLLoginService.cs 664-667: <c>m_WelcomeMessage.Replace("&lt;USERNAME&gt;",
    /// firstName + " " + lastName)</c>. The replacement is .NET's own
    /// <c>String.Replace</c> and its argument is that line's expression, so what
    /// the recording captures is the pin's behaviour and not a transcription
    /// of it; only the two arguments are the row's.
    /// </summary>
    static string KeyWelcome(KeyInput input) =>
        input.WelcomeTemplate.Replace("<USERNAME>", input.First + " " + input.Last);

    /// <summary>
    /// The pin's real <c>LLLoginResponse</c> built through its main constructor
    /// (238-316) over one case's inputs, with the two things
    /// <c>LLLoginService</c> does around it: the welcome replacement before the
    /// call (664-667) and <c>AgentAppearanceServiceURL</c> after it (684-685).
    /// </summary>
    static LLLoginResponse KeyedReply(KeyInput input)
    {
        var sections = input.Sections;
        var reply = new LLLoginResponse(
            KeyAccount(input), Circuit(), Info(new Vector3(100, 200, 300), new Vector3(0.5f, -0.125f, 0)),
            KeyDestination(input), Skeleton(sections),
            input.NoFriendsService ? Array.Empty<OpenSim.Services.Interfaces.FriendInfo>() : input.Friends,
            Library(sections),
            "last", "start", Vector3.Zero, new Vector3(0.75f, -0.25f, 12.5f),
            Gestures(sections.Gestures), KeyWelcome(input), Home(sections.Home), ClientIp(),
            input.MapTileUrl, input.ProfileUrl, input.OpenIdUrl, input.SearchUrl,
            input.Currency, sections.DstZone, input.DestinationsUrl, input.AvatarsUrl,
            RealId, input.ClassifiedFee, 60,
            null, null, true);
        if (input.NullBuddyList)
            reply.BuddList = null;
        // 685: set after construction rather than threaded through the
        // twenty-nine arguments, as the comment at 684 says.
        reply.AgentAppearanceServiceURL = input.AgentAppearanceUrl;
        return reply;
    }

    /// <summary>
    /// The same OSD with every map's members in ordinal key order and every
    /// array in its own order. The reply's inner hashes come from
    /// <c>ArrayListToOSDArray</c> (734-747), which walks a real
    /// <c>Hashtable</c> (740) and so enumerates in a per-process order; without
    /// this fold the two forms would differ between runs and <c>verify</c>
    /// would be a coin toss. The top level is folded too, so
    /// <c>request-keys.json</c> carries the pin's own top-level order beside
    /// every case: an <c>OSDMap</c> keeps insertion order, so that order is
    /// deterministic and is the one Ferroan's port reproduces.
    /// </summary>
    static OSD OrderedOsd(OSD osd)
    {
        if (osd is OSDMap map)
        {
            var sorted = new OSDMap();
            var keys = new List<string>(map.Keys);
            keys.Sort(StringComparer.Ordinal);
            foreach (var key in keys)
                sorted[key] = OrderedOsd(map[key]);
            return sorted;
        }
        if (osd is OSDArray array)
        {
            var copy = new OSDArray();
            foreach (OSD item in array)
                copy.Add(OrderedOsd(item));
            return copy;
        }
        return osd;
    }

    /// <summary>
    /// Both serializers for every case (P1.13f, Q36f): the reply's key sets
    /// through <c>ToHashtable</c> (492-610) and <c>ToOSDMap</c> (612-732) over
    /// one fixed input set each.
    /// </summary>
    static void Keys(SortedDictionary<string, byte[]> outputs, string revision)
    {
        var cases = KeyCases();
        var recorded = new List<(string Name, KeyInput Input, List<string> TopKeys)>();
        foreach (var (name, input) in cases)
        {
            var reply = KeyedReply(input);

            var table = reply.ToHashtable();
            table["seconds_since_epoch"] = FixedSecondsSinceEpoch;
            outputs[$"reply-keys-{name}.xml"] =
                Serialize(new XmlRpcResponse { Value = Ordered(table) });

            var osd = reply.ToOSDMap();
            // The pin's own top-level member order, read before the fold. An
            // OSDMap keeps insertion order, so this is deterministic and is the
            // order Ferroan's to_osd_map reproduces.
            var topKeys = osd is OSDMap top ? new List<string>(top.Keys) : [];

            // The wall clock again, at 631, and only when the reply survived
            // the catch at 726-731: the InternalError map has no such member
            // and writing one would invent it.
            if (osd is OSDMap live && live.Keys.Contains("seconds_since_epoch"))
                live["seconds_since_epoch"] = OSD.FromInteger(FixedSecondsSinceEpoch);
            outputs[$"reply-keys-{name}.llsd"] =
                OSDParser.SerializeLLSDXmlBytes(OrderedOsd(osd));

            recorded.Add((name, input, topKeys));
        }
        outputs["request-keys.json"] =
            Encoding.UTF8.GetBytes(KeysJson(revision, recorded) + "\n");
    }

    /// <summary>
    /// Every case's inputs, the two members the recordings fix, and the pin's
    /// own top-level LLSD member order.
    /// </summary>
    static string KeysJson(
        string revision,
        List<(string Name, KeyInput Input, List<string> TopKeys)> cases)
    {
        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The reply's two key sets and both serializers (P1.13f, Q36f). Each case builds " +
                "the pin's real LLLoginResponse through its twenty-nine-argument constructor " +
                "(LLLoginResponse.cs 238-316) over the fixed inputs recorded below, with the two " +
                "things LLLoginService.cs does around it: the welcome message's " +
                "\"<USERNAME>\" replacement (664-667), whose replacement text is .NET's own " +
                "String.Replace, and AgentAppearanceServiceURL assigned after the constructor " +
                "returns (684-685). Each case is recorded twice: reply-keys-<case>.xml is " +
                "ToHashtable (492-610) as BaseHttpServer serializes it, and reply-keys-<case>.llsd " +
                "is ToOSDMap (612-732) through OSDParser.SerializeLLSDXmlBytes. Every case fixes " +
                "DSTZone to \"none\", whose arm (281-283) consults neither a zone nor the clock, " +
                "so daylight_savings is the N the constructor wrote and the only member that " +
                "reads the wall clock is seconds_since_epoch (525, 631), which both files fix as " +
                "reply-success.xml and reply-sections-*.xml already fix it; the LLSD form's copy " +
                "is written only when the member is there, because the no-library case answers " +
                "the catch's InternalError map (726-731) and has none. " +
                "WHAT THE MEMBER ORDER IS: both files fold every map's members into ordinal key " +
                "order. The XML-RPC half would be folded anyway, because a Hashtable of strings " +
                "enumerates in a per-process order and XmlRpcResponseSerializer writes members in " +
                "ordinal key order. The LLSD half needs the fold for a second reason: the hashes " +
                "inside its arrays come from ArrayListToOSDArray (734-747), which walks a real " +
                "Hashtable at 740, so their member order is not fixed by the pin either. The top " +
                "level of an OSDMap does keep insertion order, so osd_top_level_keys records the " +
                "pin's own order for every case and that is the order Ferroan's to_osd_map " +
                "reproduces; the folded files are what verify re-derives. " +
                "WHAT EACH CASE PROVES: bare is the minimal key set with a library and the full " +
                "buddy list and every conditional URL text empty, so the only conditional keys " +
                "it carries are buddy-list and classified_fee, whose input is the default 0; " +
                "the nine single-key cases turn one on or off beside it - seven a URL the pin " +
                "writes only when the text is not empty, currency, and the empty classified_fee " +
                "- so a key written for the wrong field differs; " +
                "all-urls turns all ten on at once, which is what tells a first-conditional-only " +
                "implementation from one that tests each. buddies carries two rows of its own, " +
                "not the shared seven: stored identifiers in upper and mixed-case hex, so its " +
                "recorded BuddyIDs are the canonical lower-case texts 788's friendID.ToString() " +
                "answers; every other case's identifiers are lower-case already, so an " +
                "implementation that echoed the stored text or kept its case matches all " +
                "nineteen of them and differs from this recording alone. no-friends-service " +
                "models 656-662's " +
                "false arm by configuring a list the service never read, so the reply carries the " +
                "empty one ConvertFriendListItem (777-794) answers for none and buddy-list is " +
                "present and empty rather than absent; no-buddy-list nulls the BuddList setter " +
                "(1117-1120), which no path the service runs reaches, and the key is then absent " +
                "from both forms; no-library leaves inventoryLibRoot null (141), so 675's walk " +
                "throws into the catch at 726-731 and the LLSD file is " +
                "failed-internal-error.llsd's three members while the XML-RPC file carries the " +
                "reply with a nil inventory-lib-root (541) - TB350. no-endpoint leaves SimAddress " +
                "null (400), which is a nil member at 517 and an empty String at 624. " +
                "negative-region drives the (uint) cast at 409-410 through both the (Int32) at " +
                "551-552 and OSD.FromInteger at 690-691. The three welcome cases are the " +
                "replacement's one pass: twice, absent, and a first name that is itself the token, " +
                "which String.Replace leaves as written.");
            json.WriteStartObject("fixed_members");
            json.WriteNumber("seconds_since_epoch", FixedSecondsSinceEpoch);
            json.WriteString("dst_zone", "none");
            json.WriteString("daylight_savings", "not fixed: the \"none\" arm (281-283) reads no clock");
            json.WriteEndObject();
            json.WriteStartArray("cases");
            foreach (var (name, input, topKeys) in cases)
            {
                json.WriteStartObject();
                json.WriteString("case", name);
                json.WriteString("xml", $"reply-keys-{name}.xml");
                json.WriteString("llsd", $"reply-keys-{name}.llsd");
                json.WriteString("search_url", input.SearchUrl);
                json.WriteString("map_tile_url", input.MapTileUrl);
                json.WriteString("profile_url", input.ProfileUrl);
                json.WriteString("open_id_url", input.OpenIdUrl);
                json.WriteString("destinations_url", input.DestinationsUrl);
                json.WriteString("avatars_url", input.AvatarsUrl);
                json.WriteString("currency", input.Currency);
                json.WriteString("classified_fee", input.ClassifiedFee);
                json.WriteString("agent_appearance_service_url", input.AgentAppearanceUrl);
                json.WriteString("welcome_template", input.WelcomeTemplate);
                json.WriteString("first", input.First);
                json.WriteString("last", input.Last);
                json.WriteString("message", KeyWelcome(input));
                json.WriteBoolean("no_friends_service", input.NoFriendsService);
                json.WriteBoolean("null_buddy_list", input.NullBuddyList);
                json.WriteBoolean("library", input.Sections.Library);
                json.WriteBoolean("gestures", input.Sections.Gestures);
                json.WriteBoolean("no_endpoint", input.NoEndpoint);
                json.WriteNumber("region_loc_x", input.RegionLocX);
                json.WriteNumber("region_loc_y", input.RegionLocY);
                // The list the fetch produced, before 656-662's rule, and the
                // rule's own switch: friends_configured is what GetFriends would
                // have answered and no_friends_service says whether it ran.
                var friends = input.NoFriendsService ? Array.Empty<OpenSim.Services.Interfaces.FriendInfo>() : input.Friends;
                json.WriteStartArray("friends_configured");
                foreach (var friend in input.Friends)
                {
                    json.WriteStartObject();
                    json.WriteString("friend", friend.Friend);
                    json.WriteNumber("my_flags", friend.MyFlags);
                    json.WriteNumber("their_flags", friend.TheirFlags);
                    json.WriteEndObject();
                }
                json.WriteEndArray();
                json.WriteStartArray("friends_fetched");
                foreach (var friend in friends)
                {
                    json.WriteStartObject();
                    json.WriteString("friend", friend.Friend);
                    json.WriteNumber("my_flags", friend.MyFlags);
                    json.WriteNumber("their_flags", friend.TheirFlags);
                    json.WriteEndObject();
                }
                json.WriteEndArray();
                // The pin's own top-level member order, read before the fold.
                json.WriteStartArray("osd_top_level_keys");
                foreach (var key in topKeys)
                    json.WriteStringValue(key);
                json.WriteEndArray();
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

    #endregion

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

    #region Q36d OSD numbers

    /// <summary>
    /// The connector's answer reads (Q36d): the shipped OSD package's
    /// <c>AsString</c> over the exponent-range table's reals and over the
    /// JSON reader's number members, the package's <c>AsReal</c> beside the
    /// version branch's own <c>float.Parse</c> under
    /// <c>Culture.FormatProvider</c> (SimulationServiceConnector.cs
    /// 364-381, the parse at 377-378) over every parse-table text, and the
    /// package's three member reads over the JSON member forms the
    /// launch's answers carry. The table tests in
    /// <c>crates/ferroan-services/src/login/launch.rs</c> read their
    /// expected values from this recording and nowhere else, so
    /// the spellings and grammars regenerate at the pin with
    /// <c>cargo xtask login generate</c> and <c>verify</c> re-derives them
    /// byte for byte.
    /// </summary>
    static string OsdNumbers(string revision)
    {
        // The spelling table: the thirty-two doubles the exponent-range
        // test carries, each through the package's own AsString. The value
        // is recorded in its round-trip form so the test feeds the port the
        // same double the package saw.
        double[] reals =
        {
            0.0, -0.0, 1.0, -1.0, 0.5, 1.5, -2.5, 0.1, 0.3,
            0.0001, 1e-5, 1e-6, 1e-7, 1e-300, 5e-324,
            1e14, 1e15, 1e16, 1e17, 1e20, double.MaxValue,
            123456789012345.0, 1234567890123456.0, 12345678901234567.0,
            0.1 + 0.2, 9.999999999999999e-5, -1e20,
            1e100, 1e-100, 1.5e-300, -5e-324, 12345.6789,
        };

        // The reader table: the four JSON number texts the same test feeds
        // the port's reader, each through the package's own JSON parser,
        // which answers the member's type beside its spelling.
        string[] readers = { "1e20", "-0.0", "0.00001", "3" };

        // The parse table: every text the two grammar tests carry, through
        // both of the pin's parses — the package's AsReal, which answers
        // the NaN word and zeroes every refusal under the culture the pin
        // installs, the well-spelled Infinity words included (the recording's
        // own note names why), and the version branch's float.Parse under
        // the connector's fixed en-US provider, which answers the NaN word,
        // throws on the Infinity words and overflows to infinity. The float
        // is recorded widened to the double it fills, losslessly.
        string[] texts =
        {
            // The grammar both parses share, the test's accepted table.
            " 1.5", "1.5 ", "\t1.5\n", "+1.5", "1e20", "1E+20", "1E-05",
            "1,000", "1,00", "10,00", "1,000,000", "1,000.5", " .5", "5.",
            "-.5", "1.5e+3", "1.5E3", "  +1.5  ", "1e40", "0.3", "5",
            // The refusals both make, the test's refused table.
            "", "   ", "1.5.0", "0x10", "1.5e", ".e5", "1_000", "1 000",
            "1.2.3", "--1", "++1", "\u00A01.5", "\u30001.5", "iNf", "inf",
            "Infinity",
            // The words and the signed zero the AsReal rows carry.
            "NaN", "nan", "+Infinity", "-Infinity", "-0",
        };

        using var stream = new MemoryStream();
        using (var json = new Utf8JsonWriter(stream, new JsonWriterOptions { Indented = true }))
        {
            json.WriteStartObject();
            json.WriteString("revision", revision);
            json.WriteString("note",
                "The connector's number reads: the shipped OSD package's AsString over the exponent-range table's reals and over the JSON reader's number members, and the package's AsReal beside the version branch's float.Parse under Culture.FormatProvider over every parse-table text — the value each answered, the float widened to the double it fills, or the exception it threw. Both parses run under the culture the pin's handler installs (BaseHttpServer.cs 620, Culture.SetCurrentCulture's fixed en-US), and the recording is of that culture: the package's AsReal matches the Infinity words against the current culture's positive-infinity symbol, which is the word under the invariant culture and U+221E under en-US on Linux, so every Infinity word records the parse's 0 here and the scratch probe that measured them under the host's default culture recorded the artifact. The `float_to_string` section measures the raw `float.ToString()` and the `Vector3.ToString()` compound the launch's two vector members ride in (316 and AgentCircuitData.cs 214) under the same culture, over the reachable domain — the uri branch's decimal texts, the stored rows' bits, the band boundaries and the specials. The `member_reads` section measures the package's AsBoolean, AsString and AsReal over the JSON member forms the launch's answers carry — the two success reads, the carried_riders capability and the version members — so the coercion grammar the launch's read helpers rest on is the recording's on the wire's own forms, the one-member containers' content arm included.");
            json.WriteStartArray("real_string");
            foreach (var value in reals)
            {
                json.WriteStartObject();
                json.WriteString("value", value.ToString("R", CultureInfo.InvariantCulture));
                json.WriteString("spelling", OSD.FromReal(value).AsString());
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteStartArray("json_reader");
            foreach (var text in readers)
            {
                var member = ((OSDMap)OSDParser.Deserialize("{\"r\": " + text + "}"))["r"];
                json.WriteStartObject();
                json.WriteString("text", text);
                json.WriteString("type", member.Type.ToString());
                json.WriteString("spelling", member.AsString());
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteStartArray("number_parse");
            foreach (var text in texts)
            {
                json.WriteStartObject();
                json.WriteString("text", text);
                json.WriteString("as_real",
                    OSD.FromString(text).AsReal().ToString("R", CultureInfo.InvariantCulture));
                try
                {
                    var parsed = (double)float.Parse(text, Culture.FormatProvider);
                    json.WriteString("float_parse",
                        parsed.ToString("R", CultureInfo.InvariantCulture));
                }
                catch (Exception e)
                {
                    json.WriteString("float_parse_exception", e.GetType().Name);
                }
                json.WriteEndObject();
            }
            json.WriteEndArray();

            // The writer table: the launch's bodies go through the package's
            // own JSON serializer (WebUtil.cs 609/614), and its Real spelling
            // is not AsString's — the fixed form carries a ".0" the bare text
            // lacks, the exponent form is .NET's upper-case E, and the two
            // special words answer "Infinity.0" and "NaN.0", which is not
            // valid JSON on either side of the wire. Each row records the
            // member text the serializer answers for the value, so the
            // writer's port rests on this and not on a reading of .NET's
            // formatter. The values are the reachable domain: the floats the
            // launch widens at the OSD.FromReal call site, the boundaries the
            // shortest-round-trip digits cross, and the three specials.
            double[] written =
            {
                (double)0.3f, (double)0.8f, (double)0.55f, (double)1.85f,
                5, -2.5, 1e16, 1e-4, (double)1e-4f, 9.999999999999999e-5,
                1e17, (double)1e20f, -1e20, (double)float.MaxValue, (double)1e-5f,
                1e39, double.PositiveInfinity, double.NegativeInfinity, double.NaN,
            };
            const string memberPrefix = "{\"InboundVersion\":";
            json.WriteStartArray("json_writer");
            foreach (var value in written)
            {
                var map = new OSDMap { ["InboundVersion"] = OSD.FromReal(value) };
                var serialized = OSDParser.SerializeJsonString(map);
                if (!serialized.StartsWith(memberPrefix, StringComparison.Ordinal)
                    || !serialized.EndsWith("}", StringComparison.Ordinal))
                    throw new InvalidOperationException("writer row shape: " + serialized);
                json.WriteStartObject();
                json.WriteString("value", value.ToString("R", CultureInfo.InvariantCulture));
                json.WriteString("text", serialized[memberPrefix.Length..^1]);
                json.WriteEndObject();
            }
            json.WriteEndArray();

            // The float-spelling table: the launch's two vector members ride
            // the raw float.ToString() inside Vector3.ToString() — 316's
            // position.ToString() for the access question and
            // AgentCircuitData.cs 214's startpos.ToString() for the create —
            // under the culture the pin installs, so the section measures the
            // runtime's own spelling rather than resting on either neighbour
            // (AsString's lower-case exponent form, the writer's ".0"). The
            // values are the reachable domain: the uri branch's non-negative
            // decimal texts (the regex at 699 admits digits and at most one
            // dot, and 811-813 parses them under Culture.NumberFormatInfo),
            // the stored rows' bits the home and last branches carry, the
            // boundaries the shortest-round-trip digits cross, and the three
            // specials. Each row records the value's round-trip text, the raw
            // spelling and the compound the member carries.
            float[] floats =
            {
                0f, -0.0f, 1f, -1f, 0.5f, 128f, 127.5f, 129.25f, 511.5f,
                0.3f, 0.8f, 1.85f, 16777216f, 16777218f, 1234567f, 0.0001f,
                0.00005f, 1e-5f, 1e-6f, 1e-45f, 1e14f, 1e15f, 1e16f, 1e17f,
                1e20f, float.MaxValue, -1e-5f, -1e20f, float.NaN,
                float.PositiveInfinity, float.NegativeInfinity,
                // The fixed-notation side's boundary rows: the exponent the
                // digit count reaches (1200's e=3 over n=2, 12340's e=4 over
                // n=4), the single-digit mantissas past the measured 16777218
                // (1e7 through 1e13), the eight-digit integer below it
                // (12345678) and the two decimal edges (e=-4 fixed, e=-5
                // scientific with digits behind the point). The second
                // boundary row set narrows the exponent the single-digit
                // mantissas switch at (1e9 through 1e12) and asks whether the
                // digit count moves it (120000000 at e=8 over n=2,
                // 1200000000 at e=9, 123450000 at e=8 over n=5).
                1200f, 12340f, 1e7f, 1e8f, 1e13f, 12345678f,
                0.00012345f, 0.000012345f,
                1e9f, 1e10f, 1e11f, 1e12f,
                120000000f, 1200000000f, 123450000f,
            };
            json.WriteStartArray("float_to_string");
            foreach (var value in floats)
            {
                json.WriteStartObject();
                json.WriteString("value", value.ToString("R", CultureInfo.InvariantCulture));
                json.WriteString("spelling", value.ToString());
                json.WriteString("vector", new Vector3(value, 0f, 0f).ToString());
                json.WriteEndObject();
            }
            json.WriteEndArray();

            // The member-reads table: the JSON member forms the launch's
            // answers carry — the two success reads (133/138/146/153 and
            // 342/360), the carried_riders capability (EntityTransferContext
            // .cs 64-70's ReadAnswer, called at 349 and 355) and the version
            // members (364-381) — through the package's own three reads. Each
            // row records the form, the type the package's parser answers for
            // it, and AsBoolean, AsString and AsReal on that member, so the
            // launch's read helpers rest on a measured grammar over the
            // wire's own forms rather than a reading of the package. The
            // forms cover every JSON value: the booleans; the integers and
            // reals with the zeros and the negative zero the coerce rows
            // discriminate; the strings — the three rejects the override
            // names (the empty, "0" and "false" under ignore-case), the
            // casing row and the untrimmed trailing-space accept; the null
            // the lenient indexer answers Unknown on; and the empty and
            // one-member containers, whose content the package answers true
            // on.
            string[] members =
            {
                "true", "false",
                "0", "1", "-3", "2.5", "0.0", "-0.0",
                "\"\"", "\"0\"", "\"false\"", "\"FALSE\"",
                "\"yes\"", "\"true\"", "\"False \"",
                "null",
                "{}", "{\"a\":1}", "[]", "[\"x\"]",
            };
            json.WriteStartArray("member_reads");
            foreach (var text in members)
            {
                var member = ((OSDMap)OSDParser.Deserialize("{\"m\": " + text + "}"))["m"];
                json.WriteStartObject();
                json.WriteString("text", text);
                json.WriteString("type", member.Type.ToString());
                json.WriteBoolean("bool", member.AsBoolean());
                json.WriteString("string", member.AsString());
                try
                {
                    json.WriteString(
                        "real",
                        member.AsReal().ToString("R", CultureInfo.InvariantCulture));
                }
                catch (Exception e)
                {
                    json.WriteString("real_exception", e.GetType().Name);
                }
                json.WriteEndObject();
            }
            json.WriteEndArray();
            json.WriteEndObject();
        }
        return Encoding.UTF8.GetString(stream.ToArray());
    }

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