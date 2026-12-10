# XML-RPC oracle

Drives the pin's own `XMLRPCModule` through the behaviors row P4.36 (Q568) names:
the `[XMLRPC] XmlRpcPort` gate, the channel map, the inbound request queue, the
reply match, the three handler outcomes and `llSendRemoteData` through the
outbound URL filter.

The driver compiles `Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs`
from the scratch clone of the pin, together with the assemblies it needs, and
calls it. It does not copy that file into this tree and it does not start a
region: `Initialise` is given an `IniConfigSource` built in memory, and
`XmlRpcRemoteData` is called with a request the driver deserialized from a wire
body the same way `BaseHttpServer.HandleXmlRpcRequests` (1219-1233) builds one —
the caller's endpoint, the request URI and a null `X-Forwarded-For`.

```sh
cargo xtask xmlrpc generate
cargo xtask xmlrpc verify
```

Observations are committed in
[fixtures/xmlrpc](../../fixtures/xmlrpc/README.md).

## What the driver does that a transcription would not

Six things are measured here rather than read off the C#, and each of them
contradicted a first reading:

- **The reply shapes.** An empty response is 112 bytes and carries a
  self-closing `<value />` with the space. An answered reply wraps its one
  struct in an `<array><data>`, because the module sets `response.Value` to the
  `ArrayList` at 496-499. A fault is an ordinary struct of `faultCode` and
  `faultString`, not a `<fault>` element (TB257).
- **The handler's array reply reads back, and a `<fault>` element arrives as a
  `Hashtable`.** `SendRequest` takes the struct from either reply shape
  (753-762), and what `XmlRpcResponseDeserializer` — which ships in
  `Library/xmlrpc.dll` and is not in the pin's source — delivers for each shape
  is measured, not reasoned: `send-array-reply` feeds the handler's own
  array-shape bytes back through `SendRemoteData` and records
  `sdata=pong idata=7`, so the 757-761 branch reads element `[0]` the way
  492-499 writes it; `send-fault-element` feeds a standard `<fault>` reply —
  the shape a specification-following peer answers with, and one the pin's own
  serializer never writes — and records `sdata-is-boom=True idata=-1`, so the
  deserializer hands over the `faultCode`/`faultString` struct as the
  `Hashtable` value the 753-755 branch reads.
- **Every scheme is gated, and ftp is judged at port 21.**
  `send-refused-ftp-loopback` records `UUID.Zero` for `ftp://127.0.0.1/x`,
  because `Uri.TryCreate` accepts the scheme and `CheckAllowed`
  (OutboundUrlFilter.cs 432-463) resolves `url.Host` whatever it is;
  `send-ftp-exception-port` records the endpoint exception `127.0.0.1:21`
  letting the same destination through, which matches only if `Uri.Port`
  answers ftp's registered default, 21. `send-refused-unregistered-scheme`
  measures the grammar itself: a scheme is RFC 3986's
  `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`, and
  `x+y-z.w://127.0.0.1/x` — unregistered, carrying all three other
  characters at a blacklisted host — is refused like the rest
  (`id-zero=True sent=0 drained=False`).
- **`IntValue` goes out as a string.** `SendRequest` (714) stores
  `Convert.ToString(Idata)`, so the outbound member is `<string>3</string>`
  where the inbound one is `<i4>5</i4>`.
- **`new UUID(string)` is not `UUID.TryParse`.** The module uses the
  constructor at 281-282 and 466 and `TryParse` at 708. A probe over nineteen
  spellings shows the constructor reads the head and ignores the rest, so a
  33-character flat spelling and a 38-character hyphenated one are both
  accepted where `TryParse` answers false; `TryParse` additionally requires
  only ASCII spaces after the head, which is why a tab fails both. The
  constructor throws `FormatException` rather than answering false, so a
  request whose `Channel` is not a UUID never reaches the `Invalid channel`
  fault.
- **The writer references every character XML 1.0 content cannot carry.**
  `reply-control-text`, `send-control-text` and `reply-nul-text` post script
  text carrying NUL, the twenty-eight other C0 characters XML 1.0 refuses, and
  CR, TAB, LF, DEL and NEL through both serializers. The pin's writer answers
  with `&#xN;` references — uppercase hex, no padding — for the twenty-nine,
  and raw bytes for CR, TAB, LF, DEL and NEL, because XML 1.0 allows them, and
  the captured send body canonicalizes through the pin's own deserializer. A
  port that pushed control characters raw matched every fixture that existed
  before these three; the measurement is what moved it.

## Member order

The module fills a `Hashtable`, and .NET randomizes string hashes per process,
so the member order the live server writes changes every run.
`sent-allowed-raw.xml` is the capture as it arrived; `sent-allowed.xml` is the
same 417 bytes with the members in ordinal key order, which is what
`XmlRpcRequestSerializer` is asked to write and what Ferroan writes. The
canonicalization is the one `tools/login-oracle` uses.

`digest.json` records the revision, the runtime, the culture and a SHA-256 over
the recorded literal lines, so `verify` fails on a fixture that changed without
the driver being re-run. `verify` compares the revision, the culture, the module
path, the case count and the SHA-256 by field and requires the recorded key set;
the recorded runtime patch is drift visibility only. A CI runner's patch moves
independently of the fixtures — the run that failed PR #620 held a `.NET 10.0.15`
recording against a 10.0.16 runner whose every other recorded file was
byte-identical — and a patch that changed a recorded byte would change the
SHA-256 and fail `verify` the same way it always has. `tools/library-oracle`
compares its recording the same way.