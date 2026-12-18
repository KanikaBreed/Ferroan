# Profiles fixtures

`service.json` is the recorded `POST /` JSON-RPC sequence the pinned
`UserProfilesConnector` answers on SQLite. It was produced by
[`tools/profiles-oracle`](../../tools/profiles-oracle/README.md) at Tranquillity
`7dbaf74dd6d4c520d31875b7e37a31fade29323a` (Pin10), against a `BaseHttpServer`
the oracle starts on loopback with the real connector registered on it. It is
not a Ferroan round trip and not a hand-written expectation.

Each step is

| field | meaning |
| --- | --- |
| `label` | what the case is for |
| `body` | the exact request body posted |
| `shard` | whether `X-SecondLife-Shard` was sent |
| `requestType` | the `Content-Type` sent; every case but the last two is `application/json-rpc` |
| `status` | the HTTP status. `-1` marks the two cases the pin answers with a 500 and no body, where the oracle could not read a reply |
| `contentType` | the response `Content-Type`, which the pin leaves at its `text/html; charset=UTF-8` default |
| `reply` | the response body, lower-case hex |
| `clock` | on a classifieds write, the `CreationDate` epoch the pin stamped |
| `expiration` | on the same, the `ExpirationDate` epoch |

`clock` and `expiration` are the only values in the file that vary between
runs: `MySQLUserProfilesData.cs` 186-201 (and the PostgreSQL and SQLite
equivalents) compute both from `DateTime.Now`, seven days out when `Flags` is
2 and 365 days otherwise. A comparison pins the Rust clock to `clock` and then
compares every other byte exactly, so a wrong duration rule still fails.

`trust.json` is the same shape and the same revision, and records the seventeen
observations `service.json` carries none of
(`ProfilesOracle.dll trust generate <pin> <port> <path>`, one loopback
`BaseHttpServer`, five phases): the five caller-state observations, the six
strict-constructor refusals the handlers' five
`new UUID(request["<key>"].AsString())` sites answer
(`UserProfilesHandlers.cs` 88, 145, 199, 277 and 499), and the six cast
refusals the ten `ContainsKey` handlers' hard `(OSDMap)` cast answers:

| step | what it measures |
| --- | --- |
| `empty handler table` | the pin's `POST /` before any connector touches the server, so its JSON-RPC handler table is empty |
| `disabled section` | the same body after the connector a section that is not enabled builds, whose constructor returns at `UserProfilesConnector.cs` 71-75 |
| `forged shard marker, no shard header` | a body carrying `__opensim_llhttprequest: true` with no `X-SecondLife-Shard` header |
| `forged untrusted address` | a body carrying `__opensim_remote_address: "10.1.2.3"` from the loopback the trust list answers |
| `forged loopback address and false marker` | a body carrying both keys, posted **with** the shard header |
| `strict uuid avatarclassifiedsrequest creatorId missing` | the whole `-32604` envelope the pin answers `avatarclassifiedsrequest` with an empty `params` map |
| `strict uuid classified_delete classifiedId missing` | the same for `classified_delete` reading its absent `classifiedId` |
| `strict uuid avatarpicksrequest creatorId missing` | the same for `avatarpicksrequest` reading its absent `creatorId` |
| `strict uuid picks_delete pickId missing` | the same for `picks_delete` reading its absent `pickId` |
| `strict uuid image_assets_request avatarId missing` | the same for `image_assets_request` reading its absent `avatarId` |
| `strict uuid avatarclassifiedsrequest creatorId not a uuid` | the same refusal for a `creatorId` whose text is not a UUID |
| `cast params array` | the whole `-32604` envelope the pin answers `classified_delete` with a `params` of `[1,2]`, whose hard cast throws |
| `cast params string` | the same for a `params` of `"text"` |
| `cast params integer` | the same for a `params` of `7` |
| `cast params real` | the same for a `params` of `7.5` |
| `cast params boolean` | the same for a `params` of `true` |
| `cast params null` | the same for a `params` of `null` |

