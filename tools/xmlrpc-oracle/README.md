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

Three things are measured here rather than read off the C#, and each of them
contradicted a first reading:

- **The reply shapes.** An empty response is 112 bytes and carries a
  self-closing `<value />` with the space. An answered reply wraps its one
  struct in an `<array><data>`, because the module sets `response.Value` to the
  `ArrayList` at 496-499. A fault is an ordinary struct of `faultCode` and
  `faultString`, not a `<fault>` element (TB257).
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

## Member order

The module fills a `Hashtable`, and .NET randomizes string hashes per process,
so the member order the live server writes changes every run.
`sent-allowed-raw.xml` is the capture as it arrived; `sent-allowed.xml` is the
same 417 bytes with the members in ordinal key order, which is what
`XmlRpcRequestSerializer` is asked to write and what Ferroan writes. The
canonicalization is the one `tools/login-oracle` uses.

`digest.json` records the revision, the runtime, the culture and a SHA-256 over
the recorded literal lines, so `verify` fails on a fixture that changed without
the driver being re-run.