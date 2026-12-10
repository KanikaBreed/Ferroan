// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Collections;
using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Xml;
using Microsoft.Extensions.Logging;
using Nini.Config;
using Nwc.XmlRpc;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Framework.Console;
using OpenSim.Region.CoreModules.Scripting.XMLRPC;
using OpenSim.Region.Framework.Interfaces;

/// <summary>
/// The XML-RPC remote-data bodies the pinned <c>XMLRPCModule</c> produces
/// (Q568, P4.36). <c>Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs</c>
/// is compiled from the pin into this program, not copied into Ferroan, and the
/// real class runs here: <c>Initialise</c> reads <c>[XMLRPC] XmlRpcPort</c>, and
/// the channel map, the inbound queue, the reply match and <c>SendRemoteData</c>
/// are the module's own methods.
/// <para>
/// An inbound case is a wire body read with <c>XmlRpcRequestDeserializer</c> and
/// given to <c>XmlRpcRemoteData</c> the way <c>BaseHttpServer.HandleXmlRpcRequests</c>
/// (1175-1287) does: the caller endpoint, the request URI and the
/// X-Forwarded-For value are appended to <c>Params</c>, and the reply is written
/// with <c>XmlRpcResponseSerializer</c> on an unformatted UTF-8 writer with no
/// byte-order mark. The script side pumps <c>GetNextCompletedRequest</c> and
/// answers with <c>RemoteDataReply</c> from this thread while the handler waits,
/// as a region's script engine does.
/// </para>
/// <para>
/// An outbound case points <c>SendRemoteData</c> at a loopback listener this
/// program runs, with that endpoint in
/// <c>[Network] OutboundDisallowForUserScriptsExcept</c> so the pin's own
/// <c>OutboundUrlFilter</c> lets it through. The listener records the request
/// body the module put on the wire.
/// </para>
/// <para>
/// A struct's member order is not reproducible from the pin: the module fills a
/// <c>Hashtable</c>, and .NET randomizes string hashes per process, so the live
/// server writes members in an order that changes every run. Replies are
/// therefore recorded with members in ordinal key order, the canonicalization
/// <c>tools/login-oracle</c> uses, and every literal line names its members.
/// </para>
/// </summary>
static class Program
{
    static readonly CultureInfo HarnessCulture = CultureInfo.GetCultureInfo("en-US");

    /// <summary>
    /// Every character XML 1.0 content cannot carry — U+0001 through U+0008,
    /// U+000B, U+000C and U+000E through U+001F — with CR, TAB and LF beside them, plus DEL (U+007F) and NEL (U+0085),
    /// which XML 1.0 content allows, so the reference arm's boundary is
    /// measured beside the set. Script-supplied text reaches both serializers verbatim, and the
    /// two writer cases post this so the rule for these characters is measured
    /// rather than read off the five entities `reply-escaped` and
    /// `send-escaped` carry.
    /// </summary>
    const string ControlText =
        "a\u0001\u0002\u0003\u0004\u0005\u0006\u0007\u0008\u000B\u000C\u000E\u000F"
        + "\u0010\u0011\u0012\u0013\u0014\u0015\u0016\u0017\u0018\u0019\u001A\u001B\u001C\u001D\u001E\u001F\r\t\n\u007F\u0085z";