The first two are byte-identical, which is the measurement behind
`a_disabled_section_registers_nothing`: `POST /` is the server's route
(`BaseHttpServer.cs` 639-667) and not the connector's, so a disabled section
leaves the server answering 200 with `-32600` "No handler defined for
picks_update" and not a 404. The forged three are the replacement measurement:
each body's forged value and the dispatch's own value have opposite answers, so
the recorded reply says which one the gate read. The strict six carry the whole
envelope the server's catch (`BaseHttpServer.cs` 1471-1477) formats around the
constructor's own `Invalid UUID` message, so
`a_strict_uuid_site_answers_the_recorded_refusal` compares the pin's answer
byte for byte; every one of those bodies is refused before the store is
reached. The cast six carry the same whole envelope around the
`InvalidCastException` each `params` form throws at the cast (`UserProfilesHandlers.cs`
144), so `a_non_map_params_answers_the_cast_text_the_record_carries` compares
the wrapper's wording and composition against the pin's bytes and not against a
string it formats from its own reading of the catch; the bodies are
`scalars.json`'s `cast_errors` literals and the oracle posts `ScalarCases.CastBodies`,
the same six, so the two records cannot drift. No step of this file carries a
wall-clock stamp, so `cargo xtask profiles trust-verify` compares the replies as
recorded and masks nothing.

`service-mysql.json` and `service-postgres.json` do not exist yet. The
`service-mysql` and `service-postgres` modes of the oracle write them, and the
per-backend differences they would record are listed in
[docs/found/Q34.md](../../docs/found/Q34.md).

`conv.json` is a different kind of record: 65 strings and what .NET 10 makes of
each, written by `ProfilesOracle.dll conv` at the same revision and checked in
so `crates/ferroan-services/src/profiles/convert.rs` is tested against the
pinned runtime rather than against a reading of it. Each record is

| field | meaning |
| --- | --- |
| `input` | the string, which is what a column value reaches after `System.Data.SQLite` materialises it |
| `bool_try_parse` | `{ok, value}` of `bool.TryParse`, which trims whitespace and NUL and accepts only the two words |
| `int_try_parse` | `{ok, value}` of `int.TryParse` |
| `uuid_try_parse` | `{ok, value}` of `UUID.TryParse`, which leaves the zero UUID on failure |
| `new_uuid` | `{ok, value}` of `new UUID(string)`, which throws where `TryParse` refuses and keeps the first 32 hex digits |
| `convert_to_int32` | `{ok, value}` or `{ok: false, error, message}` of `Convert.ToInt32` |
| `convert_to_int16` | the same for `Convert.ToInt16`, which is the line a classified price past 32767 stops at |
| `convert_to_uint32` | the same for `Convert.ToUInt32`, which `classifiedflags` goes through before a `(byte)` cast |

The inputs are the grammar's edges rather than random text: the two words in
each case, padded with whitespace and with NUL; the int bounds and a value past
each; a UUID with and without its hyphens, short, long and non-hex; and the
number forms `Convert.To*` accepts and refuses.

`members.json` is `ProfilesOracle.dll members` at the same revision: the
`OSD.SerializeMembers` and `OSD.DeserializeMembers` forms of the six
`UserProfiles` model classes, each at its set values and at its C# defaults. It
is checked in so `crates/ferroan-services/src/profiles/wire/members.rs` is
tested against the pinned runtime rather than against a reading of it. Each
record is

| field | meaning |
| --- | --- |
| `label` | the class, and whether the case is at its set values or its defaults |
| `serialized` | what `OSDParser.SerializeJsonString` writes for the class, the members a `false`, the integer `0`, an empty string, the zero UUID or undef drops left out |
| `types` | the OSD type `OSD.SerializeMembers` reflection gives each public field, in declaration order, the fields `serialized` drops included |
| `round_trip` | what `SerializeMembers` writes after `DeserializeMembers` reads `serialized` back into a fresh instance |
| `same` | whether `round_trip` equals `serialized`, true for every case |

The defaults cases are what settles the dropping rule: a default
`UserClassifiedAdd` lists all fifteen field types but its `serialized` is
`{"GlobalPos":"<0,0,0>"}` alone, and a `UserAppData` keeps its `UserId` because
that field is a `string` holding the zero UUID's text while a `UUID` field at the
zero UUID is dropped.

The file carries two more arrays beside `members`, both about a map whose member
is the wrong OSD type for the field it lands in. `DeserializeMembers` reads a
field by the type the field declares, so such a member is coerced rather than
skipped, and the coercion is the rule `wire/members.rs` implements.

