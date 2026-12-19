# C# login evidence

The login wire evidence from Tranquillity at the `OpenSim-Tranquillity` pin in [REFERENCES.md](../../docs/REFERENCES.md). `request.xml` is the bot's own call, written by the ferroan-bot tests (`FERROAN_BLESS_LOGIN=1 cargo test -p ferroan-bot`). It is the oracle's input, not evidence: the tests check its member values against what the pinned handler read (`request.json`) and against the `mac`, `id0` and `viewer` that Tranquillity's CreateAgent recorded in [`fixtures/region-login/exchanges.json`](../region-login/exchanges.json). Every other file is written by the C# [login oracle](../../tools/login-oracle/README.md):

```sh
cargo xtask login generate
cargo xtask login verify
```

One hundred and three of the files are the oracle's. Forty-four are the Q36a recordings, twelve the Q36e sections, forty-one the Q36f key sets and one the Q36d connector's number recording (`osd-numbers.json`). The five the bot lane left (`request.xml`, `request.json`, `reply-refused.xml`, `reply-success.xml`, `reply-fault.xml`) are unchanged, and `reply-refused.xml` is byte-identical to `failed-user-problem.xml` — the same recording under two names, which the Rust tests assert so the two cannot drift.

- The eight `LLFailedLoginResponse` statics, each through both serializations: `failed-{user-problem,grid-problem,inventory-problem,dead-region-problem,login-blocked-problem,unverified-account-problem,already-logged-in-problem,internal-error}.{xml,llsd}` — `.xml` through `ToHashtable` over the response serializer, `.llsd` through `ToOSDMap` over the informal LLSD serialization.
- The two handler failures the dispatch modes answer differently: `failed-credentials-xmlrpc.xml` (`FailedXMLRPCResponse`'s text) and `failed-credentials-llsd.llsd` (`FailedOSDResponse`'s text), both from the real handler over a request without `first`.
- The faults `BaseHttpServer` writes around the handlers: `fault-login-bad-param.xml` and `fault-login-no-params.xml` (the handler's `(Hashtable)` cast on its first parameter, recorded with a string parameter and with a call whose appended endpoint reaches the cast instead), `fault-method-not-found.xml` (the `-32601` not-found fault), and `set_login_level`'s eight parse outcomes — `fault-set-login-level.xml` (junk), `fault-set-login-level-overflow.xml`, `fault-set-login-level-groups.xml` (a group separator is a `FormatException`, not a thousand), `fault-set-login-level-padded.xml` (the runtime quotes the string it was given, spaces and all), `fault-set-login-level-nbsp.xml` (U+00A0 is not white to the parser, and the quote carries it), `fault-set-login-level-escapes.xml` (the writer's own escapes: a level carrying the entities, a tab, the carriage return, a line feed and a vertical tab faults with all of them quoted, and the serializer writes the entities, raw CR/TAB/LF and `&#xB;` for the control), `fault-set-login-level-escapes-controls.xml` (the level carrying NUL, backspace, form feed, unit separator and DEL faults with all five quoted: the four the writer forbids as uppercase hex references and DEL raw, the escape rule's other half recorded end to end), and `reply-set-login-level-blank.xml` (the whitespace-only level deserializes to `null`, so the handler's null check answers the failure hash instead of any fault).
- The successful `set_login_level` reply: `reply-set-login-level.xml` — the handler wrapping the recording service's `Hashtable { success = true }` (the real service's success value at `LLLoginService.cs` 350) through `XmlRpcResponseSerializer`, pinning the wire's `<boolean>1</boolean>` spelling.
- The codec's two `<double>` halves through the pinned assemblies: `reply-doubles.xml` — the writer's spelling over forty-one values, the boundary the round-four probe settled included (`10000000000000000` fixed and `1E+17` past it, `0.0001` fixed and `1E-05` below) — and `request-doubles.json` — the deserializer's grammar over forty texts: the parser's own white and NUL tail, the comma-grouped thousands the pinned parse reads (the one divergence Ferroan's arm records), the overflow to infinity, the underflow to zero, the words, the dot forms and the refusals.
- The deserializer's CLR mapping, member by member: `request-types.xml` (fifteen members) and `request-types.json` (each member's CLR type and value — `empty`, `sp` and `bareempty` are `null`, `pad` keeps its text and spaces, `dt` is the recorded `Date`).
- The deserializer's string rows, text by text: `request-strings.json` — the CLR string each `<string>` member produced as the hex of its UTF-8 bytes, over twenty-three texts. The literal carriage return (`410D62`) and CRLF (`430D0A44`) rows are the parity claim: the pinned reader performs no end-of-line normalisation. The line feed and raw tab rows, the character references arriving as the characters they name (`450D460B47`) and the two UTF-8 rows (`café U+2028 x` as `636166C3A920E280A878`, the no-break space as `C2A078C2A0`) round it out; the whitespace-only rows map the `null` rule's whole extent — the four ASCII whites, one by one and in a mix, are the pinned `null`s, while VT, FF, NEL, the no-break space, U+1680, U+2000, U+2028, U+2029, U+202F, U+205F, U+3000 and NUL are Strings.
- The deserializer's integer and boolean grammar, text by text and member by member: `request-integers.json` — forty-five texts under each of `<i4>`, `<int>` and `<boolean>`, 135 cases, each carrying the CLR type and the `.ToString()` value the pinned parse produced or the exception it threw. `xmlrpc.dll` ships as a binary and its code is not copied, so this recording is the only observable evidence the three arms have: the parser's own white and NUL tail, the sign, the leading zeros, the group separator, the hex and currency refusals, the i32 range at both ends, the empty and whitespace-only elements' `ArgumentNullException`, and the `<boolean>` arm's Int16 — 0 and 1 are the Booleans, every other integer inside that range is the parameter's own text, and both of its ends are recorded with one past each.
- The first param's shape under both registered methods: `request-first-params.json` — nine shapes (the nil, a string, `<i4>`, `<int>`, a boolean, a double, a `dateTime.iso8601`, an array and a struct that satisfies both credential rules) under `login_to_simulator` and `set_login_level`, 18 cases, each carrying the serialized reply the real handler gave. The nil is the one shape the pin's `(Hashtable)` cast accepts and then null-checks, so it answers the failed reply; the seven rows beside it throw the cast, and each fault names the runtime type the pinned deserializer produced — `System.String`, `System.Int32` for both integer spellings, `System.Boolean`, `System.Double`, `System.DateTime`, `System.Collections.ArrayList`. The struct row drives the recording service and answers the success reply.
- The param count's effect on the three values `BaseHttpServer` appends: `request-appended-params.json` — fifteen cases (no params, marked and unmarked; one, with and without the header; two, with a struct first and with a nil first; three, marked and unmarked; four with a parsable string, an unparsable string, a nil, a whitespace string and an `<i4>`; and five) under `login_to_simulator` and `set_login_level`, 30 rows, each carrying the serialized reply the real handler gave beside what the login service saw. `Params[0]` is the caller for a call whose wire carried none, and `Params[3]` — the value the `(string)` cast at `LLLoginHandlers.cs` 61 reads, and reads before the request-data null check — is the header for one param, a `System.Uri` for two, the caller for three and the fourth wire param for four or more. So the two- and three-param rows answer that cast's fault, the nil-first row answers it too where a null check first would answer the failure, and the four-param rows record the address their fourth param became: `203.0.113.7:0`, never the `203.0.113.9` header those rows also carry, with the proxy row classifying by it. A marked request's caller is a `ScriptRequestEndPoint`, and every fault on one names `OpenSim.Framework.Servers.HttpServer.ScriptRequestEndPoint`. `set_login_level` reads `Params[0]` only, so its rows answer the same reply at every count that carries a param and record the caller's own address unmoved.
- The Nini Core tolerance the connector's reads run through: `request-nini.json` — the pinned `nini-core` 0.9.2.16 reading an ini file the recorder wrote, then `GetBoolean` and `GetInt` on the section `LLLoginServiceInConnector` reads. Thirty-two boolean rows and twenty-eight integer rows, each carrying the text fed to the reader, what the reader stored, and the answer or the exception. The raw column is the trim half of the rule: a trailing no-break space and a leading space or tab go, and a leading no-break space, VT, FF, U+2000, U+3000 and every NUL stay. `GetBoolean` then strips the NULs and resolves what is left against its alias table, so only the two words in any case reach a Boolean and `on`, `off`, `yes`, `no`, `1`, `0` and the empty value throw; `GetInt` runs `Int32.Parse` over the raw text, so a trailing NUL reads and a leading one, a separator, a hex or a fraction does not, and past the range throws `OverflowException` rather than `FormatException`. The fixture carries no runtime version: `Environment.Version` is host-local metadata in a byte-compared gate, so each run's log names the runtime instead.
- The connector's number reads (Q36d): `osd-numbers.json` — the shipped OSD package's `AsString` spelling over the thirty-two reals of the exponent-range table (fixed notation for decimal exponents -4 through 16, `e+xx`/`e-xx` past it, `-0` keeping its sign), the package's JSON parser's spellings over the four number reader members, and, over each of the forty-two parse-table texts, the package's `AsReal` beside the version branch's own `float.Parse` under `Culture.FormatProvider` (`SimulationServiceConnector.cs` 377–378) — the value each answered, the float widened to the double it fills, or the exception it threw — and the package's JSON writer's own member text over the nineteen Real values of the writer table, because the launch's bodies go through `OSDParser.SerializeJsonString` and its spelling is not `AsString`'s: fixed notation for decimal exponents -4 through 16, .NET's upper-case `E` form past it, a `.0` appended to a text carrying neither a dot nor an `E`, and the specials as `Infinity.0`, `-Infinity.0` and `NaN.0` — not valid JSON on either side of the wire, and the pin's spelling all the way down. Both parses run under the fixed en-US culture the pin's handler installs (`BaseHttpServer.cs` 620), and the culture is half the finding: the package's `AsReal` matches the `Infinity` words against the current culture's positive-infinity symbol, `∞` under en-US on Linux and the word only under Windows' NLS data, so every word records the parse's `0` ([docs/found/Q36d.md](../../docs/found/Q36d.md)'s culture bullet), and the `float_to_string` rows measure the raw `float.ToString()` and the `Vector3.ToString()` compound the launch's two vector members ride (316, `AgentCircuitData.cs` 214) under the same culture — fixed notation for decimal exponents -4 through 8, .NET's upper-case `E` form with a two-digit exponent past it and below -4 at every digit count, `NaN` the word and the culture's infinite symbols — over the forty-six values the reachable domain spans. The `member_reads` rows measure the package's `AsBoolean`, `AsString` and `AsReal` over the twenty JSON member forms the launch's answers carry — the `success` reads, the `carried_riders` capability and the version members — the one-member containers' `true` content arm, the string rejects and the untrimmed `"False "` accept, and the empty string's parse to the `Unknown` included. The table tests in `crates/ferroan-services/src/login/launch.rs` read their expected values from this file and nowhere else.
- The address rule over fourteen recorded cases: `request-addresses.json` — the eight rule cases beside six padded first parts (a lone space, leading, trailing, both, a padded first part of a list and a leading tab), every one recorded as the caller's own address: the pin's `IPAddress.Parse` trims nothing, so a padded first part is a parse failure and the handler keeps the connection's address.
- The credential rule over fifteen: `request-credentials.json`, including the web-key cases (`web-key-empty` fails the rule because the deserializer's null is the missing member's equal) and the `start-blank` `NullReferenceException` fault.
- The LLSD login form: `request-llsd.xml` (the request body), `request-llsd.json` (what the real `HandleLLSDLogin` passed to `Login`, its `missing_key` drive, its `undef_members` drive — the three credential members present as `<undef/>`, which the pin's `TryGetValue` passes and whose `AsString()` is `""`, so `Login` is called with three empty strings — and the non-map shape) and `reply-llsd.xml` (the handler's reply for the main drive, byte-identical to `failed-user-problem.llsd` because the recording service answers `UserProblem`).
- The reply's sections over eleven fixed input sets (Q36e): `reply-sections-*.xml` and `request-sections.json`. Each builds the pin's real `LLLoginResponse` through its twenty-nine-argument constructor and records what `assemble` reproduces — the defaults `SetDefaultValues` leaves, the inventory, library, gesture, home and region sections, `FillOutSeedCap` and the DST switch. The eleven differ in one section each, so an implementation that always fills a section, or never fills one, cannot match; nine fix `login-flags[0].daylight_savings` because the switch reads `DateTime.Now` (285, 308, 312) and a recording is re-derived on another day, and the two that do not configure arms answering the same text whatever the clock reads. `request-sections.json` also carries the DST switch's rule over seven configured zone values at six fixed instants. `tests/login_sections.rs` (19 tests) compares against these and asserts the member set, so a dropped or invented section is a difference in the key set and not only in a value.