    static readonly LogSink Log = new();
    static readonly SortedDictionary<string, string> Lines = new(StringComparer.Ordinal);
    static readonly SortedDictionary<string, byte[]> Files = new(StringComparer.Ordinal);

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
            Console.Error.WriteLine("usage: XmlRpcOracle generate|verify <dir> --revision <sha>");
            return 2;
        }

        // This suite records no runtime-specific text: no exception message, no
        // culture-formatted number, no wall-clock value. The siblings that do
        // name one runtime exactly; here the recorded runtime goes into
        // digest.json for drift visibility, and verify compares the pin, the
        // culture, the module, the case count and the digest by field: a run
        // on another patch that changes a recorded byte fails verify on the
        // digest, and a run whose patch changed no byte passes however the
        // runner's patch number moved.
        var description = RuntimeInformation.FrameworkDescription;
        if (!description.Contains(".NET 10.", StringComparison.Ordinal))
        {
            Console.Error.WriteLine("runtime " + description);
            return 1;
        }

        CultureInfo.CurrentCulture = HarnessCulture;
        CultureInfo.CurrentUICulture = HarnessCulture;
        // WorkManager's type initializer registers a console command (55-72).
        MainConsole.Instance ??= new MockConsole();
        LoggerProvider.LoggerFactory = Log.Factory;

        try
        {
            Gate();
            Channels();
            Inbound();
            Outbound();
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine("xmlrpc: " + ex.GetType().Name + ": " + ex.Message);
            return 1;
        }
        finally
        {
            WebUtil.SharedSocketsHttpHandlerNoRedir = null;
            WebUtil.SharedSocketsHttpHandler = null;
        }

        var canonical = new StringBuilder();
        foreach (var line in Lines.Values)
        {
            canonical.Append(line);
            canonical.Append('\n');
        }
        var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToString())))
            .ToLowerInvariant();

        Files["digest.json"] = Encoding.UTF8.GetBytes(JsonSerializer.Serialize(new Dictionary<string, object>
        {
            ["runtime"] = description,
            ["pin"] = revision,
            ["culture"] = "en-US",
            ["module"] = "Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs",
            ["cases"] = Lines.Count,
            ["digest"] = digest,
        }, new JsonSerializerOptions { WriteIndented = true }) + "\n");

        Files["literals.json"] = Encoding.UTF8.GetBytes(JsonSerializer.Serialize(
            Lines.Select(entry => new Dictionary<string, string>
            {
                ["id"] = entry.Key,
                ["line"] = entry.Value,
            }).ToList(), new JsonSerializerOptions { WriteIndented = true }) + "\n");

        Directory.CreateDirectory(fixtures);
        var failed = false;
        foreach (var (name, bytes) in Files)
        {
            var path = Path.Combine(fixtures, name);
            if (writing)
            {
                File.WriteAllBytes(path, bytes);
                Console.WriteLine($"xmlrpc: wrote {path}");
            }
            else if (RawCaptures.Contains(name))
            {
                // A raw capture keeps the order the runtime produced, so it
                // cannot be compared byte for byte. It is compared after
                // canonicalization and by length, which is the whole of what
                // its fixture row claims: the same bytes in another order.
                if (!File.Exists(path))
                {
                    Console.Error.WriteLine($"xmlrpc: {name} does not match the pinned C#");
                    failed = true;
                }
                else if (Overlong(path, name))
                {
                    failed = true;
                }
                else
                {
                    var onDisk = File.ReadAllBytes(path);
                    if (onDisk.Length != bytes.Length
                        || !CanonicalRequest(onDisk).AsSpan()
                            .SequenceEqual(CanonicalRequest(bytes)))
                    {
                        Console.Error.WriteLine(
                            $"xmlrpc: {name} differs in more than member order");
                        failed = true;
                    }
                }
            }
            else if (!File.Exists(path))
            {
                Console.Error.WriteLine($"xmlrpc: {name} does not match the pinned C#");
                failed = true;
            }
            else if (Overlong(path, name))
            {
                failed = true;
            }
            else if (name == "digest.json")
            {
                // The one recorded file whose bytes include a runtime field no
                // fixture can pin: compared by field, see DigestMatches.
                if (!DigestMatches(path, bytes))
                {
                    failed = true;
                }
            }
            else if (!File.ReadAllBytes(path).AsSpan().SequenceEqual(bytes))
            {
                Console.Error.WriteLine($"xmlrpc: {name} does not match the pinned C#");
                failed = true;
            }
        }
        if (!failed)
            Console.WriteLine($"xmlrpc: {Lines.Count} cases, digest {digest}");
        return failed ? 1 : 0;
    }

    // ---------------------------------------------------------------- cases

    /// <summary>`[XMLRPC] XmlRpcPort` and the `IsEnabled` gate (86-90, 102-125, 189-192).</summary>
    static void Gate()
    {
        foreach (var (id, port) in new[]
                 {
                     ("gate-port-zero", "0"),
                     ("gate-port-set", "9100"),
                     ("gate-port-negative", "-1"),
                     ("gate-port-unparsable", "not-a-number"),
                 })
        {
            var module = Module(port);
            Line(id, $"enabled={module.IsEnabled()} port={module.Port}");
        }

        var absent = new IniConfigSource();
        absent.AddConfig("Network");
        var missing = new XMLRPCModule();
        missing.Initialise(absent);
        Line("gate-port-missing", $"enabled={missing.IsEnabled()} port={missing.Port}");
    }

    /// <summary>`OpenXMLRPCChannel`, `CloseXMLRPCChannel`, `DeleteChannels` (212-270, 317-321).</summary>
    static void Channels()
    {
        var item = new UUID("00000000-0000-4000-8000-000000000001");
        var other = new UUID("00000000-0000-4000-8000-000000000002");

        var module = Module("9100");
        var first = module.OpenXMLRPCChannel(7, item, UUID.Zero);
        var second = module.OpenXMLRPCChannel(7, item, new UUID("00000000-0000-4000-8000-000000000009"));
        var elsewhere = module.OpenXMLRPCChannel(7, other, UUID.Zero);
        Line("channel-random",
            $"not-zero={first != UUID.Zero} well-formed={first.ToString().Length == 36} "
            + $"same-item-returns-first={second.Equals(first)} other-item-differs={!elsewhere.Equals(first)}");

        module = Module("9100");
        var proposed = new UUID("00000000-0000-4000-8000-00000000000a");
        Line("channel-proposed", $"returned={module.OpenXMLRPCChannel(3, item, proposed)}");

        module = Module("9100");
        var closed = new UUID("00000000-0000-4000-8000-00000000000b");
        module.OpenXMLRPCChannel(3, item, closed);
        module.CloseXMLRPCChannel(closed);
        var reopened = module.OpenXMLRPCChannel(3, item, closed);
        Line("channel-close-then-reopen", $"returned={reopened} reopened={reopened.Equals(closed)}");

        // `DeleteChannels` (249-270) adds the *item* id to its list and then
        // removes that id from `m_openChannels`, which is keyed by *channel* id,
        // so it deletes nothing unless an item id happens to be a channel key.
        // An answered channel is an open one and a closed channel faults
        // `Invalid channel` at once, so this records both answers without
        // waiting for either handler's 9 s timeout.
        module = Module("9100");
        var kept = new UUID("00000000-0000-4000-8000-00000000000c");
        var dropped = new UUID("00000000-0000-4000-8000-00000000000d");
        module.OpenXMLRPCChannel(3, item, kept);
        module.OpenXMLRPCChannel(3, other, dropped);
        module.DeleteChannels(item);
        var answer = new Action<XMLRPCModule, IXmlRpcRequestInfo>((m, info) =>
            m.RemoteDataReply(info.GetChannelKey().ToString(), info.GetMessageID().ToString(), "pong", 7));
        var keptRan = Handler(module, Request(kept, "5", "ping"), answer);
        var droppedRan = Handler(module, Request(dropped, "5", "ping"), answer);
        Line("channel-delete-by-item", $"kept={FaultOf(keptRan)} dropped={FaultOf(droppedRan)}");
    }

    /// <summary>
    /// `XmlRpcRemoteData` (456-515), the reply match (279-308), the queue drain
    /// (324-380) and the three outcomes the row names.
    /// </summary>
    static void Inbound()
    {
        var item = new UUID("00000000-0000-4000-8000-000000000001");
        var channel = new UUID("00000000-0000-4000-8000-000000000010");

        // A queued request the script side drains, then answers by message id.
        var module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        Log.Lines.Clear();
        var ran = Handler(module, Request(channel, "5", "ping"),
            (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(), info.GetMessageID().ToString(), "pong", 7));
        var queued = ran.Queued;
        Line("queue-next-request",
            $"local-id={queued?.GetLocalID()} item-id={queued?.GetItemID()} channel={queued?.GetChannelKey()} "
            + $"str-val={queued?.GetStrVal()} int-value={queued?.GetIntValue()} "
            + $"message-id-not-zero={queued != null && queued.GetMessageID() != UUID.Zero}");
        Files["reply-by-message-id.xml"] = ran.Bytes;
        Line("reply-by-message-id",
            $"fault={FaultOf(ran)} pending-after={module.hasRequests()} logs={Log.Lines.Count}");

        // The same request answered with a zero message id: matched by channel.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        ran = Handler(module, Request(channel, "5", "ping"),
            (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(), UUID.Zero.ToString(), "pong", 7));
        Files["reply-by-channel.xml"] = ran.Bytes;
        Line("reply-by-channel", $"fault={FaultOf(ran)} pending-after={module.hasRequests()}");

        // What the reply serializer writes for text carrying the five entities.
        // `XmlTextWriter` escapes `&`, `<` and `>` in content and leaves a quote;
        // Ferroan's `xml::escape` writes all five, so this decides which one the
        // fixture records.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        ran = Handler(module, Request(channel, "5", "ping"),
            (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(),
                info.GetMessageID().ToString(), "a<b>&\"c'd", 7));
        Files["reply-escaped.xml"] = ran.Bytes;
        Line("reply-escaped", $"fault={FaultOf(ran)}");

        // The reply serializer's rule for the characters XML 1.0 content cannot
        // carry and for CR: `reply-escaped` measures the five entities only, and
        // script text reaches `XmlRpcResponseSerializer` verbatim. A throw inside
        // the serialization lands in `ran.Thrown`; the line names its type and
        // never its message, which is runtime-specific. The bytes, when there are
        // any, are the serializer's own output for the text.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        ran = Handler(module, Request(channel, "5", "ping"),
            (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(),
                info.GetMessageID().ToString(), ControlText, 7));
        var replyThrown = ran.Thrown?.GetType().Name ?? "none";
        Line("reply-control-text", $"thrown={replyThrown} fault={FaultOf(ran)}");
        if (ran.Bytes.Length > 0)
            Files["reply-control-text.xml"] = ran.Bytes;

        // NUL beside it in the reply direction: the character no XML version can
        // carry, and the first the self-review named. `ran.Bytes` is the
        // serializer's own output with no round trip through the deserializer,
        // so the recorded bytes answer what the writer does with it even if a
        // reader would refuse them back; the line names the throw type should
        // the serializer refuse the text outright.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        ran = Handler(module, Request(channel, "5", "ping"),
            (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(),
                info.GetMessageID().ToString(), "a" + (char)0 + "b", 7));
        var nulThrown = ran.Thrown?.GetType().Name ?? "none";
        Line("reply-nul-text", $"thrown={nulThrown} fault={FaultOf(ran)}");
        if (ran.Bytes.Length > 0)
            Files["reply-nul-text.xml"] = ran.Bytes;

        // An `IntValue` that arrives as text rather than an `<i4>`.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        ran = Handler(module, Call(Member("Channel", "string", channel.ToString())
                + Member("IntValue", "string", "5") + Member("StringValue", "string", "ping")),
            (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(), info.GetMessageID().ToString(), "pong", 7));
        Line("int-value-from-string",
            $"int-value={ran.Queued?.GetIntValue()} fault={FaultOf(ran)}");

        // A reply that matches neither message id nor channel logs the warning.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        Log.Lines.Clear();
        module.RemoteDataReply(UUID.Zero.ToString(), UUID.Zero.ToString(), "x", 0);
        module.RemoteDataReply(channel.ToString(), "00000000-0000-4000-8000-0000000000ff", "x", 0);
        Line("reply-not-found", $"logs={Join(Log.Lines)}");

        // `RemoteDataReply` builds both keys with `new UUID(string)` (281-282),
        // a constructor rather than `TryParse`. Record what a text that is not a
        // UUID does, in the reply and in the request's `Channel` member.
        var garbage = "not-a-uuid";
        string replyThrew;
        try
        {
            module.RemoteDataReply(garbage, garbage, "x", 0);
            replyThrew = "none";
        }
        catch (Exception ex)
        {
            replyThrew = ex.GetType().Name;
        }
        Line("reply-garbage-keys", $"threw={replyThrew} logs={Join(Log.Lines.Skip(2))}");

        // `new UUID(string)` is a constructor, not `TryParse`, so the spellings
        // it accepts are not the ones `SendRemoteDataRequest` tests with at 708.
        // Probe them here: the value recorded for an accepted spelling is what
        // the constructor normalized it to.
        var spellings = new (string Name, string Text)[]
        {
            ("hyphenated", "00000000-0000-4000-8000-000000000001"),
            ("upper", "00000000-0000-4000-8000-00000000000A"),
            ("simple", "00000000000040008000000000000001"),
            ("braced", "{00000000-0000-4000-8000-000000000001}"),
            ("urn", "urn:uuid:00000000-0000-4000-8000-000000000001"),
            ("lead-space", " 00000000-0000-4000-8000-000000000001"),
            ("trail-space", "00000000-0000-4000-8000-000000000001 "),
            ("both-space", " 00000000-0000-4000-8000-000000000001 "),
            ("tab", "\t00000000-0000-4000-8000-000000000001"),
            ("short", "00000000-0000-4000-8000-00000000000"),
            ("long", "00000000-0000-4000-8000-0000000000011"),
            ("non-hex", "00000000-0000-4000-8000-00000000000z"),
            ("empty", ""),
            ("nil", "00000000-0000-0000-0000-000000000000"),
            // The discriminating spellings: a hyphen one slot early, a non-hex
            // digit in the flat spelling, one digit too many in each spelling,
            // and two leading spaces. These are what tell the constructor's
            // rule apart from `TryParse`'s, which the first pass could not.
            ("two-lead-space", "  00000000-0000-4000-8000-000000000001"),
            ("hyphen-wrong-slot", "0000000-00000-4000-8000-000000000001"),
            ("simple-trail-junk", "0000000000004000800000000000000X"),
            ("simple-33", "000000000000400080000000000000011"),
            ("hyphenated-38-junk", "00000000-0000-4000-8000-0000000000011z"),
        };
        var spellings_out = new List<string>();
        foreach (var (name, text) in spellings)
        {
            // The constructor at 281-282 and 466, and `TryParse` at 708: the
            // module uses both, so both rules are recorded rather than one
            // being assumed to cover the other.
            string ctor;
            try
            {
                ctor = new UUID(text).ToString();
            }
            catch (Exception ex)
            {
                ctor = ex.GetType().Name;
            }
            string attempt;
            try
            {
                attempt = UUID.TryParse(text, out var parsed) ? parsed.ToString() : "False";
            }
            catch (Exception ex)
            {
                attempt = ex.GetType().Name;
            }
            spellings_out.Add($"{name} ctor={ctor} try={attempt}");
        }
        Line("uuid-constructor-spellings", string.Join(" | ", spellings_out));

        // `hasRequests` before a post, and `RemoveCompletedRequest` on an unknown id.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        var before = module.hasRequests();
        ran = Handler(module, Request(channel, "5", "ping"),
            (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(), info.GetMessageID().ToString(), "pong", 7));
        Log.Lines.Clear();
        module.RemoveCompletedRequest(new UUID("00000000-0000-4000-8000-0000000000fe"));
        Line("queue-remove-completed-unknown",
            $"has-requests-before={before} drained={ran.Queued != null} logs={Join(Log.Lines)}");

        // The three outcomes the row names, and the malformed structs.
        var unlisted = new UUID("00000000-0000-4000-8000-0000000000ee");
        Outcome("unknown-channel", Request(unlisted, "5", "ping"), open: false);
        // `new UUID((string) requestData["Channel"])` (466) on text that is not a
        // UUID: recorded, not assumed.
        Outcome("channel-garbage", Call(Member("Channel", "string", "not-a-uuid")
            + Member("IntValue", "i4", "5") + Member("StringValue", "string", "ping")), open: false);
        Outcome("malformed-no-intvalue",
            Call(Member("Channel", "string", channel.ToString()) + Member("StringValue", "string", "ping")));
        Outcome("malformed-no-channel",
            Call(Member("IntValue", "i4", "5") + Member("StringValue", "string", "ping")));
        Outcome("malformed-no-stringvalue",
            Call(Member("Channel", "string", channel.ToString()) + Member("IntValue", "i4", "5")));
        Outcome("malformed-empty-struct", Call(""));
        Outcome("malformed-int-value-not-a-number",
            Call(Member("Channel", "string", channel.ToString())
                 + Member("IntValue", "string", "abc") + Member("StringValue", "string", "ping")));
        // `(Hashtable) request.Params[0]` (460) on a parameter that deserializes
        // to something other than a struct. The cast throws before any key is
        // read, so this is a fourth outcome the row does not name.
        Outcome("no-param-struct",
            "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName>"
            + "<params><param><value><string>not a struct</string></value></param></params></methodCall>");

        // The timeout: a registered channel the script never answers.
        module = Module("9100");
        module.OpenXMLRPCChannel(11, item, channel);
        ran = Handler(module, Request(channel, "5", "ping"), null, 20000);
        Files["reply-timeout.xml"] = ran.Bytes;
        Line("outcome-timeout",
            $"fault={FaultOf(ran)} drained={ran.Queued != null} waited-at-least-9000={ran.ElapsedMs >= 9000}");

        // A request struct that posts `IntValue` twice, 5 then 6. The handler
        // reads the struct through the `Hashtable` `XmlRpcRequestDeserializer`
        // builds, and that class ships in the pin's `Library/xmlrpc.dll` rather
        // than in its source, so what a duplicate does is measured here rather
        // than reasoned: an indexer assignment leaves the last, an `Add` throws,
        // and a reader that scans leaves the first. Only the outcome is recorded,
        // never the exception text, which the digest test forbids.
        {
            var body = Call(Member("Channel", "string", channel.ToString())
                            + Member("IntValue", "i4", "5")
                            + Member("IntValue", "i4", "6")
                            + Member("StringValue", "string", "ping"));
            string state;
            string value;
            try
            {
                var request = Deserialize(body);
                state = "read";
                value = Convert.ToString(((Hashtable)request.Params[0])["IntValue"]);
            }
            catch (Exception)
            {
                state = "threw";
                value = "none";
            }
            Line("queue-duplicate-int-value", $"deserializer={state} int-value={value}");
        }
    }

    /// <summary>`SendRemoteData` and `SendRemoteDataRequest` (383-452, 633-817).</summary>
    static void Outbound()
    {
        var item = new UUID("00000000-0000-4000-8000-000000000001");
        var channel = new UUID("00000000-0000-4000-8000-000000000010");
        // SendRemoteDataRequest.Process runs on WorkManager, whose shared
        // handlers the module copies (726-747). Null means no proxy, so the
        // request goes direct to the listener.
        WebUtil.SetupHTTPClients(false, false, null, 4);

        // The three http refusals, the ftp one and the unregistered-scheme
        // one. `SendRemoteData` (385-389) filters every destination
        // `Uri.TryCreate(dest, UriKind.Absolute)` accepts, whatever the
        // scheme, and `CheckAllowed` (OutboundUrlFilter.cs 432-463) resolves
        // `url.Host` against the blacklist whose default includes
        // `127.0.0.0/8` (136), so `ftp://127.0.0.1/x` answers `UUID.Zero`
        // like an http one. The last case is an unregistered scheme carrying
        // RFC 3986's other permitted characters — `+`, `-` and `.` after the
        // first alpha — at a blacklisted host: a gate that answered a
        // narrower scheme grammar would let it through unfiltered.
        foreach (var (name, dest) in new[]
                 {
                     ("private", "http://10.0.0.1/rpc"),
                     ("loopback", "http://127.0.0.1:9/rpc"),
                     ("metadata", "http://169.254.169.254/latest/meta-data/"),
                     ("ftp-loopback", "ftp://127.0.0.1/x"),
                     ("unregistered-scheme", "x+y-z.w://127.0.0.1/x"),
                 })
        {
            var module = Module("9100");
            using var listener = Listener();
            var id = module.SendRemoteData(1, item, channel.ToString(), dest, 3, "ping");
            Thread.Sleep(400);
            Line("send-refused-" + name,
                $"id-zero={id == UUID.Zero} sent={listener.Requests.Count} "
                + $"drained={module.GetNextCompletedSRDRequest() != null}");
        }

        // The port `CheckAllowed` judges an ftp destination at. `Uri.TryCreate`
        // accepts the scheme and `CheckAllowed` resolves `url.Host` and judges
        // `url.Port` (OutboundUrlFilter.cs 432-463), so the endpoint exception
        // `127.0.0.1:21` below matches an authority that carries no port only
        // if `Uri.Port` answers ftp's registered default, 21. The gate then
        // lets the destination through; `XmlRpcRequest.Send` fails on a scheme
        // the `HttpClient` does not speak and the catch at 783-788 leaves the
        // message in `Sdata`. A default port of anything but 21 would not match
        // the exception and would answer `UUID.Zero` like the refusals above.
        {
            var module = Module("9100", "127.0.0.1:21");
            var id = module.SendRemoteData(1, item, channel.ToString(), "ftp://127.0.0.1/x", 3, "ping");
            var done = Drain(module);
            Line("send-ftp-exception-port",
                $"id-zero={id == UUID.Zero} drained={done != null} finished={done?.Finished} "
                + $"sdata-nonempty={!string.IsNullOrEmpty(done?.Sdata)}");
        }

        // An allowed destination: the listener records what went out.
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(Reply("pong", "7")));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            var id = module.SendRemoteData(1, item, channel.ToString(),
                $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            var done = Drain(module);
            var captured = Only(listener);
            Line("send-allowed",
                $"id-not-zero={id != UUID.Zero} id-matches={done?.ReqID.Equals(id)} finished={done?.Finished} "
                + $"sdata={done?.Sdata} idata={done?.Idata} http={captured.Method} xml-rpc={XmlRpcMethod(captured.Body)}");
            Files["sent-allowed.xml"] = CanonicalRequest(captured.Body);
            Files["sent-allowed-raw.xml"] = captured.Body;
        }

        // A channel that is not a UUID becomes the method name and is not a member.
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(Reply("pong", "7")));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, "myRemoteMethod", $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            Drain(module);
            var captured = Only(listener);
            Line("send-channel-as-method", $"xml-rpc={XmlRpcMethod(captured.Body)}");
            Files["sent-channel-method.xml"] = CanonicalRequest(captured.Body);
        }

        // An empty channel is not a channel that failed to parse. `SendRequest`
        // (707) guards the whole `TryParse` with `string.IsNullOrEmpty`, so the
        // method name stays `llRemoteData` and no `Channel` member is added; the
        // empty text does not become the method name, which is what a bare
        // `TryParse` reading would predict.
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(Reply("pong", "7")));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, "", $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            Drain(module);
            var captured = Only(listener);
            // The method name says the guard took the empty text; the canonical
            // bytes beside it say no `Channel` member went out, since `verify`
            // compares that file member-sorted and the test reads it.
            Line("send-empty-channel", $"xml-rpc={XmlRpcMethod(captured.Body)}");
            Files["sent-empty-channel.xml"] = CanonicalRequest(captured.Body);
        }

        // The same text on the way out: `SendRemoteDataRequest.SendRequest` (713)
        // puts `Sdata` in the struct and `XmlRpcRequestSerializer` writes it.
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(Reply("pong", "7")));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, channel.ToString(),
                $"http://127.0.0.1:{listener.Port}/rpc", 3, "a<b>&\"c'd");
            Drain(module);
            var captured = Only(listener);
            Line("send-escaped", $"xml-rpc={XmlRpcMethod(captured.Body)}");
            Files["sent-escaped.xml"] = CanonicalRequest(captured.Body);
        }

        // The request serializer's rule for the same characters on the way out:
        // `llSendRemoteData`'s Sdata is stored at 713 and `XmlRpcRequestSerializer`
        // writes it inside `req.Send`, and a throw there is caught at 783-788,
        // which puts the message in `Sdata` and finishes the entry. The line
        // records shapes only — whether the call itself threw, whether anything
        // reached the listener, whether the pin's own deserializer can read the
        // captured body back (a writer that emitted raw control characters
        // produces bytes that deserializer refuses, and that fact is the
        // measurement), whether the entry finished and whether `Sdata` carries
        // text — never runtime-specific message text.
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(Reply("pong", "7")));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            string callThrew = "none";
            try
            {
                module.SendRemoteData(1, item, channel.ToString(),
                    $"http://127.0.0.1:{listener.Port}/rpc", 3, ControlText);
            }
            catch (Exception ex)
            {
                callThrew = ex.GetType().Name;
            }
            var done = Drain(module);
            var capturedCount = 0;
            var canonical = "not-captured";
            lock (listener.Requests)
            {
                capturedCount = listener.Requests.Count;
            }
            if (capturedCount == 1)
            {
                var captured = Only(listener);
                try
                {
                    Files["sent-control-text.xml"] = CanonicalRequest(captured.Body);
                    canonical = "ok";
                }
                catch (Exception ex)
                {
                    canonical = ex.GetType().Name;
                }
            }
            var finished = done?.Finished ?? false;
            var sdataNonempty = (done?.Sdata?.Length ?? 0) > 0;
            Line("send-control-text",
                $"call-threw={callThrew} captured={capturedCount} canonical={canonical} finished={finished} sdata-nonempty={sdataNonempty}");
        }

        // A fault reply answers Sdata and Idata (772-779).
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml", Encoding.UTF8.GetBytes(
                "<?xml version=\"1.0\"?><methodResponse><params><param><value><struct>"
                + "<member><name>faultCode</name><value><i4>-1</i4></value></member>"
                + "<member><name>faultString</name><value><string>boom</string></value></member>"
                + "</struct></value></param></params></methodResponse>"));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, channel.ToString(), $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            var done = Drain(module);
            Line("send-fault-reply", $"sdata={done?.Sdata} idata={done?.Idata} finished={done?.Finished}");
        }

        // The reply the pin's own `llRemoteData` handler writes for an answered
        // request is the array shape: `response.Value = parameters`, an
        // `ArrayList` of one struct (492-499), serialized as
        // `<array><data><value><struct>`. `SendRequest` takes the struct from
        // either reply shape (753-762), so this feeds the handler's own bytes —
        // the same run of `Handler` the `reply-by-message-id` case records, and
        // the same bytes that fixture holds — back through `SendRemoteData`, and
        // measures what the script then sees in `Sdata` and `Idata`.
        byte[] arrayReply;
        {
            var inbound = Module("9100");
            inbound.OpenXMLRPCChannel(11, item, channel);
            var answered = Handler(inbound, Request(channel, "5", "ping"),
                (m, info) => m.RemoteDataReply(info.GetChannelKey().ToString(),
                    info.GetMessageID().ToString(), "pong", 7));
            arrayReply = answered.Bytes;
        }
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml", arrayReply);
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, channel.ToString(),
                $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            var done = Drain(module);
            Line("send-array-reply", $"sdata={done?.Sdata} idata={done?.Idata} finished={done?.Finished}");
        }

        // A standard XML-RPC `<fault>` reply: the shape a peer that follows the
        // specification answers with, and the one the pin's own serializer never
        // writes, because `SetFault` puts a `Hashtable` in `Value` and the
        // serializer writes that as an ordinary struct (TB257). What
        // `XmlRpcResponseDeserializer` — which ships in the pin's
        // `Library/xmlrpc.dll` and is not in its source — delivers for a
        // `<fault>` element is therefore measured here: a `Hashtable` of the two
        // members would take the `respParms = (Hashtable) resp.Value` branch at
        // 753-755 and answer `Sdata` and `Idata` from `faultString` and
        // `faultCode`, while a throw would leave the catch at 783-788 to put its
        // message in `Sdata` and leave `Idata` at the caller's 3. Only which
        // member arrived is recorded, never the message text.
        const string FaultElement =
            "<?xml version=\"1.0\"?><methodResponse><fault><value><struct>"
            + "<member><name>faultCode</name><value><int>-1</int></value></member>"
            + "<member><name>faultString</name><value><string>boom</string></value></member>"
            + "</struct></value></fault></methodResponse>";
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(FaultElement));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, channel.ToString(), $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            var done = Drain(module);
            Line("send-fault-element",
                $"sdata-is-boom={done?.Sdata == "boom"} idata={done?.Idata} finished={done?.Finished}");
            Files["reply-fault-element.xml"] = Encoding.UTF8.GetBytes(FaultElement);
        }

        // A reply carrying both a value member and a fault member, with the fault
        // listed first. `SendRequest` runs four independent `if` checks in a fixed
        // order (764-779) rather than walking the reply's members, so `Sdata` and
        // `Idata` end at the fault whichever order the server listed them in; a
        // walk would end at `pong` and 7. The reply's bytes are recorded beside
        // the line so the order the pin was fed is on disk rather than chosen by
        // the test that replays them.
        const string BothReply =
            "<?xml version=\"1.0\"?><methodResponse><params><param><value><struct>"
            + "<member><name>faultString</name><value><string>boom</string></value></member>"
            + "<member><name>faultCode</name><value><i4>-1</i4></value></member>"
            + "<member><name>StringValue</name><value><string>pong</string></value></member>"
            + "<member><name>IntValue</name><value><i4>7</i4></value></member>"
            + "</struct></value></param></params></methodResponse>";
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(BothReply));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, channel.ToString(), $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            var done = Drain(module);
            Line("send-value-and-fault", $"sdata={done?.Sdata} idata={done?.Idata} finished={done?.Finished}");
            Files["reply-both-value-and-fault.xml"] = Encoding.UTF8.GetBytes(BothReply);
        }

        // An allowed destination nothing listens on: the exception text becomes Sdata.
        var refused = Module("9100", "127.0.0.1:1");
        refused.SendRemoteData(1, item, channel.ToString(), "http://127.0.0.1:1/rpc", 3, "ping");
        var failed = Drain(refused);
        Line("send-connection-refused",
            $"finished={failed?.Finished} sdata-nonempty={!string.IsNullOrEmpty(failed?.Sdata)} idata={failed?.Idata}");

        // `CancelSRDRequests` and `RemoveCompletedSRDRequest` (427-452).
        using (var listener = Listener())
        {
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(Reply("pong", "7")));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            var id = module.SendRemoteData(1, item, channel.ToString(),
                $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            // `CancelSRDRequests` (439-452) removes from `m_pendingSRDResponses`
            // inside a `foreach` over its `Values`, so whether it throws depends
            // on the enumerator's version check. Record it rather than assume.
            string cancel;
            try
            {
                module.CancelSRDRequests(item);
                cancel = "none";
            }
            catch (Exception ex)
            {
                cancel = ex.GetType().Name;
            }
            Thread.Sleep(600);
            var cancelled = module.GetNextCompletedSRDRequest();
            module.SendRemoteData(1, item, channel.ToString(),
                $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            var again = Drain(module);
            module.RemoveCompletedSRDRequest(again?.ReqID ?? UUID.Zero);
            Log.Lines.Clear();
            module.RemoveCompletedSRDRequest(UUID.Zero);
            Line("srd-cancel-and-remove",
                $"id-not-zero={id != UUID.Zero} cancel-threw={cancel} cancelled-drains-null={cancelled == null} "
                + $"redrained-sdata={again?.Sdata} logs={Join(Log.Lines)}");
        }

        // A reply that carries `faultString` twice. `SendRequest` reads the reply
        // through the `Hashtable` `XmlRpcResponseDeserializer` builds (752-761),
        // also not in the pin's source, so whether the two independent checks at
        // 772-775 see the first or the second — or the deserializer throws before
        // they run and the catch at 783-788 puts its message in `Sdata` — is
        // measured rather than assumed. Only which of the two values arrived is
        // recorded, never the message, which the digest test forbids.
        {
            const string Both =
                "<?xml version=\"1.0\"?><methodResponse><params><param><value><struct>"
                + "<member><name>faultString</name><value><string>first</string></value></member>"
                + "<member><name>faultString</name><value><string>second</string></value></member>"
                + "<member><name>faultCode</name><value><i4>-1</i4></value></member>"
                + "</struct></value></param></params></methodResponse>";
            using var listener = Listener();
            listener.Responder = _ => new RecordingListener.Reply(200, "text/xml",
                Encoding.UTF8.GetBytes(Both));
            var module = Module("9100", $"127.0.0.1:{listener.Port}");
            module.SendRemoteData(1, item, channel.ToString(), $"http://127.0.0.1:{listener.Port}/rpc", 3, "ping");
            var done = Drain(module);
            Line("send-duplicate-fault-string",
                $"sdata-is-first={done?.Sdata == "first"} sdata-is-second={done?.Sdata == "second"} "
                + $"idata={done?.Idata} finished={done?.Finished}");
        }
    }

    // ------------------------------------------------------------- inbound

    static void Outcome(string id, string body, bool open = true)
    {
        var channel = new UUID("00000000-0000-4000-8000-000000000010");
        var module = Module("9100");
        if (open)
            module.OpenXMLRPCChannel(11, new UUID("00000000-0000-4000-8000-000000000001"), channel);
        var ran = Handler(module, body, null, 20000);
        Files["reply-" + id + ".xml"] = ran.Bytes;
        Line("outcome-" + id,
            $"fault={FaultOf(ran)} threw={ran.Thrown?.GetType().Name ?? "none"} bytes={ran.Bytes.Length}");
    }

    /// <summary>
    /// One inbound request through the module, with the script side pumping the
    /// queue while the handler waits, as every region's engine does.
    /// </summary>
    static Ran Handler(XMLRPCModule module, string body, Action<XMLRPCModule, IXmlRpcRequestInfo> onQueued,
        int budgetMs = 15000)
    {
        var caller = new IPEndPoint(IPAddress.Parse("192.0.2.10"), 50000);
        var request = Deserialize(body);
        request.Params.Add(caller); // Param[1]
        request.Params.Add(new Uri("http://192.0.2.1:9100/")); // Param[2]
        request.Params.Add(null); // Param[3]: no X-Forwarded-For

        var ran = new Ran();
        var watch = Stopwatch.StartNew();
        var thread = new Thread(() =>
        {
            try
            {
                var response = module.XmlRpcRemoteData(request, caller);
                ran.Response = response;
                ran.Bytes = response == null ? Array.Empty<byte>() : Serialize(response);
            }
            catch (Exception ex)
            {
                ran.Thrown = ex;
            }
        });
        thread.Start();

        while (thread.IsAlive && watch.ElapsedMilliseconds < budgetMs)
        {
            var info = module.GetNextCompletedRequest();
            if (info != null)
            {
                ran.Queued = info;
                onQueued?.Invoke(module, info);
                break;
            }
            Thread.Sleep(20);
        }
        thread.Join(Math.Max(1000, budgetMs - (int)watch.ElapsedMilliseconds));
        ran.ElapsedMs = watch.ElapsedMilliseconds;
        return ran;
    }

    static string FaultOf(Ran ran) => ran.Thrown != null ? "exception" : FaultText(ran.Response);

    /// <summary>The fault the reply carries, as code and text, or `none`.</summary>
    static string FaultText(XmlRpcResponse response)
    {
        if (response?.Value is not Hashtable table)
            return "none";
        if (!table.Contains("faultCode") && !table.Contains("faultString"))
            return "none";
        var code = table.Contains("faultCode") ? Convert.ToString(table["faultCode"]) : "";
        var text = table.Contains("faultString") ? Convert.ToString(table["faultString"]) : "";
        return $"{code} {text}";
    }

    static XmlRpcRequest Deserialize(string body)
    {
        using var stream = new MemoryStream(Encoding.UTF8.GetBytes(body));
        using var reader = new StreamReader(stream, Encoding.UTF8);
        return (XmlRpcRequest)new XmlRpcRequestDeserializer().Deserialize(reader);
    }

    static string Request(UUID channel, string intvalue, string stringvalue) =>
        Call(Member("Channel", "string", channel.ToString())
             + Member("IntValue", "i4", intvalue)
             + Member("StringValue", "string", stringvalue));

    static string Call(string members) =>
        "<?xml version=\"1.0\"?><methodCall><methodName>llRemoteData</methodName><params><param><value><struct>"
        + members + "</struct></value></param></params></methodCall>";

    static string Member(string name, string type, string value) =>
        "<member><name>" + name + "</name><value><" + type + ">" + value + "</" + type + "></value></member>";

    static string Reply(string sdata, string idata) =>
        "<?xml version=\"1.0\"?><methodResponse><params><param><value><struct>"
        + "<member><name>StringValue</name><value><string>" + sdata + "</string></value></member>"
        + "<member><name>IntValue</name><value><i4>" + idata + "</i4></value></member>"
        + "</struct></value></param></params></methodResponse>";

    // ------------------------------------------------------------ outbound

    static SendRemoteDataRequest Drain(XMLRPCModule module)
    {
        var watch = Stopwatch.StartNew();
        while (watch.ElapsedMilliseconds < 15000)
        {
            if (module.GetNextCompletedSRDRequest() is SendRemoteDataRequest done)
                return done;
            Thread.Sleep(20);
        }
        return null;
    }

    static RecordingListener Listener()
    {
        var listener = new RecordingListener();
        listener.Start();
        return listener;
    }

    static RecordingListener.Received Only(RecordingListener listener)
    {
        lock (listener.Requests)
        {
            if (listener.Requests.Count != 1)
                throw new InvalidOperationException($"expected one request, saw {listener.Requests.Count}");
            return listener.Requests[0];
        }
    }

    /// <summary>The XML-RPC method name of a captured request body.</summary>
    static string XmlRpcMethod(byte[] body)
    {
        using var stream = new MemoryStream(body);
        using var reader = new StreamReader(stream, Encoding.UTF8);
        return ((XmlRpcRequest)new XmlRpcRequestDeserializer().Deserialize(reader)).MethodName;
    }

    /// <summary>
    /// The bytes the pin put on the wire, with the struct members in ordinal key
    /// order. <c>XmlRpcRequest.Send</c> writes a <c>Hashtable</c> whose order
    /// changes every process, so the raw capture is kept beside this one and the
    /// two are compared with members sorted: that check is what says the
    /// canonical form carries the content the module actually sent.
    /// </summary>
    /// <summary>
    /// Files written as the runtime produced them. Their member order is not
    /// reproducible across processes, so `verify` compares them canonicalized
    /// and by length instead of byte for byte.
    /// </summary>
    static readonly string[] RawCaptures = { "sent-allowed-raw.xml" };

    /// <summary>
    /// The largest body this oracle writes is a few hundred bytes, so a fixture
    /// read back during `verify` is bounded before it is allocated rather than
    /// after. A corrupt or swapped-out file must not drive an unbounded read in
    /// the tool whose job is to check the others.
    /// </summary>
    const int FixtureByteCap = 1024 * 1024;

    /// <summary>
    /// Reports a fixture past <see cref="FixtureByteCap"/> and answers true. The
    /// length comes from the directory entry, so nothing is allocated before the
    /// cap is known.
    /// </summary>
    static bool Overlong(string path, string name)
    {
        var length = new FileInfo(path).Length;
        if (length <= FixtureByteCap)
        {
            return false;
        }
        Console.Error.WriteLine(
            $"xmlrpc: {name} is {length} bytes, past the {FixtureByteCap}-byte fixture cap");
        return true;
    }

    /// <summary>
    /// Compares `digest.json` by field: the pin, the culture, the module path,
    /// the case count and the digest over the literal lines must all be equal,
    /// and the recorded key set must be the generated one. The recorded
    /// runtime is drift visibility, not a compared field: this suite records
    /// no runtime-specific text, so a runtime patch that changed a recorded
    /// byte would change `digest` and fail here, while a patch that changed
    /// none — a CI runner whose patch moves independently of the fixtures —
    /// must not fail verify on the patch number alone. `tools/library-oracle`
    /// compares its recording the same way, and the Rust side
    /// (`xmlrpc_fixtures.rs`) only ever required the runtime to start with
    /// `.NET 10.`.
    /// </summary>
    static bool DigestMatches(string path, byte[] fresh)
    {
        JsonNode committedNode;
        JsonNode freshNode;
        try
        {
            committedNode = JsonNode.Parse(File.ReadAllText(path));
            freshNode = JsonNode.Parse(Encoding.UTF8.GetString(fresh));
        }
        catch (Exception)
        {
            Console.Error.WriteLine("xmlrpc: digest.json does not parse; run generate");
            return false;
        }
        if (committedNode is not JsonObject committed || freshNode is not JsonObject recording)
        {
            Console.Error.WriteLine("xmlrpc: digest.json is not a JSON object; run generate");
            return false;
        }
        // JsonObject implements the dictionary interfaces explicitly, so the
        // key set is read through the cast.
        var committedKeys = ((IDictionary<string, JsonNode>)committed).Keys;
        var recordingKeys = ((IDictionary<string, JsonNode>)recording).Keys;
        if (!committedKeys.SequenceEqual(recordingKeys, StringComparer.Ordinal))
        {
            Console.Error.WriteLine("xmlrpc: digest.json fields differ from the generated set");
            return false;
        }
        foreach (var field in new[] { "pin", "culture", "module", "cases", "digest" })
        {
            var freshText = recording[field]!.ToJsonString();
            var committedText = committed[field]?.ToJsonString();
            if (committedText is null || committedText != freshText)
            {
                Console.Error.WriteLine($"xmlrpc: digest.json {field} does not match the pinned C#");
                return false;
            }
        }
        return true;
    }

    static byte[] CanonicalRequest(byte[] body)
    {
        XmlRpcRequest request;
        using (var stream = new MemoryStream(body))
        using (var reader = new StreamReader(stream, Encoding.UTF8))
            request = (XmlRpcRequest)new XmlRpcRequestDeserializer().Deserialize(reader);
        var ordered = new ArrayList();
        foreach (var parameter in request.Params)
            ordered.Add(Ordered(parameter));
        using var outs = new MemoryStream(64 * 1024);
        using (var writer = new XmlTextWriter(outs, new UTF8Encoding(false)))
        {
            writer.Formatting = Formatting.None;
            new XmlRpcRequestSerializer().Serialize(writer, new XmlRpcRequest(request.MethodName, ordered));
            writer.Flush();
        }
        return outs.ToArray();
    }

    // --------------------------------------------------------------- shared

    static XMLRPCModule Module(string port, string except = null)
    {
        var config = new IniConfigSource();
        config.AddConfig("XMLRPC").Set("XmlRpcPort", port);
        if (except != null)
            config.AddConfig("Network").Set("OutboundDisallowForUserScriptsExcept", except);
        var module = new XMLRPCModule();
        module.Initialise(config);
        return module;
    }

    static string Join(IEnumerable<string> lines)
    {
        var items = lines.ToList();
        return items.Count == 0 ? "none" : string.Join(" ; ", items);
    }

    static void Line(string id, string line)
    {
        if (Lines.ContainsKey(id))
            throw new InvalidOperationException("duplicate case " + id);
        Lines[id] = id + " | " + line;
    }

    /// <summary>Serialize as `BaseHttpServer.HandleXmlRpcRequests` (1271-1282) does.</summary>
    static byte[] Serialize(XmlRpcResponse response)
    {
        // The module sets response.Value to a Hashtable for a fault and to an
        // ArrayList holding one for an answer, so testing for a Hashtable alone
        // leaves the answer's member order to the runtime's per-process string
        // hashing and the fixture changes on every run. Ordered walks both.
        response.Value = Ordered(response.Value);
        using var outs = new MemoryStream(64 * 1024);
        using (var writer = new XmlTextWriter(outs, new UTF8Encoding(false)))
        {
            writer.Formatting = Formatting.None;
            new XmlRpcResponseSerializer().Serialize(writer, response);
            writer.Flush();
        }
        return outs.ToArray();
    }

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

    sealed class Ran
    {
        public XmlRpcResponse Response;
        public byte[] Bytes = Array.Empty<byte>();
        public Exception Thrown;
        public IXmlRpcRequestInfo Queued;
        public long ElapsedMs;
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

/// <summary>Collects the log lines the module writes, so a warning is evidence.</summary>
sealed class LogSink
{
    public readonly List<string> Lines = new();

    public ILoggerFactory Factory => new SinkFactory(this);

    sealed class SinkFactory : ILoggerFactory
    {
        readonly LogSink m_sink;

        public SinkFactory(LogSink sink) => m_sink = sink;

        public void AddProvider(ILoggerProvider provider)
        {
        }

        public ILogger CreateLogger(string categoryName) => new Logger(m_sink, categoryName);

        public void Dispose()
        {
        }
    }

    sealed class Logger : ILogger
    {
        readonly LogSink m_sink;
        readonly string m_category;

        public Logger(LogSink sink, string category)
        {
            m_sink = sink;
            m_category = category;
        }

        public IDisposable BeginScope<TState>(TState state) => null;

        public bool IsEnabled(Microsoft.Extensions.Logging.LogLevel logLevel) => true;

        public void Log<TState>(Microsoft.Extensions.Logging.LogLevel logLevel, EventId eventId, TState state,
            Exception exception, Func<TState, Exception, string> formatter)
            => m_sink.Lines.Add($"{logLevel} {m_category} {formatter(state, exception)}");
    }
}

/// <summary>A loopback listener that records what the module sent and answers it.</summary>
sealed class RecordingListener : IDisposable
{
    public sealed record Received(string Method, string Target, byte[] Body);

    public sealed record Reply(int Status, string ContentType, byte[] Body);

    readonly HttpListener mListener = new();
    readonly Thread m_thread;
    public readonly List<Received> Requests = new();
    public int Port { get; }
    public Func<Received, Reply> Responder { get; set; }

    public RecordingListener()
    {
        Port = FreePort();
        m_thread = new Thread(Loop) { IsBackground = true };
    }

    public void Start()
    {
        mListener.Prefixes.Add($"http://127.0.0.1:{Port}/");
        mListener.Start();
        m_thread.Start();
    }

    static int FreePort()
    {
        var probe = new TcpListener(IPAddress.Loopback, 0);
        probe.Start();
        var port = ((IPEndPoint)probe.LocalEndpoint).Port;
        probe.Stop();
        return port;
    }

    void Loop()
    {
        while (mListener.IsListening)
        {
            HttpListenerContext context;
            try
            {
                context = mListener.GetContext();
            }
            catch (Exception)
            {
                return;
            }
            byte[] body;
            using (var buffer = new MemoryStream())
            {
                context.Request.InputStream.CopyTo(buffer);
                body = buffer.ToArray();
            }
            var received = new Received(context.Request.HttpMethod, context.Request.Url?.ToString(), body);
            lock (Requests)
                Requests.Add(received);
            var reply = Responder?.Invoke(received) ?? new Reply(200, "text/xml", Array.Empty<byte>());
            try
            {
                context.Response.StatusCode = reply.Status;
                context.Response.ContentType = reply.ContentType;
                context.Response.OutputStream.Write(reply.Body);
                context.Response.Close();
            }
            catch (Exception)
            {
                // The module gave up on the request; the recording stands.
            }
        }
    }

    public void Dispose()
    {
        try
        {
            mListener.Close();
        }
        catch (Exception)
        {
        }
    }
}