`mismatch` is one map per class in which every member carries the same OSD type:

| field | meaning |
| --- | --- |
| `label` | the class |
| `variant` | the OSD type every member carries: `OSDString`, `OSDInteger`, `OSDReal` or `OSDBoolean` |
| `value` | that variant's own `SerializeJsonString` text, which is what the Rust side rebuilds the map from |
| `after` | what `SerializeMembers` and `SerializeJsonString` write for the instance `DeserializeMembers` left, or `{ok: false, error, message}` where the pin threw |

`coerce` is one row per (declared kind, form a body can carry that field), and
it is the finer record: which of the five kinds and the one field whose C#
default is null, and what the field holds afterwards.

| field | meaning |
| --- | --- |
| `kind` | `uuid`, `int`, `byte`, `bool`, `string`, or `string, null default` for `UserProfileNotes.Notes` |
| `field` | the field the row reads, which the test asserts against the kind so a cell cannot be read by a kind that does not carry it |
| `input` | the OSD type the member carries |
| `text` | its `SerializeJsonString` text |
| `bits` | on a Real only, its IEEE-754 bits: `NaN` and the two infinities have no JSON number that round trips to them |
| `value` | the field afterwards, or `{ok: false, error, message}` where the pin threw |

`coerce_numbers` is the JSON number texts a body can carry where an `int` field
is expected, and what the pin's reader boxes each into:

| field | meaning |
| --- | --- |
| `text` | the number as a body writes it |
| `type` | the OSD type it becomes — an `OSDInteger` is thirty-two bits wide, so `2147483648` and the values around it are a Long |
| `osd` | `SerializeJsonString` of that value |
| `field` | what a fresh `UserClassifiedAdd`'s `CreationDate` holds after the read |

The one text the pin's cast throws on, `9223372036854775808`, is recorded as
`{ok: false, error, message}`; it is the literal `service.json`'s "number past
long" step carries, and the capture answers it 500 with no body.

`scalars.json` is `ProfilesOracle.dll scalars` at the same revision: the two
texts a Real goes out as, the answer to a UUID text, what the pin's own JSON
reader makes of an `id`, what `OSD.AsString` answers for each OSD type a body can
carry, what its reader and writer make of the request bodies a body can
arrive in, and what the ten `ContainsKey` handlers' `(OSDMap)` cast throws for
each variant. Every value is a
literal in `ScalarCases.cs`, so the file is that mode's stdout byte for byte and
carries no clock, no database and no server. `reals` is

| field | meaning |
| --- | --- |
| `label` | the value as it is written in `ScalarCases.cs` |
| `bits` | its IEEE-754 bits in lower-case hex, which is what the Rust side rebuilds it from: a negative zero, `NaN` and the subnormal have no JSON number that round trips to them |
| `as_string` | `{ok, value}` of `OSD.AsString`, the text the reply's `id` carries when the request sent a number |
| `json` | the same of `OSDParser.SerializeJsonString` |
| `to_string_invariant` | `double.ToString(CultureInfo.InvariantCulture)`, recorded beside the two OSD answers |
| `to_string_g_invariant` | the same under the `"G"` format |

and `uuid_text` is

| field | meaning |
| --- | --- |
| `input` | the text, as a request body carries a UUID field |
| `try_parse` | `{ok, value}` of `UUID.TryParse` |
| `new_uuid` | the same of `new UUID(string)` |
| `field` | what `OSD.DeserializeMembers` leaves in a fresh `UserClassifiedAdd`'s `ClassifiedId` after reading `input` as a map member |

and `json_id` is the sixteen bodies the wire layer's end-to-end test posts, read
by the pin's own `OSDParser.DeserializeJson` — the call `BaseHttpServer.cs` 1433
makes inside a `try` that catches only `LitJson.JsonException`. Nine of them are
numbers, spanning .NET's exponent window and a literal past `double`'s range; the
other seven are the `id` forms that are not a Real — a boolean both ways, an
integer, a JSON string, and the `null`, `{}` and `[]` bodies — because the
handler copies `val.AsString()` whatever the value turned out to be:

| field | meaning |
| --- | --- |
| `literal` | the `id` the body sends |
| `body` | the whole request body, which is what the test posts |
| `id_type` | the OSD type the reader boxed the `id` as |
| `as_string` | `OSD.AsString` of that value, which is what `HandleJsonRpcRequests` copies into the reply's `id` |
| `id_json` | `{ok, value}` of `SerializeJsonString` of a one-member map holding `OSD.FromString(as_string)`, which is the reply's opening for that `id` — the text the wire carries, not the characters above, so an infinity is an escape and not U+221E |
| `error` / `message` | where the reader threw, in place of the three above |
| `json_exception` | whether the throw is a `LitJson.JsonException`, the one type the catch clause names |

`json_exception` is what decides the status, and the record says so rather than
assuming it: the one body it is false for, `9223372036854775808`, throws
`System.InvalidCastException`, escapes the catch clause, and answers the 500 with
no body that `service.json` records for the same literal.

Three of those bodies — `null`, `{}` and `[]` — answer the empty string, and the
reply therefore carries **no `id` member at all**: `JsonRpcResponse.Serialize()`
ends in `OSDParser.SerializeJsonString` of the reply map, and that writer drops a
member whose value is the empty string. `service.json`'s "null id" step is the
capture of the same rule, answering `{"jsonrpc":"2.0","result":[]}`.

`osd_as_string` is `OSD.AsString` of each OSD type a body can carry, recorded
beside the JSON the same value writes as:

| field | meaning |
| --- | --- |
| `label` | the form, as it is written in `ScalarCases.cs` |
| `type` | the `OSDType` the pin boxed it as |
| `as_string` | `{ok, value}` of `OSD.AsString` |
| `json` | the same of `OSDParser.SerializeJsonString` |
| `bits` | for the five Reals, its IEEE-754 bits in lower-case hex, since `NaN` and the two infinities have no JSON number that round trips to them |

The row that matters is the first: a boolean answers **`"1"` or `"0"`**, not
Rust's word for it, and `wire/value.rs`'s `as_string` models that call while
`wire/members.rs`'s `text_of` delegates to it, so one measurement covers both.
The empty-string row is the other one: its `json` is the two quote characters,
which is what `SerializeJsonString` writes for a bare empty string, the drop
being a rule about map members and not about a value written on its own.

`string_bodies` is 31 request bodies whose `v` member carries one escape form,
each recorded three ways because one is not enough:

| field | meaning |
| --- | --- |
| `label` | the form, as it is named in `ScalarCases.cs` |
| `body` | the whole request body, which is what the test parses |
| `type` | the `OSDType` the reader boxed `v` as, always `String` |
| `units` | the UTF-16 code units the .NET string holds, which is what it can hold that a Rust `char` cannot |
| `utf8_hex` | the bytes .NET puts on the wire for it, in upper-case hex |
| `serialized_hex` | the bytes of `SerializeJsonString` of the whole map, hex so that a lone surrogate cannot break the record's own encoding |

The array measures the reader's escapes and the writer's, and the two rules are
not the same one. The reader turns a high escape and the low one after it into the
one astral character, and answers U+FFFD for a broken half — which is what .NET's
own UTF-8 encoding writes for it, so those rows matched before the rejoin existed.
The writer escapes **every** character outside `0x20..=0x7E` as a `u` escape with
upper-case digits; `/` and the raw run from space to tilde are the exceptions,
measured at both ends, and an astral character goes back out as the two escapes
its units are.

One form is recorded and not matched: a lone surrogate. The pin's string keeps the
unit and writes it back unchanged, while a Rust `String` holds no surrogate, so
the port reads U+FFFD and writes that. The four rows whose units hold a broken
half are asserted to *differ* rather than to match.

`malformed_bodies` is 17 bodies the handler answers for, each recorded as the
throw it raises:

| field | meaning |
| --- | --- |
| `label` | the body, as it is named in `ScalarCases.cs` |
| `body` | the whole request body |
| `serialized_hex` | where the body reads, the bytes of `SerializeJsonString` of the map it produced |
| `error` / `message` | where it threw: the exception's full name and its message, which is what the reply's `error.message` carries |
| `json_exception` | whether the throw is a `LitJson.JsonException`, the one type the catch clause names |

Two bodies read and one throws a cast that escapes the catch clause; the other
fourteen are caught. Ten of those fourteen carry a message the port does not send,
and the rule separating LitJson's three texts is not derivable from them —
[docs/found/Q34d.md](../../docs/found/Q34d.md) records the table and why.