- The reply's two key sets, the buddy list and both serializers over twenty fixed input sets (Q36f): `reply-keys-*.xml`, `reply-keys-*.llsd` and `request-keys.json`. Each case records the same object twice, as `BaseHttpServer` serializes `ToHashtable` (492–610) and through `OSDParser.SerializeLLSDXmlBytes` over `ToOSDMap` (612–732). The XML-RPC comparison is byte for byte, which is what makes the pin's `XmlTextWriter` spellings observable — a CLR null as `<value />` and not `<value><nil/>`, an empty `ArrayList` as `<array><data /></array>` — and the LLSD comparison folds every map ordinally, because `XmlRpcResponseSerializer` writes members in ordinal key order and `ArrayListToOSDArray` walks a real `Hashtable` (740) whose enumeration is a per-process one. Array order is not folded. `request-keys.json` carries each case's inputs, the `seconds_since_epoch` both serializers read from the wall clock (525, 631) and `osd_top_level_keys`, the live `OSDMap`'s insertion order per case. `SerializeLLSDXmlBytes` sorts every map before it writes one, so all twenty recorded files are in ordinal order and that sequence is a property of the recording rather than of the wire; the two forms test their conditionals in a different order (557–597 against 696–720), and the recording is where that shows. `tests/login_keys.rs` (13 tests) also drives every case through `LLLoginHandlers`' two registered handlers and compares the XML-RPC bytes with the fixture.

