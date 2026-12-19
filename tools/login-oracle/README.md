# Login oracle

`cargo xtask login generate` writes the C# side of `fixtures/login`, and `cargo xtask login verify` rebuilds it and requires the same bytes. Both build a scratch copy of the Tranquillity pin (`OpenSim-Tranquillity` in [REFERENCES.md](../../docs/REFERENCES.md)); `FERROAN_REF` stays read-only.

The tool references the pinned `OpenSim.Server.Handlers` and `OpenSim.Services.LLLoginService` projects and the `Library/xmlrpc.dll` the region and grid servers compile against. It does not copy those sources into Ferroan and it does not start a server.

- `request.xml` is the bot's login call for a fixed test account. The ferroan-bot tests write it when `FERROAN_BLESS_LOGIN=1` is set and otherwise require the same bytes. The oracle reads it with `XmlRpcRequestDeserializer`, adds the three parameters `BaseHttpServer.HandleXmlRpcRequests` adds, and calls the real `LLLoginHandlers.HandleXMLRPCLogin` with a login service that records its arguments. `request.json` holds the CLR type and value of every member and what the handler passed to `ILoginService.Login`.
- `reply-refused.xml` is that handler's reply, `LLFailedLoginResponse.UserProblem`.
- `reply-success.xml` is a default `LLLoginResponse` with fixed identities, a 512 by 256 region, one inventory root and one skeleton folder, through `ToHashtable`. `seconds_since_epoch`, the one wall-clock member, is fixed.
- `reply-fault.xml` is the fault `BaseHttpServer` writes when a registered method throws. `xmlrpc.dll` writes it as a plain parameter, not a `<fault>` element (TB257).
- The eight `LLFailedLoginResponse` statics (`failed-*.xml` through `ToHashtable`, `failed-*.llsd` through `ToOSDMap`), the two handler failure texts from the real handlers (`failed-credentials-xmlrpc.xml`, `failed-credentials-llsd.llsd`), the cast and not-found faults (`fault-login-bad-param.xml`, `fault-login-no-params.xml`, `fault-method-not-found.xml`) and `set_login_level`'s eight parse outcomes (`fault-set-login-level*.xml`, `reply-set-login-level-blank.xml`) and its successful reply (`reply-set-login-level.xml`, the recording service's `Hashtable { success = true }` through the real handler and serializer).
- `request-types.xml`/`.json` records the deserializer's CLR mapping for fifteen members, member by member: whitespace-only and empty strings are `null`, a padded string keeps its text, and `dateTime.iso8601` carries only the compact form, with the `Date`'s en-US `ToString()` text.
- `reply-doubles.xml` records the serializer's `<double>` spelling over forty-one values and `request-doubles.json` the deserializer's `<double>` grammar over forty texts. The rows are the probes' own: on the way out the fixed-versus-exponent boundary, the range's ends, the subnormals and the three specials; on the way in the parser's white and NUL tail, the comma-grouped thousands, the overflow and underflow, the words, the dot forms and the refusals.
- `request-strings.json` records the deserializer's `<string>` rows over twenty-three texts: the literal CR and CRLF kept as written — the parity claim the wire test replays byte for byte — the references arriving as the characters they name, the UTF-8 rows as the hex of the CLR string's bytes, and the whitespace-only rows mapping the `null` rule's whole extent: the four ASCII whites are the pinned `null`s; VT, FF, NEL, the no-break space, U+1680, U+2000, U+2028/9, U+202F, U+205F, U+3000 and NUL are Strings.
- `request-integers.json` records the deserializer's `<i4>`, `<int>` and `<boolean>` grammar over forty-five texts, each driven under all three members: the CLR type and `.ToString()` value each answers, or the exception it threw. The overflow rows name the type each arm parses with — an Int16 for `<boolean>`, an Int32 for the two integer arms — and both ends of the narrower range are carried, so those arms' grammar rests on this recording and not on a probe.
- `request-first-params.json` records what each registered handler answers when the call's first param is not the `Hashtable` it casts to: nine shapes under both methods, each carrying the serialized reply the wire carries. The nil row is the cast the pin accepts and null-checks; the seven rows beside it are the cast's refusal, every fault naming the runtime type the deserializer produced; and the struct row satisfies both credential rules and drives the recording service.
- `request-appended-params.json` records what each registered handler answers as the wire's param count moves the three values `BaseHttpServer.HandleXmlRpcRequests` appends after the wire params — the caller, `request.Url` and the `X-Forwarded-For` header (1218–1233): fifteen cases under both methods, each carrying the serialized reply the wire carries beside what the login service saw. `Params[0]` is the caller for a call whose wire carried none, and `Params[3]` — the value the `(string)` cast at `LLLoginHandlers.cs` 61 reads — is the header for one param, a `System.Uri` for two, the caller for three and the fourth wire param for four or more, so those rows answer the cast's fault or record the address a parsable fourth param became. A marked request's caller is a `ScriptRequestEndPoint` (`ScriptRequestEndPoint.cs` 47–53) and a cast on it names that type, and the four-param rows carry an `X-Forwarded-For` header as well, so the recorded address is pinned to the param and not to the header.
- `request-nini.json` records the Nini Core tolerance the connector's reads run through: the pinned `nini-core` reading an ini file the recorder writes, then `GetBoolean` and `GetInt` on the section `LLLoginServiceInConnector` reads, over thirty-six boolean and twenty-eight integer texts. The reader's own stored value is recorded beside every verdict, because the trim is half the rule and `GetBoolean`'s half is the NUL strip and the alias table. The four rows last hold the order of the two halves apart: the reader trims and keeps the NUL, so `true\u0000 ` stores `true\u0000` and reads, while `\u0000 true`, `true \u0000` and `true\t\u0000` store text whose NULs `GetBoolean` strips and leave white at an end the reader never saw, and each throws `ArgumentException: Alias value not found` — a strip-then-trim would answer `true` for all three. No fixture carries a runtime version: `Environment.Version` is host-local metadata in a byte-compared gate, so the run log names the runtime instead.
- `request-addresses.json` records the forwarded-for and classification rules over fourteen cases — the eight rule cases beside six padded first parts, every padded one recorded as the caller's own address because the pin's `IPAddress.Parse` trims nothing; `request-credentials.json` the credential rule over fifteen, including the two cases the handler answers into `BaseHttpServer`'s fault (`Invalid UUID`, and the `NullReferenceException` a whitespace-only `start` throws).
- `osd-numbers.json` records the connector's number reads (Q36d): the shipped OSD package's `AsString` over the thirty-two reals of the exponent-range table and its JSON parser's spellings over four number members, and the package's `AsReal` beside the version branch's own `float.Parse` under `Culture.FormatProvider` (`SimulationServiceConnector.cs` 377–378) over the forty-two parse-table texts — the value each answered, the float widened to the double it fills, or the exception it threw — and the package's JSON writer's own member text over the nineteen Real values of the writer table, because the launch's bodies go through `OSDParser.SerializeJsonString` and its spelling is not `AsString`'s: fixed notation for decimal exponents -4 through 16, .NET's upper-case `E` form past it, a `.0` appended to a text carrying neither a dot nor an `E`, and the specials as `Infinity.0`, `-Infinity.0` and `NaN.0` — not valid JSON on either side of the wire, and the pin's spelling all the way down. Both parses run under the fixed en-US culture the pin's handler installs (`BaseHttpServer.cs` 620), and the recording is of that culture: the package's `AsReal` matches the `Infinity` words against the current culture's positive-infinity symbol — `∞` under en-US on Linux, the word only under Windows' NLS data — so every word records the parse's `0`, and the invariant-culture answers a scratch probe once recorded are not ([docs/found/Q36d.md](../../docs/found/Q36d.md)'s culture bullet). The `float_to_string` rows measure the raw `float.ToString()` and the `Vector3.ToString()` compound the launch's two vector members ride (316's `position.ToString()`, `AgentCircuitData.cs` 214's `startpos.ToString()`) under the same culture — fixed notation for decimal exponents -4 through 8, .NET's upper-case `E` form with a two-digit exponent past it and below -4 at every digit count, `NaN` the word and the culture's infinite symbols — over the forty-six values the reachable domain spans, the uri branch's decimal texts and the stored rows' bits included. The `member_reads` rows measure the package's `AsBoolean`, `AsString` and `AsReal` over the twenty JSON member forms the launch's answers carry — the two `success` reads, the `carried_riders` capability and the version members — each row carrying the type the package's parser answers for the form: the one-member containers answer `true` and the empty ones, the `null`'s `Unknown` and the zeros answer `false`, `"false"` answers false under ignore-case while `"False "` answers true untrimmed, and the wire's empty string parses to the `Unknown` whose three answers the empty text's agree with. The table tests in `crates/ferroan-services/src/login/launch.rs` read their expected values from this recording and nowhere else.
- `request-llsd.xml`/`.json` records the LLSD login form: the request body, what the real `HandleLLSDLogin` passed to `Login`, its `missing_key` drive (the `OSDMap` indexer answers a missing `version`/`channel`/`mac`/`id0` with empty text), its `undef_members` drive (the three credential members present as `<undef/>`, which the pin's `TryGetValue` passes and whose `AsString()` is `""`, so `Login` is called with three empty strings), and the non-map shape. `reply-llsd.xml` is the handler's reply for the main drive.
- `reply-sections-*.xml` and `request-sections.json` are the reply's sections (Q36e). Each of eleven fixed input sets builds the pin's real `LLLoginResponse` through its twenty-nine-argument constructor (238–316) and records the reply as `BaseHttpServer` serializes it: with and without a library service, with a library whose root folder is null, with and without gestures, with and without a home region, with a null skeleton list, with a destination whose external endpoint is null, with two zero-parent roots, with floats at the en-US general spelling's edges, with `DSTZone` `"none"`, and with `DSTZone` `"Nowhere/Nothing;Asia/Tokyo"`. The eleven differ in one section each, so an implementation that always fills a section, or never fills one, cannot match. `request-sections.json` carries each case's inputs, the members the files fix because they read the wall clock, and the DST switch's rule: for seven configured `DSTZone` values at six fixed instants — the middle of January and of July, and the 2026 United States transitions either side of the hour — the arm taken, every entry the split on ';' produces and whether the host resolved it, the winner, whether the none-resolved path ran, and `IsDaylightSavingTime` for the winner at each instant. `seconds_since_epoch` is fixed in every file, as `reply-success.xml` already fixes it. `login-flags[0].daylight_savings` is fixed in nine of the eleven: `dst-none` and `dst-list` leave it to the pin's real constructor, the first because the `"none"` arm (281–283) consults neither a zone nor the clock and the second because its first entry resolves nowhere and its second, `Asia/Tokyo`, has not observed daylight time since 1951, so both files carry the `N` the constructor wrote and `fixed_members.daylight_savings_captured` names them. The `dst` block is otherwise a **transcription** of the switch's control flow and not a capture — it re-implements the arm order (279–287), the split on ';' (289), the break at the first entry that resolves (295 and 301) and the none-resolved fallback (304–309), and calls the pinned `TimeZoneInfo` for `FindSystemTimeZoneById` (295) and `IsDaylightSavingTime` (285, 308, 312) — so a misreading of those four lands the same on both sides for the nine values whose arms read the clock, and the two captured files are what tell the none arm and the list arm's selection apart: `the_captured_dst_arms_are_not_transcriptions` compares each recorded `N` against what Ferroan answers at all six instants and asserts the arm names the zone it selected and does not fall back. The host's own zone is not recorded for the `"local"` arm or for the fallback, because both are host-local metadata in a byte-compared gate; the recording does show the pin resolving `Pacific Standard Time` on Linux, which the IANA-only database Ferroan's reader names does not. `inventory-skel-lib`'s folder order is a **transcription** in the same sense and not a capture. The oracle's `StubLibrary` fixes its four folders and their insertion order by hand — root `TestLibrary`, `Animations` and `Poses` under it, `Sit` under `Animations` — and the order it writes is the pin's traversal shape read from `LibraryService.cs` 273–296 and not that service's own output for this tree: `GetAllFolders` (273–284) adds the root and then everything `TraverseFolder` (286–295) answers, which is a node's direct children followed by each child's subtree, and `TraverseFolder` is private while `LibraryService`'s constructor (78) reads `inventory/Libraries.xml` through an `IConfigSource` as a `ServiceBase`, so standing up the real one inside this tool would mean its config and asset layers as well. For this tree the two shapes differ and the fixture separates them — the pin's order is root, Animations, Poses, Sit where a plain pre-order answers root, Animations, Sit, Poses — but what the fixture proves is that Ferroan's `get_inventory_library` walks `GetAllFolders`' answer in the order the stub handed it, and `the_library_order_is_the_pins_traversal` and `the_walk_takes_the_first_childs_subtree_before_the_second` compare against that recording, so both are self-certifying as to the rule. The rule's evidence is elsewhere and it is a capture: `tools/library-oracle` calls the pin's live `GetAllFolders` at its line 188 and records a whole tree in the pin's order behind an order-sensitive digest, and `cargo xtask library compare` re-runs that against the prepared pin, so a misreading of 273–296 shows up there and not here.
- `reply-keys-*.xml`, `reply-keys-*.llsd` and `request-keys.json` are the reply's two key sets and the buddy list (Q36f). Each of twenty fixed input sets builds the pin's real `LLLoginResponse` through its twenty-nine-argument constructor (238–316) and records the reply twice: `reply-keys-<case>.xml` as `BaseHttpServer` serializes `ToHashtable` (492–610) and `reply-keys-<case>.llsd` through `OSDParser.SerializeLLSDXmlBytes` over `ToOSDMap` (612–732). `bare` is the minimal key set — a library, the full buddy list and every conditional URL text empty — so the only conditional keys it carries are `buddy-list` and `classified_fee`, whose input is the default `"0"`; the nine single-key cases (`search`, `agent-appearance`, `map-server`, `profile-server`, `destination-guide`, `avatar-picker`, `openid`, `currency`, `classified-fee-empty`) each turn one conditional on beside it, so a key written for the wrong field or a conditional whose test reads the wrong one differs from at least one file; and `all-urls` turns all ten on at once, which is what tells a first-conditional-only implementation from one that tests each. The six structural cases are the buddy list's three outcomes — `buddies` with entries present, from two rows of its own whose stored identifiers are upper and mixed-case hex so the recorded `BuddyID`s are the canonical lower-case texts `friendID.ToString()` (788) answers and not the stored spellings, an outcome every other case's lower-case identifiers cannot show; `no-friends-service` with the empty one `LLLoginService.cs` 656–662 answers when no friends service is configured, and `no-buddy-list` with the `m_buddyList` the setter's null leaves, whose key is absent from both forms — plus `no-library`, whose LLSD file is the catch's `InternalError` map (TB350) and whose XML file is the reply with a nil `inventory-lib-root`; `no-endpoint`, whose null `SimAddress` is a nil member at 517 and an empty String at 624; `negative-region`, whose `-1` and `i32::MIN` the two integer casts carry as bits; and the three `String.Replace` shapes `welcome-twice`, `welcome-token-in-name` and `welcome-none`. The shared buddy rows are seven, and every case but `buddies` carries them: one with `TheirFlags = -1`, the universal identifier's name, URL and secret halves, two junk identifiers (a short one and one whose head is not a uuid) and a thirty-two-character one the length test refuses, beside the same pair twice — so the three entries the pin answers come with the duplicate kept, because `AddNewBuddy`'s `Contains` (1168) compares references on a class that overrides neither `Equals` nor `GetHashCode` (TB384). The `buddies` case's own two rows are the upper-case-hex thirty-six-character spelling and a mixed-case head beside the universal identifier's halves, one per parse shape `ParseUniversalUserIdentifier` (4333–4340) has; the recording is the measurement of what the pin's `UUID` does with their case, re-derivable by `verify`. `request-keys.json` carries every case's inputs, `seconds_since_epoch` — the one member both serializers read from the wall clock (525, 631) — and `osd_top_level_keys`, the live `OSDMap`'s insertion order per case. `SerializeLLSDXmlBytes` sorts every map before it writes one — all 526 non-empty maps in the twenty recorded files are in ordinal order — so that sequence is a property of the pin's object and not of its bytes; the two forms still test their conditionals in a different order (557–597 against 696–720), and Ferroan reproduces the pin's in memory. Every map in both files is folded ordinally, because `XmlRpcResponseSerializer` writes members in ordinal key order and `ArrayListToOSDArray` walks a real `Hashtable` (740) whose enumeration is a per-process one, and `Ordered` and `OrderedOsd` are what make the recordings re-derivable; array order is not folded, because it is the order the pin's `ArrayList.Add` calls made.

Every reply is serialized as `BaseHttpServer` serializes it: `XmlRpcResponseSerializer` on an unformatted `XmlTextWriter` with UTF-8 and no byte-order mark. The writer's escapes are recorded by `fault-set-login-level-escapes.xml` and `fault-set-login-level-escapes-controls.xml`: the three entities, the controls XML 1.0 forbids in content as uppercase hex references (`&#xB;`), and everything else raw — the carriage return, tab, line feed and the no-break space included. Struct members are written in ordinal key order: a `Hashtable` of strings enumerates in a per-process order because .NET randomizes string hashes, so the live server's member order is not fixed either.

## The flow mode (Q36b–Q36d)

`cargo xtask login flow generate` and `cargo xtask login flow verify` run the
same tool in a second mode, which writes `fixtures/login/flow/` instead of
`fixtures/login/`. The wire mode above records what the handler and the reply
serializer answer; this one constructs the pin's real `LLLoginService` and
records what the **service** decides — its constructor's reads, its admission's
reply and the order it called its services in, its exception path, the
destination decision the launch consumes, recorded by driving its private
`FindDestination` by reflection because no reply carries it — and, in the two
launch cases, the wire the pin's real `SimulationServiceConnector` speaks to a
region.

The constructor's plugin loads are pointed at this tool's own assembly, which
holds no public type implementing any of the service interfaces, so
`ServerUtils.LoadPlugin` (`ServerUtils.cs` 186–292) answers `null` after logging
and the constructor still completes: the two required keys are checked for
*length* only (`LLLoginService.cs` 237–238), not for the objects loaded from
them. The seven services the admission and the launch read are then installed over
the pin's protected fields as `DispatchProxy` recorders, the shape
`tools/creator-name-oracle`, `tools/parcel-props-oracle` and
`tools/oar-parcels-oracle` use. That departs from the way Robust builds the
service and `docs/found/Q36b.md` records it; the alternative — public stub
classes over the same seven interfaces — hand-writes every member they
declare, and buys nothing the recorder shape does not.

`MainConsole.Instance` is installed before every construction and the static
`Initialized` flag (`LLLoginService.cs` 53) is cleared, because
`RegisterCommands` (289–293) dereferences the console and the pin registers its
commands once per process.

Every admission row also carries the `stubs` block its stubs were configured
with — the account's level, principal, scope and refusal, the token and real
id, the GridUser record, the region the grid service answers per lookup kind,
the inventory service's state, the presence service's `LoginAgent` answer,
the simulation service's and the avatar service's — beside the config, the
request, the reply, the call sequence, the HTTP exchanges and the console
transcript. A recording of outputs
alone would leave a Rust test comparing Ferroan against its own expectations;
with the inputs beside them the test feeds the pin the same inputs and compares
only its outputs.

The region block is a list per lookup — `by_uuid`, `by_name`, `defaults`,
`fallback` and `online` — and not the one shape Q36b recorded, because the
continuation reads the grid service five ways: `GetRegionByUUID` for the home
and the last region, `GetRegionByName` for a `uri:` start, and the default,
fallback and online lists `FindAlternativeRegion` and the destination fallbacks
walk. A case configures only the lookups it reaches and an empty list means the
stub answers nothing for that kind, so forty of the forty-five rows configure
no region by uuid at all; the five that do are the four god-kill cases that
post to a region and `godlike-flag`. The inventory block carries `installed`
(the gate at 527 reads it as the pin's `m_InventoryService == null` test does),
the skeleton as `null`, `empty` or `populated` — the three arms of 540's
precedence trap — and the folders a populated skeleton holds. The simulation
block carries `installed`, `QueryAccess` and `CreateAgent`, and only
`godlike-flag` installs it; the launch cases carry `wire` and the `script`
their sink answers from instead, and install no stub. The avatar block
carries `installed` and the `rows` the pin's `GetAppearance` converts, and
the first launch case installs it. The GridUser record's `null: true` is the one Q36b
marker that survives, on the two cases whose fetch answers nothing: 502 and 511
both open with `guinfo is not null`, so a null record skips the
duplicate-presence branch whole and the home lookup fabricates the empty record
at 592–598, and the recording is the only place that route is compared against
the pin rather than against Ferroan's own unit test.

The destination decision is recorded beside the admissions, in
`flow/destination.json`, because no `Login` reply carries it: Q36c recorded it
while the launch sat past that row's boundary at 628, and Q36d moved the
boundary to the launch's answer at 654 while the reply stayed P1.13f's.
The tool drives the pin's own private `FindDestination` by reflection
(`BindingFlags.NonPublic | Instance`) over fifteen start locations — the home,
`last` and `uri:` forms with their found, unfound and fallback walks, the
position clamp at the region's edges, the `@`-bearing name and the
fallback-versus-online order with `AllowLoginFallbackToAnyRegion` on and off —
building the account, the record, the home and the start the way the admission
would, and recording the destination, `where`, position, lookAt and flags the
method answered beside the call sequence it made. The reflection drive departs
from the way the pin calls it and `docs/found/Q36c.md` records it. One admission
case, `godlike-flag`, runs past the boundary on purpose: it installs the
simulation service so the launch reaches `CreateAgent`, whose `flags` argument
is the only reading of the `Godlike` join (627–628) short of re-implementing it.
`CreateAgent` answers false, the launch fails and the reply is the
launch-failure `LLFailedLoginResponse` P1.13d owns, so that case is the one
admission whose reply carries no static name and the one the admission
comparison skips; Q36d compares its whole launch in
`the_godlike_launch_matches_the_recording` — the reply, the call sequence, the
two call sites' gzip and keep-alive shapes and the joined flags off the
`CreateAgent` line.

The launch wire is recorded in `flow/launch.json` (Q36d), because the wire the
connector speaks is the behaviour the row names: the three cases install the
pin's real `SimulationServiceConnector` as the local simulation service
(275, 982–983) instead of the `ISimulationService` stub and point the home and
fallback region rows at the case's loopback sink, which answers each request
from the case's `script` — status, content type and body — and a 500 past the
script. `Login` is driven to the launch-failure path at 645–651 on purpose:
everything past 654 is the reply's row (P1.13f). Each captured exchange
records the method, the masked target, the four headers the connector's shape
turns on (`Content-Type`, `X-Content-Encoding`, `Keep-Alive`, `Connection`),
the body — gunzipped when the send compressed it and folded over the three
members nothing outside fixes, the random circuit code (990), the random caps
path (`CapsUtil.cs` 53–57) and the random session (367), each to its shape
marker (the two UUID members fold their canonical `8-4-4-4-12` runs, so a
compound value's separators survive and a value that is not UUID-shaped
keeps its own text and fails the comparison) — and the body's byte count,
recorded only where the body carries no random member: their digit counts
leak into every raw length and the fold replaces the values but not the
bytes, so consecutive generations carried three different byte counts on the
create posts while the access questions' 414 never moved, and the create
posts answer null. The failed reply's three
members (`m_key`, `m_value` and `m_login`, 47–49) are read off the object the
pin answered by reflection. The cases: `launch-failure-wire`, the create's
member failure is the attempt's and the reply carries its reason, with the
avatar stub's rows converted by the pin's real `GetAppearance` and riding the
packed circuit; `launch-retry-order`, the bare-`false` answer earning the
uncompressed retry, its member failure walking the loop to the fallback region
at the `ViaRegionID` join and the reply carrying the empty text the 165
`Message` ternary answers for a canonical map with no `Message` member; and
`launch-uri-position-wire`, the `uri:` start-location's parsed coordinates —
`0.00001` and `100000000000000000000`, past the fixed band in opposite
directions — riding the question's `position` and the create's `start_pos` at
the raw float rule's spelling, `<1E-05, 1E+20, 30>` in both members and the
access question's 413-byte count with them. The
pin also sends `opensim-request-id` (WebUtil.cs 649) and the recording does
not carry it: Ferroan omits it and `docs/found/Q36d.md` names the departure.

The god-kill's `grid_instant_message` and the `MessageUrl` welcome download are
real HTTP sends, so both land on a loopback listener the tool runs and the
request the pin wrote is recorded from the wire. `fixtures/login/flow/manifest.txt`
names every member the recording fixes rather than captures: the body's
`timestamp`, the session id `UUID.Random()` makes at 367, a loopback port, this
tool's own assembly path, a welcome message over 256 characters, and the member
order inside a captured body; the launch paragraph names the recording's own
folds beside them — the three random members' markers, the create posts' null
byte counts and the omitted `opensim-request-id`.

The POSTs are recorded twice, and the second recording is the one that fixes the
writer's escaping. `flow/god-kill-request.xml` is a rendering: the tool parses
the body and re-emits it with its members in ordinal order, and a parsed value
read through `InnerText` decodes a character reference back to the character it
names, so that file cannot tell `&#xD;` from a carriage return. `flow/god-kill.json`
is the same POSTs as the writer emitted them, folded over the bytes and not over
a document, one row per `grid_instant_message` with the key the pin read, the
body's identifiers checked against the recorders' answers, the posted byte count,
the folded body's count and digest, the body itself and the request head's
`Content-Type`. The header is recorded rather than read because the writer that
sets it is `XmlRpcRequest.Send` inside the pinned `Library/xmlrpc.dll`, a binary
and not source in the tree: the listener receives the bare media type and no
charset, and the Rust side compares that with the header its own send writes. The
recording's `live-session-message-key-controls` case is the measurement behind the rule this
tool's wire layer already recorded for the response serializer: the pin posts the
carriage return, the line feed and the tab raw, spells the vertical tab, the form
feed and the NUL `&#xB;`, `&#xC;` and `&#x0;`, and leaves the DEL and the no-break
space raw. That case's `[Messaging] MessageKey` is installed on the loaded config
source through `IniConfig.Set` and recorded as `config_memory` beside the ini
text, because the ini format is line-based and Nini-core 0.9.2.16 was measured to
keep a raw carriage return and tab inside a value while refusing a line feed: a
quoted value throws `IniException: Expected closing quote`, a backslash and an
`n` stay two characters, a leading line feed breaks the assignment, and a
trailing carriage return is trimmed.

The mode never starts a server or a region, and `verify` fails on a stray file
in the directory: a fixture the Rust side reads and nothing regenerates would be
compared against nothing.
