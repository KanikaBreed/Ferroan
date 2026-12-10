# XML-RPC remote-data bodies

Every file here is a byte of one run of the pin's own `XMLRPCModule` at Pin10
`7dbaf74dd6d4c520d31875b7e37a31fade29323a`, produced by
[the XML-RPC oracle](../../tools/xmlrpc-oracle/README.md). None of them is a
Ferroan round trip. All but two are bytes the module wrote;
`reply-both-value-and-fault.xml` and `reply-fault-element.xml` are the two the
oracle's test server answered with, kept because what the pin's
`XmlRpcResponseDeserializer` does with the shape is what the case turns on (see
[the reply fed to the module](#the-reply-fed-to-the-module)).

`digest.json` records the revision, the runtime, the culture, the module path
and a SHA-256 over the literal lines. The oracle's `verify` compares every
field but the recorded runtime patch, which is drift visibility only: the suite
records no runtime-specific text, so a runner whose patch moved but whose output
did not must not fail on the patch number, and one whose patch changed a recorded
byte fails on the SHA-256 as always. `literals.json` holds those lines, one per
case, each beginning with its own id. `crates/ferroan-region/tests/xmlrpc_fixtures.rs`
re-hashes them, compares every body below byte for byte, and fails when a case
is added to the oracle without an assertion here (`COVERED` lists the 48 ids).

## The response bodies

| File | Bytes | What produced it |
| --- | --- | --- |
| `reply-malformed-no-channel.xml` | 112 | a request struct with no `Channel` member |
| `reply-malformed-no-intvalue.xml` | 112 | the same, with no `IntValue` |
| `reply-malformed-no-stringvalue.xml` | 112 | the same, with no `StringValue` |
| `reply-malformed-empty-struct.xml` | 112 | an empty struct |
| `reply-unknown-channel.xml` | 288 | a well-formed struct on a channel the module has not open |
| `reply-timeout.xml` | 287 | a registered channel the script never answers, after 9000 ms |
| `reply-by-message-id.xml` | 318 | a queued request the script answered by message id |
| `reply-by-channel.xml` | 318 | the same request answered with a zero message id, so by channel |
| `reply-escaped.xml` | 333 | an answer whose `Sdata` is `a<b>&"c'd` |
| `reply-control-text.xml` | 478 | an answer whose `Sdata` carries every character XML 1.0 content cannot carry except NUL, beside CR, TAB, LF, DEL and NEL |
| `reply-nul-text.xml` | 321 | the same exchange with a `Sdata` of `a`, NUL and `b` |
| `reply-channel-garbage.xml` | 0 | a `Channel` that is not a UUID: the constructor threw, so no bytes |
| `reply-malformed-int-value-not-a-number.xml` | 0 | an `IntValue` of `abc`: `Convert.ToInt32` threw |
| `reply-no-param-struct.xml` | 0 | a parameter that is not a struct: the cast at 460 threw `InvalidCastException` |

The four 112-byte files are the same bytes: a request struct missing any of the
three keys leaves `response.Value` unset, and the serializer writes a
self-closing `<value />` with the space. That is the "empty response and no
fault" the row names.

The three zero-byte files are the throws. `BaseHttpServer.HandleXmlRpcRequests`
(1245-1259) catches what escapes and answers its own `-32603` fault, whose text
is .NET's, so the module records that it threw rather than a body.

## The request bodies

| File | Bytes | What produced it |
| --- | --- | --- |
| `sent-allowed.xml` | 417 | `llSendRemoteData` to an allowed destination, members in ordinal order |
| `sent-allowed-raw.xml` | 417 | the same capture as it arrived, in the order .NET's `Hashtable` enumerated |
| `sent-channel-method.xml` | 314 | a channel that is not a UUID, which becomes the method name |
| `sent-empty-channel.xml` | 312 | an empty channel, which is neither a UUID nor a method name |
| `sent-escaped.xml` | 432 | an `Sdata` of `a<b>&"c'd` |
| `sent-control-text.xml` | 577 | the `reply-control-text.xml` text on the way out, canonicalized |

`sent-allowed-raw.xml` and `sent-allowed.xml` are the same length and differ
only in member order, which is the point: the order is not reproducible across
processes, so the canonical file is the one compared. `IntValue` is a
`<string>` in all five, because `SendRequest` (714) stores `Convert.ToString(Idata)`.

The three channel cases are the whole of 706-711, and the empty one is the
reason all three are recorded. `string.IsNullOrEmpty(Channel)` at 707 guards the
`UUID.TryParse` at 708, so an empty channel leaves `mName` at its `llRemoteData`
default (706) and adds no `Channel` member: it is neither a UUID, which would
make it a member (711), nor text that failed to parse, which would make it the
method name (709). Reading 708 alone predicts an empty `<methodName>`, and
`sent-empty-channel.xml` is the pin's bytes ruling that out.

## The reply fed to the module

| File | Bytes | What it is |
| --- | --- | --- |
| `reply-both-value-and-fault.xml` | 400 | the reply the oracle's test server answered a `llSendRemoteData` with, listed `faultString`, `faultCode`, `StringValue`, `IntValue` |
| `reply-fault-element.xml` | 245 | a standard XML-RPC `<fault>` element, the shape a specification-following peer answers with and the pin's own serializer never writes |

These are the two files here the module did not write. The first is kept because
`SendRequest` (764-779) runs four independent `if` checks in a fixed order —
`StringValue`, `IntValue`, `faultString`, `faultCode` — and not a walk over the
reply's members, so a reply carrying both a value member and a fault member ends
at the fault whichever order the server listed them in. The case records
`sdata=boom idata=-1 finished=True`, and the bytes above are listed fault-first
so that a walk over the members would answer `pong` and 7 instead. Keeping the
input on disk is what makes that comparison a measurement rather than a test's
own choice of order.

The second is kept because what `XmlRpcResponseDeserializer` — which ships in
the pin's `Library/xmlrpc.dll` and is not in its source — delivers for a
`<fault>` element is measured rather than reasoned: the case records
`sdata-is-boom=True idata=-1 finished=True`, so the deserializer hands over the
`faultCode`/`faultString` struct as a `Hashtable` value, which takes the
`respParms = (Hashtable) resp.Value` branch at 753-755 and reads the two fault
members like any other. `crates/ferroan-region/tests/xmlrpc_wire.rs` answers a
send with the handler's own recorded array-shape bytes
(`reply-by-message-id.xml` above, fed back through `SendRemoteData` as the
`send-array-reply` case records: `sdata=pong idata=7 finished=True`).

## The cases with no body

Two of the forty-eight record a line and no file, because what they measure is
what the pin refused rather than what it wrote.

| Line | What it records |
| --- | --- |
| `queue-duplicate-int-value` | `deserializer=threw int-value=none` — a request struct posting `IntValue` twice |
| `send-duplicate-fault-string` | `sdata-is-first=False sdata-is-second=False idata=3 finished=True` — a reply posting `faultString` twice |

Both deserializers, `XmlRpcRequestDeserializer` and `XmlRpcResponseDeserializer`,
ship in the pin's `Library/xmlrpc.dll` rather than in its source, so what a
repeated member does is measured rather than reasoned. Both throw: they build
their `Hashtable` with `Add`, and `Add` refuses a key already present. The
inbound case therefore never reaches `XmlRpcRemoteData`, and on the reply path
`SendRequest`'s catch (783-788) puts the exception message in `Sdata` and leaves
`Idata` at the value its caller passed, which is the `idata=3` above. Neither
"first wins" nor "last wins" is the pin's rule, so `xmlrpc.rs` refuses the
document instead of choosing an end.

## The escaping rule

`reply-escaped.xml` and `sent-escaped.xml` record `a<b>&"c'd` written as
`a&lt;b&gt;&amp;"c'd`. `XmlTextWriter` escapes `&`, `<` and `>` in content and
leaves both quote characters alone. `ferroan_llsd::xml::escape` writes all five
predefined entities, so it is not the writer and the module has its own.

The rule reaches past the five entities. `reply-control-text.xml`,
`reply-nul-text.xml` and `sent-control-text.xml` record the writer's answer for
every character XML 1.0 content cannot carry — NUL and U+0001 through U+0008,
U+000B, U+000C and U+000E through U+001F, all twenty-nine — which is a numeric
character reference in uppercase hex without padding: `&#x0;`, `&#xB;`,
`&#x1F;`. CR, TAB and LF go out raw, and so do DEL (U+007F) and NEL (U+0085),
because XML 1.0 allows them; the boundary is measured, not assumed, and the
captured send body canonicalizes through the pin's own deserializer, so the
references are readable back. A reader that decodes references gets the
script's text back, which the round-trip test checks over the recorded bytes.