## `flow/` — what the service decides (Q36b–Q36d)

The files beside this one record the wire: what `LLLoginHandlers` and
`LLLoginResponse` answer. [`flow/`](flow/) records the service behind them, and
it is written by the same tool in its second mode:

```sh
cargo xtask login flow generate
cargo xtask login flow verify
```

- `flow/startup.json` — nineteen configs, each constructed by the pin's real
  `LLLoginService`, recording every protected field the constructor's reads land
  in (`LLLoginService.cs` 73–96), the two compiled client patterns as present or
  null, the fourteen plugin slots as loaded or null, and the stored welcome
  message by its byte length, digest and first and last 24 characters. Each
  also carries `downloads`, the count of requests the case's own loopback
  listeners answered: the download at 174–193 is the constructor's one side
  effect that leaves the process, and a case whose constructor throws stores no
  field to show it in, so the count is recorded for every case and not only for
  the four whose `MessageUrl` names a listener that answers. The four cases the
  constructor refuses are recorded as the exception each throws: `no-section`
  (`No section LoginService in config file`, 106–107), `missing-service-specs`
  (`LoginService is missing service specifications`, 237–238)
  `missing-service-specs-with-a-bad-level`, which carries no account service
  *and* a `MinLoginLevel` that will not parse and throws `FormatException` over
  the value instead — 236–238 is the last read the constructor makes, after
  `GetInt` at 123 and after the download at 174–193, so another faulty read
  wins — and `bad-groups-after-the-download`, which carries a `MessageUrl` and a
  `[Groups] MaxAgentGroups` that will not parse, throws `FormatException` over
  the value with `downloads` 1, recording that the GET at 174–193 ran before the
  read at 198–201 refused. The section-walk precedence is measured, not assumed:
  `access-control-both` and `access-control-later-empty` show the later section
  winning even when its value is empty, and `gatekeeper-sections` shows
  `[LoginService]` beating `[Hypergrid]` and `[Startup]` for `GatekeeperURI`,
  which is what `Util.GetConfigVarFromSections` (2154–2174) does by carrying the
  running value as the next section's default.