`decoder_bodies` is nine bodies in the four byte orders a request can arrive in,
each recorded as the bytes the pin read and what it made of them:

| field | meaning |
| --- | --- |
| `label` | the body, as it is named in `ScalarCases.cs` |
| `codec` | the encoding it was written with: 0 UTF-16LE, 1 UTF-16BE, 2 UTF-32LE, 3 UTF-8 with a mark, 4 UTF-8 without |
| `body_hex` | the bytes the pin read, mark included, so a test drives that body rather than one it re-encodes |
| `units` / `utf8_hex` / `serialized_hex` | where it reads, as for `string_bodies` |

All nine read. The pinned reader honours every byte order mark, so the port's
decoder switching on the mark is the pin's rule and not a tolerance it added, and
the four rows carrying U+1F600 decide the reader's surrogate rejoin: a UTF-16
body holds that character as two units and the pin rejoins them. The first run of
this array measured nothing and said the opposite, because `Encoding.GetBytes`
does not write the preamble and every "with BOM" row went out unmarked.

`cast_errors` is the `(OSDMap)json["params"]` cast the ten `ContainsKey`
handlers make, once per arm of `cast_params` in `handlers.rs`:

| field | meaning |
| --- | --- |
| `label` | the variant, as it is named in `ScalarCases.cs`: one of the six bodies a request can carry, the `uuid` form the mode builds in code, or the `map` the cast accepts |
| `params_literal` | the member's own JSON text, on the six body rows, which is what the end-to-end test puts in a whole request envelope |
| `ok` / `count` | where the cast accepted, the map's member count |
| `error` / `message` | where it threw: `InvalidCastException` and the pinned package's own text, which the handler's catch wraps in the server's `[BASE HTTP SERVER]:` form |

The seven throws are what no capture step carries: every captured `params` that
reaches one of the ten is either absent or a map, so the cast texts rest on this
array alone, and both tests that read it — the arm loop in `handlers.rs` and
the end-to-end test in `profiles_service.rs` — go red on a reworded arm.

`as_string` and `json` are **not** the same text for the same value. Over the
thirty-two values the record shows the exponent letter's case (`1e-05` against
`1E-05`) and what an infinity is (U+221E against `Infinity`) as their only two
differences, both texts fixed from -4 to 16 and exponential below -4 and from 17
up; the writer appends `.0` to a text carrying neither a decimal point nor an
exponent, so `2.0` goes out as `2.0` and `NaN` as `NaN.0`. `field` equals
`try_parse`'s answer wherever that succeeds and the zero UUID wherever it
refuses, which is the rule `wire/members.rs` reads a UUID field through.

`service.json`'s nine envelope steps are read by
`crates/ferroan-services/src/profiles/wire/tests.rs` through `include_str!`; the
other fifty-two steps and the eighteen handlers themselves are replayed by
`crates/ferroan-services/tests/profiles_service.rs` (P1.11e), and
`cargo xtask profiles service-verify` re-records this file from the pin and
compares the two with the wall-clock stamps normalised — the six stamped steps'
`clock` and `expiration` fields are what make that byte compare possible.
`trust.json` is read by the four tests at the top of
`crates/ferroan-services/tests/profiles_service.rs` — the disabled section
against its recorded reply, the three forged bodies from both peers, the
six strict-constructor refusals byte for byte, and the six cast refusals byte
for byte — and `cargo xtask profiles trust-verify` re-records it from the pin.
`conv.json` is read by `convert.rs`'s tests, and `members.json` and
`scalars.json` by the wire layer's member and scalar tests, each through
`include_str!`, so a missing file fails the build rather than skipping the
check. `scalars.json`'s `uuid_text` array is read by `convert.rs`'s tests as
well, so both UUID readers are proved against the record and not only against
the literals beside their assertions; `cast_errors` is read twice — by the arm
loop in `handlers.rs` through `include_str!` and by the cast test in
`profiles_service.rs` through the file, which drives each literal's recorded
body from `trust.json` and compares the whole reply the pin answers, checking
the reply also carries the row's message; every array in `members.json` and
`scalars.json` is read by a test, and one that is not would be a column nobody
checks.