- `flow/admission.json` — forty-five cases, each carrying the config, the eleven
  `Login` arguments, the reply, the three console commands the constructor
  registered, the ordered call log of every service call the admission made and
  every HTTP request it sent. The reply is named by the
  `LLFailedLoginResponse` static the pin returned, so the eight refusals are told
  apart by the recording and not by a transcription of their text. The client
  rule's two arms are separated by an anchored pattern in both directions, the
  duplicate-presence branch is recorded five ways (stale, live, past the
  branch by a nil `LastRegionID`, past it by no record at all, and
  switched off), the exception path is recorded twice — once from a null skeleton
  whose count throws at 540 and once from a store that refuses — and the token
  rule at 489 is recorded four ways, the plain refusal beside the braced and
  the `urn:uuid:` spellings the pin's `UUID.TryParse` takes and the dashed
  form it refuses. Seven `SetLevel` cases and one console case share the file
  and are checked by their own tests. The twenty-second is
  `live-session-message-key-controls`, whose `[Messaging] MessageKey` carries a
  carriage return, a line feed, a tab, a vertical tab, a form feed, a NUL, a
  DEL, a no-break space and the three entity characters; the ini format is
  line-based and Nini-core 0.9.2.16 refuses a line feed inside a value, so the
  case carries the key as a `config_memory` row the oracle installed on the
  loaded config source before the constructor read it, beside the ini text the
  file held.
  Each case also carries the `stubs` block its stubs were configured with — the
  account's level, principal, scope and refusal, the token and real id, the
  GridUser record, the region's shape and URI, the presence count, the
  inventory skeleton, the simulation service's and the avatar service's rows —
  so a Rust test can be fed the pin's own inputs and compared on its outputs
  alone; a recording of outputs only would leave such a test comparing Ferroan
  against its own expectations. The call log carries the
  pin's own signature for every call, down to the `out realID` the
  four-argument `Authenticate` writes and the `(position)` and `(look)` the
  `LoggedOut` calls carry.
- `flow/god-kill-request.xml` — the `grid_instant_message` body the pin's
  `InstantMessageServiceConnector.SendInstantMessage` put on the wire, captured
  from a loopback listener rather than read out of the service's fields. This is
  the evidence for the member tags: sixteen `<string>` members, the
  connector's own `region_handle` as an **`<i4>`** (its caller assigns a CLR
  `int` at `InstantMessageServiceConnector.cs` 51, after the converter
  returned), and `message_key` present only when `[Messaging]` holds one — the
  no-key case is in `admission.json` with seventeen members against this one's
  eighteen.
- `flow/god-kill.json` — the same POSTs a second time, as the writer emitted
  them and not as a document reads them: one row per `grid_instant_message`,
  carrying the key the pin read, the body's own `to_agent_id` and `region_id`
  checked against the recorders' answers, the fixed timestamp, the posted byte
  count, the folded body's byte count and digest, the folded body itself, and
  the request head's `Content-Type` as the listener received it — the writer is
  `XmlRpcRequest.Send` inside the pinned `Library/xmlrpc.dll`, a binary and not
  source in the tree, and it posts the bare media type with no charset.
  This is the evidence for the **escaping**: the file above is re-rendered from
  a parsed document, and a parsed value read through `InnerText` decodes a
  character reference back to the character it names, so it cannot tell `&#xD;`
  from a carriage return. The pin posts the carriage return, the line feed and
  the tab **raw**, spells the vertical tab, the form feed and the NUL `&#xB;`,
  `&#xC;` and `&#x0;` — uppercase, unpadded — and leaves the DEL and the
  no-break space raw, which is the rule `crates/ferroan-services/src/login/god_kill.rs`'s
  `escape()` now carries and `every_posted_god_kill_body_is_the_pin_s` compares
  byte for byte. The response-side recording above says the same rule, so the
  two serializers of `xmlrpc.dll` agree.
- `flow/destination.json` — fifteen destination decisions (Q36c), recorded by
  driving the pin's own private `FindDestination` by reflection because no
  `Login` reply carries it: each case's start location, the account, the record
  and the home built the way the admission would, and the decision block the
  method answered — the destination region, `where`, the position, the lookAt
  and the flags — beside the call sequence it made.
- `flow/launch.json` — the launch's wire (Q36d): the pin's real
  `SimulationServiceConnector` installed as the local simulation service over a
  loopback sink the case scripts, the `Login` driven to the launch-failure path
  at 645–651 on purpose — the success path past 654 is the reply's row
  (P1.13f) — and every exchange the connector made captured: the method, the
  masked target, the four headers the connector's shape turns on, the body
  folded over the three random members and the byte count where the body
  carries none, beside the scripted answers, the failed reply's three members
  read off the object the pin answered, the whole call sequence and the
  stubs' configured inputs. The three cases: the create's member failure is
  the attempt's, the bare-`false` answer's retry order through the fallback
  relaunch, and the `uri:` start-location's parsed coordinates — past the
  fixed band in opposite directions — riding both vector members at the raw
  float rule's spelling.
- `flow/manifest.txt` — the revision and every member the recording fixes
  rather than captures.

`flow/` holds exactly those seven files and `flow verify` fails on a stray one.

The identities are fixed test values. No live grid or real account is involved.
