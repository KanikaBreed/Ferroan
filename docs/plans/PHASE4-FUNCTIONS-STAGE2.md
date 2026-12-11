# Phase 4 functions, stage 2

Planning only. This file splits the 21 stage-2 placeholders that were still blocked into day-sized rows: P4.S4 through P4.S12, P4.S14 through P4.S23, P4.S26 and P4.S27 (queue Q298 to Q306, Q308 to Q317, Q320 and Q321). The new rows are P4.G4.1 through P4.G27.11, queue Q440 to Q567. The maintainer approved drafting this plan on 9 December 2026 (Q431). The rows themselves go to the maintainer for approval in the PR that adds this file. Section 24's questions 1 to 6 were answered by the maintainer on 9 December 2026 (Q435); each answer is recorded under its question, and the rows the answers added — P4.36 (Q568), P5.80 (Q569), P5.81 (Q570), P2.13 (Q571), P5.82 (Q572) and P3.86 to P3.88 (Q573 to Q575) — are named where the questions pointed at them.

The pin is Pin10, `7dbaf74dd6d4c520d31875b7e37a31fade29323a` ([REFERENCES.md](../REFERENCES.md)). [D124](../DECISIONS.md) is settled: Phlox is the reference for script results, the queue, the sleeps and the `iw*` functions. A YEngine difference is recorded and is not the pass rule. The pure-function plan ([PHASE4-FUNCTIONS-PURE.md](PHASE4-FUNCTIONS-PURE.md)) and the communication plan ([PHASE4-FUNCTIONS-COMMS.md](PHASE4-FUNCTIONS-COMMS.md)) were written at `c401bceecd`. `ISystemAPI.cs` and `LSLSystemAPI.cs` are byte for byte the same at that revision and at Pin10, so their line numbers still hold.

Every method on `ISystemAPI.cs` that those two plans do not take is in exactly one row below, or on the stage-1 row its group names. The placeholders gave counts and examples, not lists. This plan's lists are the partition. Each name went to the group its dependencies put it in, so a group's count here can differ from its placeholder's. An id is a label. Each row is about a day. A row that overruns a day is split before the next id starts.

## How the tables were made

The tables are generated from the pin's sources, not typed. The scan read the declarations in `Source/InWorldz.Phlox/Glue/ISystemAPI.cs`, each overload in order, and matched each one to its body in `Source/Phlox.ScriptEngine/LSLSystemAPI.cs` by parameter types. It took the shim lane from the `Shim_` function that calls the method in `Source/InWorldz.Phlox/Glue/SyscallShim.cs` (`RunAsync`, `Defer`, or neither), the YEngine declaration from `Source/OpenSim.Region.ScriptEngine.Shared/Api/LSL_Api.cs` and `OSSL_Api.cs`, the gate from the body's `OsslCheck` call and the shipped `Allow_` line in `Source/OpenSim.Server.RegionServer/AppData/config-include/osslDefaultEnable.ini`, and the region modules from each `RequestModuleInterface<...>` in the body and in the helpers it calls, two calls deep. The pin tests are the files in `Tests/InWorldz.Phlox.Tests` that name a row's functions. The scan checked the partition: 771 methods, each in one row, none missing. It is a planning aid and is not committed. A row re-reads its own lines when it starts.

The columns:

- **Function.** An overloaded name shows its parameter types.
- **`ISystemAPI.cs`.** The declaration line.
- **Phlox body.** The body's first and last line in `LSLSystemAPI.cs`.
- **Shim.** `inline`, `RunAsync` or `Defer`, from `SyscallShim.cs`. `RunAsync` always enters a syscall context. `Defer` enters one when the service-call lane is on (section 1 of the communication plan).
- **YEngine.** `L` is a line in `LSL_Api.cs`, `O` a line in `OSSL_Api.cs`. A dash means YEngine does not declare the name, so only the Phlox recording exists.
- **Gate, shipped `Allow_`.** For `os*`: the threat level, the key when it is not the function's own name, and the shipped line, with its line number in `osslDefaultEnable.ini`. "Estate form" is an `${OSSL|...}` expansion. "Master switch only" is `OsslCheck()` with no arguments. "No `OsslCheck`" means neither the body nor a helper two calls down calls the gate, so the call is ungated at the pin. "Through `X`" means the check is in the helper or overload `X`. For `ll*` and `iw*` the column is a dash.

## Counts

| Group | Placeholder | Methods | On stage-1 rows | Rows | Queue |
| --- | --- | --- | --- | --- | --- |
| Linkset data | P4.S4 (Q298) | 13 | 0 | 3 | Q440–Q442 |
| XML-RPC and experience | P4.S5 (Q299) | 21 | 0 | 4 | Q443–Q446 |
| Inventory, give, rez and transfer | P4.S6 (Q300) | 27 | 0 | 6 | Q447–Q452 |
| Land, estate, region and environment | P4.S7 (Q301) | 61 | 2 | 11 | Q453–Q463 |
| Physics-backed | P4.S8 (Q302) | 65 | 0 | 11 | Q464–Q474 |
| Avatars, animation, camera, permissions and money | P4.S9 (Q303) | 70 | 2 | 12 | Q475–Q486 |
| Sound and media | P4.S10 (Q304) | 38 | 0 | 6 | Q487–Q492 |
| Sensors and detect | P4.S11 (Q305) | 21 | 3 | 2 | Q493–Q494 |
| Object, prim and script control | P4.S12 (Q306) | 104 | 8 | 16 | Q495–Q510 |
| `os` avatars, teleport, attach and groups | P4.S14 (Q308) | 39 | 0 | 6 | Q511–Q516 |
| `os` land, estate, region, sun and terrain | P4.S15 (Q309) | 34 | 0 | 5 | Q517–Q521 |
| `os` drawing | P4.S16 (Q310) | 31 | 0 | 4 | Q522–Q525 |
| `os` NPC | P4.S17 (Q311) | 26 | 0 | 4 | Q526–Q529 |
| `os` physics, wind and health | P4.S18 (Q312) | 22 | 0 | 5 | Q530–Q534 |
| Remaining inventory names | P4.S19 (Q313) | 16 | 0 | 3 | Q535–Q537 |
| `os` sound | P4.S20 (Q314) | 13 | 0 | 2 | Q538–Q539 |
| `os` object, prim, sit, particles and script engine | P4.S21 (Q315) | 36 | 0 | 4 | Q540–Q543 |
| `os` grid and simulator queries | P4.S22 (Q316) | 11 | 0 | 2 | Q544–Q545 |
| `os` time and creation stamps | P4.S23 (Q317) | 8 | 0 | 2 | Q546–Q547 |
| `bot` | P4.S26 (Q320) | 58 | 0 | 9 | Q548–Q556 |
| The remaining `iw*` names | P4.S27 (Q321) | 57 | 0 | 11 | Q557–Q567 |
| Total | 21 placeholders | 771 | 15 | 128 | Q440–Q567 |

`ll` 420, `os` 236, `bot` 58 and `iw` 57: 771. Of the 551 `ll` methods on `ISystemAPI.cs`, the pure-function plan and the communication plan take 131. Of the 291 `os` methods they take 55, and of the 85 `iw` methods 28. Fifteen methods stay on stage-1 rows and get no new row: `llGetRegionFPS` and `llGetRegionTimeDilation` (P4.17), `llRequestPermissions` and `llGetPermissions` (P4.12), `llSensor`, `llSensorRepeat` and `llSensorRemove` (P4.8), `llSleep` (P4.3), `llGetFreeMemory`, `llGetUsedMemory`, `llSetMemoryLimit` and `llGetMemoryLimit` (P4.4), `llSetTimerEvent` (P4.6), `llMinEventDelay` (P4.10) and `llResetScript` (P4.11). 128 rows hold the other 756. P4.G12.7b, P4.G12.7c and P4.G12.7d add rules to the functions on P4.G12.7a and hold no method of their own. P4.G26.0 routes the `bot` table and binds no body.

`ISystemAPI.cs` 929 is a comment that names `llResetAnimationOverride`. A text search for `ll` followed by a capital letter finds that comment and misses `llsRGB2Linear` (1086). The two cancel, and the search also gives 551.

## 1. How a row is proven

Section 1 of the pure-function plan and of the communication plan applies to every row here: the compare rules, what the script sees on a throw, where a sleep is stored, and the gate texts. This section adds what is new.

**The oracle.** P4.19 built `tools/script-oracle` on the pin's `SchedulerHarness`: a real Phlox engine on a Tranquillity test scene, with `DoWork` pumped by hand. Each row adds its own recording set. Q432 (in progress) changes the tool so that a set is its own file, found by the tool rather than listed, with its own digest. A row therefore adds files and edits no shared list. The cases under "Oracle" are what the harness runs. Expected values are the recording, not numbers copied from the cited lines. Ordinary CI does not start Tranquillity.

**The scene in the harness.** A row whose table names region modules registers the pin's class for each one in the harness scene, from the path the table gives. Where the body tests for a module and returns early without it, the row records that case too. Ferroan's answer with no module is that case until a Phase 5 row supplies the module.

**Physics values.** A position, velocity or force that comes from a body compares within the tolerance of the Phase 3 row the call depends on. An integer, a flag, a key or an error text compares exactly.

**The gate.** An `os*` row records the shipped `[OSSL]` first. A call whose shipped line is `false` records the refusal (`{function} disabled in region configuration`), and a second run sets the line true for the body. An estate-form line records an owner the flags accept and one they refuse. P4.16 (done) is Ferroan's gate. Q418 (P4.16a, in review) routes `os*` and `iw*` names from LSL to the `ossl` and `iw` tables. An `os*` or `iw*` row waits on Q418.

**Lanes and sleeps.** A row with a `RunAsync` or `Defer` method waits on the service-call lane (P4.21) and its recording (P4.19n). Sleep durations are the P4.19o recording. Implementing them is P4.23, and these rows do not wait on P4.23, as in the earlier plans.

**Bounds.** A row that adds a bound on outside input (a list length, a string, a count, a queue) adds its [LIMITS.md](../LIMITS.md) id, the way P4.18 did.

**Live.** The "Live" line is a `ferroan-bot` scenario in the live harness ([D15](../DECISIONS.md)). The same stored scene and script run on a Pin10 C# region and on the Ferroan region. The bot records the packets or the chat the line names, and the fields compare. Ferrobot joins only where a second viewer adds something ([D17](../DECISIONS.md)). A row whose line says none closes on the oracle. A live result is recorded as pending until a run has produced it. Firestorm by hand is for the phase gate.

## 2. What the rows wait on in Ferroan

Every row waits on P4.1c (Q232), P4.19 (Q256) and the registration refactor Q432. Q432 exists because each function row used to edit the same shared files (`executor.rs`, `executor.cpp`, `ferroan_executor.h`, `events.rs`, `chat.rs`, the oracle's `Program.cs` and its digest), and every merge sent the other open rows back for a merge round. A row in this plan edits no shared listing on the two sides Q432 and Q432b generated — the binding file the registration is generated from and the recording set Q432 discovers — while its function body still goes into the `mod` declaration and the `pub(crate) use` list of `crates/ferroan-scripting/src/functions/mod.rs`, the one shared file a row edits; the recipes those two write into [PHASE4-SCRIPTING.md](PHASE4-SCRIPTING.md) name it. Question 6 asks whether that wait is right.

| Area | Rows | Used by |
| --- | --- | --- |
| Script host, stage 1 | P4.3, P4.4, P4.5, P4.7, P4.8, P4.9, P4.11, P4.12, P4.17, P4.20, P4.21, P4.19n, P4.1e | Detect, sensors, controls, permissions, script control, the service lane |
| OSSL | P4.16 (done), Q418 (P4.16a, in review), P4.G26.0 | Every `os*`, `iw*` and `bot*` row |
| Ported modules | P4.30 (instant messages), P4.32 (outbound HTTP), P4.34d (regex) | Give, remote data, linkset patterns, bot IM |
| Scene, Phase 2 | P2.0e, P2.0i3, P2.3b2, P2.3c2, P2.3d, P2.4a1, P2.4a2, P2.4c, P2.5a, P2.5a3c2, P2.5c1, P2.6a, P2.6b, P2.8b1, P2.8b21, P2.8b22, P2.8c, P2.8d2, P2.8e, P2.9a, P2.11a, P2.0e4.w3 | Object, prim, inventory, avatar, parcel and ground reads |
| Physics, Phase 3 | P3.2e, P3.3g, P3.5, P3.6, P3.12, P3.13b, P3.14c, P3.17b, P3.19, P3.20b, P3.26, P3.40, P3.41, P3.42, P3.44, P3.45, P3.46, P3.47, P3.48, P3.49, P3.50, P3.67, P3.78, P3.79 | Physics-backed calls, sit, scale and pose |
| Region features, Phase 5 | P5.1c through P5.73a, by row below | Land, estates, groups, give, money, sound, media, linkset data, experiences, dynamic textures, bots |
| Services, Phase 1 | P1.8 (Q31), P1.11e (Q34e), P1.12 (Q35), P1.14 (Q37), P1.15 (Q38) | Friends, profiles, experiences, hypergrid URIs, money |

The region-features plan's rows are proposals until accepted; P5.80 to P5.82 are accepted and queued (Q569, Q570 and Q572), and the rest are not. A row that waits on an unqueued Phase 5 row is `BLOCKED` in [WORK_QUEUE.md](../../WORK_QUEUE.md) with the Phase 5 ids, and says which queue items it is `READY` after once those are queued. Four region modules had no row anywhere (question 1); health (question 2) and the three physics overrides (question 3) had none either. The maintainer answered questions 1 to 3 on 9 December 2026 (Q435, section 24): the new rows are P4.36 (Q568), P5.80 (Q569), P5.81 (Q570), P2.13 (Q571), P5.82 (Q572) and P3.86 to P3.88 (Q573 to Q575), and the rows below name them.

### Rows that can start once Q432 merges

Seventy rows wait only on queued items. The `ll` rows among them can start when Q432 merges and their own dependencies are done: P4.G6.1, P4.G6.2, P4.G6.4, P4.G6.6, P4.G7.5, P4.G7.7, P4.G7.8, P4.G8.1 through P4.G8.9, P4.G9.1 through P4.G9.3, P4.G9.5 through P4.G9.11, P4.G10.6, P4.G11.1, P4.G11.2 and P4.G12.1 through P4.G12.13. The `os*` and `iw*` rows among them also wait on Q418: P4.G14.1, P4.G14.4, P4.G14.5, P4.G16.1, P4.G16.2, P4.G18.2, P4.G19.1 through P4.G19.3, P4.G21.1 through P4.G21.3, P4.G22.1, P4.G23.1, P4.G23.2, P4.G26.0, P4.G27.1 through P4.G27.6, P4.G27.8, P4.G27.9 and P4.G27.11. Several of those wait on a stage-1 or Phase 3 row that is still `READY`, or on another row of this plan; [WORK_QUEUE.md](../../WORK_QUEUE.md) has each row's list.

## 3. Linkset data

P4.S4 (Q298) at the pin: 13 methods. Rows P4.G4.1 to P4.G4.3, queue Q440 to Q442.

The bodies keep the data on the object group (`ParentGroup.LinksetData`, `Source/OpenSim.Region.Framework/Scenes/LinksetData.cs`) and post `linkset_data` to the scripts in the linkset through `PostLinksetData`. They call no region module. The store, the byte account, the password and the merge are Phase 5: P5.48 (write, read, password, byte account), P5.49 (find, list, delete, reset) and P5.50 (merge and the SQLite prim column). These rows are the script bodies over that store. The `linkset_data` event goes on the queue P4.2 already has. No row in this group is viewer-visible. A stored value surviving a save and a reopen is P5.50's live check, not these rows'.

### P4.G4.1 Write, read, count and reset

Queue Q440. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.48 (not queued) and P5.49 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llLinksetDataAvailable` | 981 | 17112–17117 | inline | L 21333 | — |
| `llLinksetDataCountKeys` | 982 | 17119–17124 | inline | L 21345 | — |
| `llLinksetDataRead` | 983 | 17126–17131 | inline | L 21394 | — |
| `llLinksetDataWrite` | 985 | 17156–17183 | inline | L 21411 | — |
| `llLinksetDataReset` | 989 | 17244–17255 | inline | L 21306 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CrossEngineEventsTests.cs`.

The unprotected write and read, the free-byte count, the key count and the reset. A write of an empty value is a delete. Each change posts `linkset_data` with the action, the name and the value. Oracle: write, overwrite, read of a missing key, the empty name, the empty value, a write past the byte quota, the counts after each step, and reset; the `linkset_data` events in order, in a second prim of the same linkset.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G4.2 Protected entries and delete

Queue Q441. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.48 (not queued), P5.49 (not queued) and P4.G4.1 (Q440).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llLinksetDataReadProtected` | 984 | 17133–17138 | inline | L 21399 | — |
| `llLinksetDataWriteProtected` | 986 | 17185–17212 | inline | L 21416 | — |
| `llLinksetDataDelete` | 987 | 17214–17227 | inline | L 21470 | — |
| `llLinksetDataDeleteProtected` | 988 | 17229–17242 | inline | L 21515 | — |

No test in `Tests/InWorldz.Phlox.Tests` names these functions.

The protected write, read and delete, and the plain delete. Oracle: a protected key read with the right password, the wrong one and none; an unprotected write over a protected key; delete of a missing key; the events each call posts.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G4.3 Find, list and delete found

Queue Q442. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.49 (not queued), P4.34d (Q325) and P4.G4.1 (Q440).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llLinksetDataDeleteFound` | 990 | 17257–17269 | inline | L 21475 | — |
| `llLinksetDataCountFound` | 991 | 17271–17276 | inline | L 21357 | — |
| `llLinksetDataListKeys` | 992 | 17278–17284 | inline | L 21382 | — |
| `llLinksetDataFindKeys` | 993 | 17286–17292 | inline | L 21370 | — |

No test in `Tests/InWorldz.Phlox.Tests` names these functions.

The pattern calls. The pattern is a .NET `Regex` with `RegexOptions.CultureInvariant` (`LinksetData.cs` 208), so the rows use the engine in [D131](../DECISIONS.md) (P4.34 through P4.34f). Oracle: list with a start and a count past the end, find with an anchored pattern, a pattern that does not compile, count found, and delete found with protected keys in the match.

Live: none. Nothing on this row reaches a viewer or another server.

## 4. XML-RPC and experience

P4.S5 (Q299) at the pin: 21 methods. Rows P4.G5.1 to P4.G5.4, queue Q443 to Q446.

The HTTP eight are P4.F3.8 through P4.F3.10. What remains is the remote-data channel and the experience calls. The remote-data bodies ask for `IXMLRPC` (`Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs`), and `llSendRemoteData` goes out through `IXmlRpcRouter` and the outbound HTTP module P4.32 already ported. The Ferroan row that ports `XMLRPCModule` is P4.36 (Q568), in Phase 4 beside P4.30 through P4.33 (question 1, answered 9 December 2026). The experience calls reach the experience service through `PhloxExperienceAdapter` (`Source/Phlox.ScriptEngine/PhloxExperienceAdapter.cs`). Ferroan has the Robust side (P1.12, Q35). The region side is Phase 5: P5.51a (region experience connector), P5.52 (permission cache), P5.52a (revocation) and P5.53 (key-value from the region). Every experience call except `llGetExperienceErrorMessage` is `Defer`, so these rows also wait on the service-call lane (P4.21) and its recording (P4.19n).

### P4.G5.1 Remote-data channel

Queue Q443. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.32 (Q333) and the XML-RPC module row P4.36 (Q568).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llOpenRemoteDataChannel` | 294 | 15484–15510 | inline | L 8812 | — |
| `llSendRemoteData` | 295 | 15511–15534 | inline | L 8842 | — |
| `llRemoteDataReply` | 296 | 15535–15549 | inline | L 8858 | — |
| `llCloseRemoteDataChannel` | 297 | 15550–15564 | inline | L 8865 | — |
| `llRemoteDataSetRegion` | 810 | 10527–10530 | inline | L 11821 | — |

Region modules the bodies ask for, directly or through a helper: `IXMLRPC` (`Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs`), `IXmlRpcRouter` (`Source/OpenSim.Region.OptionalModules/Scripting/XmlRpcRouterModule/XmlRpcGridRouterModule.cs`, `Source/OpenSim.Region.OptionalModules/Scripting/XmlRpcRouterModule/XmlRpcRouterModule.cs`) and `IHttpRequestModule` (`Source/OpenSim.Region.CoreModules/Scripting/HttpRequest/HttpRequestModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DispatchIndexGuardTests.cs`, `EngineSwitchKeepsSharedResourcesTests.cs`, `MissingLlFunctionTests.cs`, `PhloxCrossEngineHttpResponseTests.cs`, `PhloxOutboundFilterTests.cs` and `ScriptCleanupTests.cs`.

Open, send, reply, close and set-region. The `remote_data` event and the channel key. Oracle: the harness scene registers the pin's `XMLRPCModule`; it opens a channel, posts an inbound request at the module, and records the event, the reply body and the close. A run with no module records the return value with the module absent.

Live: the bot is not involved; a `cargo xtask live run` scenario posts one XML-RPC request at the Ferroan region and at the C# region and compares the reply body.

### P4.G5.2 Experience permission and details

Queue Q444. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.12 (Q246), P4.21 (Q273), P4.19n (Q270), P1.12 (Q35), P5.51a (not queued), P5.52 (not queued) and P5.52a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetExperienceErrorMessage` | 1064 | 21114–21142 | inline | L 19170 | — |
| `llRequestExperiencePermissions` | 1097 | 21874–21928 | Defer | L 18919 | — |
| `llAgentInExperience` | 1098 | 22221–22242 | Defer | L 19089 | — |
| `llGetExperienceDetails` | 1099 | 22245–22289 | Defer | L 19120 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ExperienceBlockedByAvatarTests.cs`, `ExperienceDetailsOfTheScriptTests.cs`, `ExperienceGrantRestoreTests.cs`, `ExperienceStateAtRestartTests.cs`, `ExperienceStateReadTests.cs`, `ExperienceStateReadTimingTests.cs`, `ExperienceStateTests.cs`, `ExperienceWithdrawnTests.cs`, `KeyValueSlFormTests.cs`, `PendingPermissionRequestTests.cs`, `ScriptLogRateTests.cs` and `ServiceCallGoldenTests.cs`.

`llRequestExperiencePermissions` posts `experience_permissions` or `experience_permissions_denied`, and `ClearGrantClaim` replaces a saved grant. Details and the error-message table. Oracle: a script with no experience, an experience the service denies, one already granted, and a fresh request the owner answers; the error messages for every code.

Live: the bot is asked the experience question and answers it, on both servers; the `ScriptQuestion` fields compare.

### P4.G5.3 Key-value create, read and update

Queue Q445. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270), P5.51a (not queued) and P5.53 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llCreateKeyValue` | 1037 | 20575–20588 | Defer | L 19271 | — |
| `llReadKeyValue` | 1038 | 20591–20597 | Defer | L 19343 | — |
| `llUpdateKeyValue` (string, string, string) | 1039 | 20600–20601 | Defer | L 19376 | — |
| `llCreateKeyValueSL` | 1045 | 20712–20723 | Defer | — | — |
| `llReadKeyValueSL` | 1046 | 20725–20732 | Defer | — | — |
| `llUpdateKeyValueSL` | 1047 | 20734–20745 | Defer | — | — |
| `llUpdateKeyValue` (string, string, int, string) | 1090 | 20609–20628 | Defer | L 19376 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BuiltinOverloadTests.cs`, `DataserverToPrimTests.cs`, `KeyValueSlFormTests.cs` and `ServiceCallGoldenTests.cs`.

Six methods, including both update forms and the SL-shaped variants. Each answer is a `dataserver` event with `1,value` or `0,code`. Oracle: create, a create of an existing key, read of a missing key, update with and without the check, a value over the quota, a bad key, and a run with no experience service (`XP_ERROR_STORE_DISABLED`).

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G5.4 Key-value delete, count, keys, size and clear

Queue Q446. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270), P5.51a (not queued), P5.53 (not queued) and P4.G5.3 (Q445).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llDeleteKeyValue` | 1040 | 20634–20642 | Defer | L 19308 | — |
| `llKeyCountKeyValue` | 1041 | 20645–20646 | Defer | L 19416 | — |
| `llKeysKeyValue` | 1042 | 20658–20676 | Defer | L 19446 | — |
| `llDataSizeKeyValue` | 1043 | 20679–20681 | Defer | L 19479 | — |
| `llClearKeyValue` | 1044 | 20683–20705 | Defer | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `KeyValueSlFormTests.cs` and `ServiceCallGoldenTests.cs`.

Oracle: delete of a present and a missing key, the count and the key list with a start and a count past the end, the data size after writes, and clear.

Live: none. Nothing on this row reaches a viewer or another server.

## 5. Inventory, give, rez and transfer

P4.S6 (Q300) at the pin: 27 methods. Rows P4.G6.1 to P4.G6.6, queue Q447 to Q452.

The notecard reads are P4.F3.11 and P4.F3.12. The task inventory the getters read is already on the part (P2.4a2, Q54). Give needs Phase 5's inventory transfer (P5.32 one item, P5.33 a folder, P5.35 a recipient not in the region) and the instant-message sender P4.30. Rez needs P2.8e (rez from inventory, Q73). Derez needs P2.8d (Q212, Q213). The `RunAsync` and `Defer` calls in this group also wait on P4.21 and P4.19n.

### P4.G6.1 Inventory getters

Queue Q447. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P2.4a2 (Q54).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetInventoryNumber` | 185 | 5364–5372 | inline | L 5223 | — |
| `llGetInventoryName` | 186 | 5373–5377 | inline | L 5238 | — |
| `llGetInventoryKey` | 214 | 5446–5460 | inline | L 6150 | — |
| `llGetInventoryPermMask` | 329 | 5495–5516 | inline | L 13624 | — |
| `llGetInventoryCreator` | 331 | 5461–5471 | inline | L 13691 | — |
| `llGetInventoryType` | 341 | 5431–5438 | inline | L 14359 | — |
| `llGetInventoryDesc` | 936 | 5472–5480 | inline | L 14347 | — |
| `llGetInventoryAcquireTime` | 937 | 5481–5494 | inline | L 13704 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ContentProtectionTests.cs`, `ErrorPauseTests.cs`, `HalcyonChecksTests.cs`, `LinkInventoryOrderTests.cs` and `TextureKeyPrivacyTests.cs`.

Number, name, type, key, creator, permission mask, description and acquire time, by type and index. Oracle: a prim with items of several types, an index past the end, `INVENTORY_ALL`, the key of an item the owner cannot copy, and each mask.

Live: a stored prim from the store-handoff scene runs the script at region start on both servers and the bot records the chat.

### P4.G6.2 Inventory edits and the inventory data request

Queue Q448. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.4a2 (Q54) and P2.9a (Q74).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llRemoveInventory` | 190 | 5673–5690 | inline | L 5336 | — |
| `llRequestInventoryData` | 195 | 5880–5953 | inline | L 5527 | — |
| `llAllowInventoryDrop` | 215 | 5692–5699 | inline | L 6166 | — |
| `llSetInventoryPermMask` | 330 | 5525–5556 | inline | L 13642 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CrossEngineScriptControlTests.cs`, `GiveListAllOrNoneTests.cs`, `InventoryLockReentryTests.cs`, `LinkInventoryOrderTests.cs`, `NotecardReadRulesTests.cs` and `SmallCorrectnessTests.cs`.

Remove, set permission mask, allow drop, and `llRequestInventoryData`. Oracle: remove of the running script, of another item and of a missing name; the mask on each slot; the `dataserver` answer for a landmark and for a non-landmark.

Live: the removed item is gone after a save and a reopen, on both servers.

### P4.G6.3 Give inventory

Queue Q449. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270), P4.30 (Q331), P5.32 (not queued), P5.33 (not queued) and P5.35 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGiveInventory` | 189 | 5575–5611 | RunAsync | L 5270 | — |
| `llGiveInventoryList` | 272 | 5612–5641 | RunAsync | L 8385 | — |
| `llGiveAgentInventory` (string, string, list, list) | 815 | 10560–10606 | Defer | — | — |
| `llGiveAgentInventory` (string, string) | 1079 | 21469–21475 | Defer | — | — |

Region modules the bodies ask for, directly or through a helper: `IMessageTransferModule` (`Source/OpenSim.Region.CoreModules/Avatar/InstantMessage/HGMessageTransferModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/InstantMessage/MessageTransferModule.cs`) and `IMuteListService` (`Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/MuteList/LocalMuteListServiceConnector.cs`, `Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/MuteList/RemoteMuteListServiceConnector.cs`, `Source/OpenSim.Services.Connectors/MuteList/MuteListServicesConnector.cs`, `Source/OpenSim.Services.MuteListService/MuteListService.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ErrorPauseTests.cs`, `GiveDelaysAndNoticesTests.cs`, `GiveListAllOrNoneTests.cs`, `GiveToAbsentAvatarTests.cs`, `MissingLlFunctionTests.cs`, `MuteListGiveTests.cs`, `ScriptLogRateTests.cs`, `ServiceCallGoldenTests.cs` and `SyscallSleepRaceTests.cs`.

`llGiveInventory`, `llGiveInventoryList` and both `llGiveAgentInventory` forms. Oracle: a give to a prim, to an avatar in the region, to one outside it, to a muted owner, a no-copy item, and a list give where one item fails. The sleeps are the P4.19o recording.

Live: the bot receives the inventory offer on both servers and the `ImprovedInstantMessage` fields compare.

### P4.G6.4 Rez

Queue Q450. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270), P2.8e (Q73) and P4.1e (Q235).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llRezObject` | 143 | 6403–6404 | RunAsync | L 3514 | — |
| `llGodLikeRezObject` | 174 | 6557 | inline | L 18004 | — |
| `llRezAtRoot` | 326 | 6406–6407 | RunAsync | L 3441 | — |
| `llRezObjectWithParams` | 1069 | 21262–21268 | RunAsync | L 3519 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AsyncReturnGuardTests.cs`, `BlockedOwnerRezTests.cs`, `CrossEngineEventsTests.cs`, `ErrorPauseTests.cs`, `HalcyonChecksTests.cs`, `RezObjectWithParamsKeyTests.cs`, `SilentWrongResultTests.cs`, `SyscallSleepRaceTests.cs` and `UpstreamPortedStubTests.cs`.

`llRezObject`, `llRezAtRoot`, `llRezObjectWithParams` and `llGodLikeRezObject`. The `object_rez` event, the start parameter the new object's scripts read, and the distance limit. Oracle: a rez inside and outside the range, a missing item, a no-copy item, and the parameter list of `llRezObjectWithParams`.

Live: the bot sees the rezzed object's update on both servers.

### P4.G6.5 Derez and transfer ownership

Queue Q451. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.8d2 (Q213), P4.21 (Q273), P4.19n (Q270) and P5.32 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llTransferOwnership` (string, int, list) | 816 | 10615–10652 | Defer | — | — |
| `llDerezObject` (string) | 944 | 6576–6587 | inline | L 21580 | — |
| `llDerezObject` (string, int) | 1091 | 21622–21647 | inline | L 21580 | — |
| `llTransferOwnership` (string) | 1092 | 21668–21706 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IInventoryAccessModule` (`Source/OpenSim.Region.CoreModules/Framework/InventoryAccess/HGInventoryAccessModule.cs`, `Source/OpenSim.Region.CoreModules/Framework/InventoryAccess/InventoryAccessModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BuiltinOverloadTests.cs`, `MissingLlFunctionTests.cs` and `ScriptLogRateTests.cs`.

Both `llDerezObject` forms and both `llTransferOwnership` forms. Oracle: derez of the script's own object, of another object the owner owns, and of one it does not; a transfer to an avatar present and absent.

Live: the derezzed object leaves the bot's view on both servers.

### P4.G6.6 Remote script load

Queue Q452. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.4a2 (Q54), P2.9a (Q74) and P4.1e (Q235).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetRemoteScriptAccessPin` | 292 | 2961–2964 | inline | L 8771 | — |
| `llRemoteLoadScriptPin` | 293 | 2965–2968 | inline | L 8776 | — |
| `llRemoteLoadScript` | 809 | 10520–10524 | inline | L 8765 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DispatchIndexGuardTests.cs`, `ErrorPauseTests.cs`, `MissingLlFunctionTests.cs` and `RemoteLoadPinTests.cs`.

`llSetRemoteScriptAccessPin`, `llRemoteLoadScriptPin` and `llRemoteLoadScript`. Oracle: a matching pin, a wrong pin, a target owned by someone else, the running flag and the start parameter, and the deprecated call's shout.

Live: none. Nothing on this row reaches a viewer or another server.

## 6. Land, estate, region and environment

P4.S7 (Q301) at the pin: 61 methods. Rows P4.G7.1 to P4.G7.11, queue Q453 to Q463. Of these, 2 stay on the stage-1 rows in the first table below.

Parcels are loaded already (P2.6a, P2.6b). Ban and pass lists, eject, return, land buy and estate access are Phase 5 (P5.4, P5.4c, P5.8, P5.9, P5.10, P5.14 through P5.16b). Ground height and water come from the frame and the region settings P2.0e and P2.4c already load. Terrain edits are P5.18k. The sun, the moon, the day cycle and the environment calls ask for `IEnvironmentModule` (`Source/OpenSim.Region.CoreModules/World/LightShare/EnvironmentModule.cs`), and wind asks for `IWindModule` (`Source/OpenSim.Region.CoreModules/World/Wind/WindModule.cs`). Ferroan writes environment settings (P2.0e4.w3, Q226); the module rows are P5.80 (Q569) and P5.81 (Q570) in the region-features plan (question 1, answered 9 December 2026). `llGetRegionFPS` and `llGetRegionTimeDilation` are P4.17.

| Stage-1 function | Row | `ISystemAPI.cs` | Phlox body |
| --- | --- | --- | --- |
| `llGetRegionTimeDilation` | P4.17 | 268 | 1852 |
| `llGetRegionFPS` | P4.17 | 269 | 1853 |

### P4.G7.1 Parcel getters

Queue Q453. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.6a (Q60), P2.6b (Q61), P5.12c (not queued) and P5.12f (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llOverMyLand` | 255 | 10687–10707 | inline | L 7615 | — |
| `llGetLandOwnerAt` | 256 | 10680–10685 | inline | L 7642 | — |
| `llSameGroup` | 259 | 4269–4286 | inline | L 7668 | — |
| `llGetParcelFlags` | 357 | 10709–10716 | inline | L 14872 | — |
| `llGetParcelPrimOwners` | 364 | 10777–10798 | inline | L 15396 | — |
| `llGetParcelPrimCount` | 365 | 10718–10741 | inline | L 15355 | — |
| `llGetParcelMaxPrims` | 366 | 10743–10750 | inline | L 15424 | — |
| `llGetParcelDetails` | 367 | 10752 | inline | L 15438 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentInfoQueryTests.cs` and `TouchRoutingTests.cs`.

Details, flags, max prims, prim count, prim owners, land owner at a point, over my land and same group. Oracle: a two-parcel region, a point on each, a point off the region, each `PARCEL_DETAILS_*` code, and the counts with objects from two owners.

Live: a parcel-reading script in the store-handoff scene says its answers at region start on both servers.

### P4.G7.2 Ban and pass lists

Queue Q454. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.4 (not queued) and P5.4c (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llAddToLandPassList` | 281 | 10800–10814 | inline | L 8594 | — |
| `llAddToLandBanList` | 350 | 10816–10830 | inline | L 14601 | — |
| `llRemoveFromLandPassList` | 351 | 10832–10843 | inline | L 14639 | — |
| `llRemoveFromLandBanList` | 352 | 10845–10856 | inline | L 14662 | — |
| `llResetLandBanList` | 361 | 10858–10865 | inline | L 15320 | — |
| `llResetLandPassList` | 362 | 10867–10874 | inline | L 15338 | — |

Region modules the bodies ask for, directly or through a helper: `IGroupsModule` (`Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/GroupsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `GroupLandPowersTests.cs`.

Add to and remove from each list, and the two resets. Oracle: an owner parcel, a parcel the owner does not own, a group parcel, an avatar already on the list, and each reset.

Live: the bot is refused entry after a ban, on both servers.

### P4.G7.3 Eject, estate access and parcel sale

Queue Q455. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270), P5.9 (not queued), P5.10 (not queued), P5.14 (not queued), P5.15 (not queued), P5.16a (not queued) and P5.16b (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llEjectFromLand` | 252 | 10881–10884 | RunAsync | L 7587 | — |
| `llManageEstateAccess` | 782 | 3702–3714 | RunAsync | L 17882 | — |
| `llSetParcelForSale` | 808 | 10466–10514 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IMessageTransferModule` (`Source/OpenSim.Region.CoreModules/Avatar/InstantMessage/HGMessageTransferModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/InstantMessage/MessageTransferModule.cs`), `IUserManagement` (`Source/OpenSim.Region.CoreModules/Framework/UserManagement/HGUserManagementModule.cs`, `Source/OpenSim.Region.CoreModules/Framework/UserManagement/UserManagementModule.cs`), `IGroupsModule` (`Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/GroupsModule.cs`), `IEstateModule` (`Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs`) and `IProfileModule` (`Source/OpenSim.Region.CoreModules/Avatar/Profile/BasicProfileModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/UserProfiles/UserProfileModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AsyncReturnGuardTests.cs`, `DispatchIndexGuardTests.cs`, `EstateAccessTests.cs`, `EstateChangeSpreadTests.cs`, `EstatePartnerGuardTests.cs`, `MissingLlFunctionTests.cs`, `SmallCorrectnessTests.cs` and `TeleportPowersTests.cs`.

`llEjectFromLand`, `llManageEstateAccess` and `llSetParcelForSale`. Oracle: each estate access action, a script owner who is not an estate manager, an eject of the parcel owner, and a sale with and without a buyer.

Live: the bot is ejected on both servers and lands at the same place.

### P4.G7.4 Return objects

Queue Q456. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P5.8 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llReturnObjectsByOwner` | 919 | 14737–14816 | inline | — | — |
| `llReturnObjectsByID` | 920 | 14818–14874 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IInventoryAccessModule` (`Source/OpenSim.Region.CoreModules/Framework/InventoryAccess/HGInventoryAccessModule.cs`, `Source/OpenSim.Region.CoreModules/Framework/InventoryAccess/InventoryAccessModule.cs`) and `IGroupsModule` (`Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/GroupsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `HalcyonChecksTests.cs`, `ReturnObjectsTests.cs` and `ScriptLogRateTests.cs`.

By id and by owner. Oracle: the scope flags, an object on another parcel, an object of the parcel owner, and the count returned.

Live: the returned objects leave the bot's view on both servers.

### P4.G7.5 Ground and water

Queue Q457. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.0e (Q14), P2.4c (Q56) and P2.11a (Q79).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGround` | 80 | 10130–10135 | inline | L 1588 | — |
| `llWater` | 192 | 10253–10256 | inline | L 5356 | — |
| `llEdgeOfWorld` | 244 | 17549–17575 | inline | L 7096 | — |
| `llGroundSlope` | 261 | 10185–10190 | inline | L 7747 | — |
| `llGroundNormal` | 262 | 10175–10179 | inline | L 7767 | — |
| `llGroundContour` | 263 | 10193–10197 | inline | L 7806 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BotProfileParamsTests.cs`, `PositionRotationForceTests.cs`, `SetRegionPosTests.cs` and `TerrainWindMediaBoxTests.cs`.

Ground height, contour, normal and slope at an offset, edge of world and water. The heights are the frame's samples. Oracle: offsets inside the region, past each edge, on a slope of the stored terrain, and the four `llEdgeOfWorld` directions with and without a neighbour.

Live: a script in the stored scene says the samples on both servers.

### P4.G7.6 Ground textures and terrain edits

Queue Q458. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.18a (not queued), P5.18d (not queued) and P5.18k (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llModifyLand` | 198 | 6717–6733 | inline | L 5735 | — |
| `llSetGroundTexture` | 1082 | 21510–21542 | inline | — | — |
| `llGetGroundTexture` | 1104 | 22328–22343 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `ITerrainModule` (`Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs`). No test in `Tests/InWorldz.Phlox.Tests` names these functions.

`llGetGroundTexture`, `llSetGroundTexture` and `llModifyLand`. Oracle: each texture slot, a set by an owner who may not change the estate, and each `llModifyLand` action and brush size on a parcel that allows terraform and one that does not.

Live: the bot receives the changed `LayerData` and region info on both servers.

### P4.G7.7 Region identity and flags

Queue Q459. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.4c (Q56), P2.6a (Q60) and P4.17 (Q254).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetRegionCorner` | 238 | 1854–1861 | inline | L 6745 | — |
| `llGetRegionName` | 267 | 1851 | inline | L 7856 | — |
| `llScriptDanger` | 287 | 11099–11115 | inline | L 8690 | — |
| `llGetSimulatorHostname` | 323 | 1882 | inline | L 13342 | — |
| `llGetRegionFlags` | 358 | 1867–1881 | inline | L 14877 | — |
| `llGetRegionAgentCount` | 375 | 1862 | inline | L 6734 | — |
| `llGetSimStats` | 940 | 16955–16969 | inline | L 13732 | — |

Region modules the bodies ask for, directly or through a helper: `IEstateModule` (`Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentInfoQueryTests.cs`, `RemainingStubTests.cs` and `SimulatorHostnameTests.cs`.

Name, flags, corner, agent count, simulator hostname, sim stats and script danger. Oracle: the harness region's values, each `REGION_FLAG_*` bit the region settings set, `llScriptDanger` on a no-script parcel and on a damage parcel, and each `llGetSimStats` code.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G7.8 Simulator data and environment strings

Queue Q460. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270) and P2.11a (Q79).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llRequestSimulatorData` | 333 | 16844–16904 | Defer | L 13767 | — |
| `llGetEnv` | 768 | 16912–16954 | inline | L 6750 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `GetEnvProductKeysTests.cs`, `ObjectRegionQueryTests.cs`, `RemainingStubTests.cs`, `ServiceCallGoldenTests.cs` and `SimulatorHostnameTests.cs`.

`llRequestSimulatorData` and `llGetEnv`. Oracle: each `DATA_SIM_*` code for this region, a neighbour and a missing name, and each `llGetEnv` key. The keys that name the engine or the version follow questions 4 and 5.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G7.9 Sun, moon and day

Queue Q461. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.0e4.w3 (Q226) and the environment module row P5.80 (Q569).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetTimeOfDay` | 119 | 1915–1919 | inline | L 2950 | — |
| `llGetSunDirection` | 216 | 10157–10168 | inline | L 18846 | — |
| `llGetRegionTimeOfDay` | 939 | 1921–1926 | inline | — | — |
| `llGetDayLength` | 996 | 19668–19673 | inline | L 18810 | — |
| `llGetDayOffset` | 997 | 19675–19680 | inline | L 18828 | — |
| `llGetRegionDayLength` | 998 | 19682–19687 | inline | L 18819 | — |
| `llGetRegionDayOffset` | 999 | 19689–19694 | inline | L 18837 | — |
| `llGetMoonDirection` | 1000 | 19696–19701 | inline | L 18865 | — |
| `llGetMoonRotation` | 1001 | 19703–19708 | inline | L 18901 | — |
| `llGetSunRotation` | 1002 | 19710–19715 | inline | L 18884 | — |
| `llGetRegionSunDirection` | 1003 | 19717–19723 | inline | L 18855 | — |
| `llGetRegionSunRotation` | 1004 | 19725–19731 | inline | L 18892 | — |
| `llGetRegionMoonDirection` | 1005 | 19733–19739 | inline | L 18874 | — |
| `llGetRegionMoonRotation` | 1006 | 19741–19747 | inline | L 18909 | — |
| `llGetRegionLightDir` | 1007 | 19749–19756 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IEnvironmentModule` (`Source/OpenSim.Region.CoreModules/World/LightShare/EnvironmentModule.cs`). No test in `Tests/InWorldz.Phlox.Tests` names these functions.

Fifteen getters over the day cycle. Oracle: the harness scene registers the pin's `EnvironmentModule` with a fixed day cycle and a fixed clock, and records each value at three times of day, for the region and for a parcel with its own environment.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G7.10 Get, set and replace the environment

Queue Q462. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.0e4.w3 (Q226), P4.G7.9 (Q461) and P5.80 (Q569).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetEnvironment` | 1054 | 20807–20895 | inline | — | — |
| `llSetEnvironment` | 1055 | 20897–20955 | inline | — | — |
| `llReplaceEnvironment` | 1056 | 20957–21001 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IEnvironmentModule` (`Source/OpenSim.Region.CoreModules/World/LightShare/EnvironmentModule.cs`). No test in `Tests/InWorldz.Phlox.Tests` names these functions.

`llGetEnvironment`, `llSetEnvironment` and `llReplaceEnvironment`. Oracle: a parcel the owner owns and one it does not, an asset that is not a setting, each track, and the return codes.

Live: the bot receives the environment update on both servers.

### P4.G7.11 Wind, cloud and agent environment

Queue Q463. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G7.10 (Q462), P5.80 (Q569) and P5.81 (Q570).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llCloud` | 81 | 10137–10141 | inline | L 1597 | — |
| `llWind` | 82 | 10143–10155 | inline | L 1602 | — |
| `llSetAgentEnvironment` | 1060 | 21057–21067 | inline | L 20304 | — |
| `llReplaceAgentEnvironment` | 1061 | 21069–21093 | inline | L 20331 | — |

Region modules the bodies ask for, directly or through a helper: `IWindModule` (`Source/OpenSim.Region.CoreModules/World/Wind/WindModule.cs`) and `IEventQueue` (`Source/OpenSim.Region.ClientStack.LindenCaps/EventQueue/EventQueueGetHandlers.cs`, `Source/OpenSim.Region.ClientStack.LindenCaps/EventQueue/EventQueueGetModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ScriptLogRateTests.cs`, `SilentWrongResultTests.cs`, `TerrainWindMediaBoxTests.cs` and `WindVolumeFunctionTests.cs`.

`llWind`, `llCloud`, `llSetAgentEnvironment` and `llReplaceAgentEnvironment`. The agent calls post on the event queue. Oracle: wind at three offsets with the pin's `WindModule` on a fixed seed, cloud at the same offsets, and the agent calls with and without the agent present.

Live: the bot receives the agent environment message on both servers.

## 7. Physics-backed

P4.S8 (Q302) at the pin: 65 methods. Rows P4.G8.1 to P4.G8.11, queue Q464 to Q474.

Phase 3 owns the bodies these calls drive: forces and impulses (P3.45, P3.46, on P3.3g), the physical toggle and resize (P3.40, P3.41), set position (P3.42), move-to-target, hover and ground repel (P3.47), look-at (P3.48), keyframed motion (P3.49), materials (P3.50), axis lock (P3.44), rays (P3.17b), vehicles (P3.19 onward) and attachment forces on the wearer (P3.26). Collision events reach a script through P4.20. Rows whose physics row is done can start now. The pathfinding calls run on the bot manager at the pin, which wraps the NPC module (section 15).

### P4.G8.1 Forces, impulses and torque

Queue Q464. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.3g (Q393), P3.45 (Q126), P3.46 (Q127) and P3.26 (Q174).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetForce` | 102 | 2266–2283 | inline | L 2824 | — |
| `llGetForce` | 103 | 2289–2293 | inline | L 2836 | — |
| `llApplyImpulse` | 110 | 2320–2334 | inline | L 2883 | — |
| `llApplyRotationalImpulse` | 111 | 2336–2345 | inline | L 2896 | — |
| `llSetTorque` | 112 | 2295–2307 | inline | L 2901 | — |
| `llGetTorque` | 113 | 2142 | inline | L 2906 | — |
| `llSetForceAndTorque` | 114 | 2309–2313 | inline | L 2912 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AntiAbuseSlowdownTests.cs`, `LocalForceFlagTests.cs`, `PhysicsStatusAndReadoutTests.cs` and `PositionRotationForceTests.cs`.

Impulse, rotational impulse, force and torque with the local flag, and their getters. Oracle: each call on a physical prim, on a non-physical prim, on an attachment, and the getters after a set. The pin's recording is the call and the force the backend received, not a trajectory.

Live: a physical box the script pushes reaches the same place on both servers within the Phase 3 tolerance.

### P4.G8.2 Velocity and mass readouts

Queue Q465. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.5 (Q118), P3.42 (Q123), P3.45 (Q126) and P3.12 (Q142).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetVel` | 115 | 2115–2122 | inline | L 2919 | — |
| `llGetAccel` | 117 | 2128–2133 | inline | L 2938 | — |
| `llGetOmega` | 118 | 2139 | inline | L 2944 | — |
| `llGetMass` | 148 | 2372–2379 | inline | L 4092 | — |
| `llGetEnergy` | 188 | 17493 | inline | L 5264 | — |
| `llGetCenterOfMass` | 222 | 2144–2148 | inline | L 6242 | — |
| `llGetObjectMass` | 335 | 2389–2399 | inline | L 13885 | — |
| `llSetAngularVelocity` | 769 | 2669–2673 | inline | L 2849 | — |
| `llSetVelocity` | 772 | 2675–2679 | inline | L 2844 | — |
| `llGetMassMKS` | 785 | 2381 | inline | L 4103 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `GiveToAbsentAvatarTests.cs`, `MassScopeTests.cs`, `PhysicsStatusAndReadoutTests.cs`, `SmallCorrectnessTests.cs` and `VehicleMassKeyframeTests.cs`.

Set velocity and angular velocity, and the velocity, omega, acceleration, mass, energy and centre-of-mass getters, including `llGetObjectMass` of an avatar. Oracle: a resting body, a body after a set, a linkset, and an avatar.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G8.3 Targets, buoyancy and hover

Queue Q466. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.47 (Q128), P3.6 (Q120) and P4.20 (Q272).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llTarget` | 104 | 11176–11182 | inline | L 2853 | — |
| `llTargetRemove` | 105 | 11184–11188 | inline | L 2858 | — |
| `llRotTarget` | 106 | 11190–11196 | inline | L 2863 | — |
| `llRotTargetRemove` | 107 | 11198–11202 | inline | L 2868 | — |
| `llMoveToTarget` | 108 | 2350–2361 | inline | L 2873 | — |
| `llStopMoveToTarget` | 109 | 2363–2367 | inline | L 2878 | — |
| `llSetBuoyancy` | 161 | 2400–2404 | inline | L 4539 | — |
| `llSetHoverHeight` | 162 | 2406–2413 | inline | L 4553 | — |
| `llStopHover` | 163 | 2415–2419 | inline | L 4564 | — |
| `llGroundRepel` | 271 | 2420–2429 | inline | L 8373 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `EngineSwitchKeepsSharedResourcesTests.cs`, `HoverWaterFlagTests.cs` and `PositionRotationForceTests.cs`.

Position and rotation targets with their `at_target` and `not_at_target` events, move-to-target, buoyancy, hover height, stop hover and ground repel. Oracle: a target reached and missed, a removed target, and each call on a physical and a non-physical prim.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G8.4 Look-at and target omega

Queue Q467. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.48 (Q129) and P2.5a (Q65).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llLookAt` | 144 | 11266–11300 | inline | L 4031 | — |
| `llStopLookAt` | 145 | 11302–11306 | inline | L 4072 | — |
| `llRotLookAt` | 166 | 11308–11327 | inline | L 4587 | — |
| `llTargetOmega` | 172 | 11204–11208 | inline | L 4704 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `PhysicsStatusAndReadoutTests.cs`, `PositionRotationForceTests.cs`, `PrimParamsOmegaClickSitShapeTests.cs` and `PrimParamsSurfaceMaterialTests.cs`.

Look-at, rotation look-at, stop, and `llTargetOmega`. A non-physical spin is the object update's angular velocity. Oracle: each call on a physical and a non-physical prim.

Live: the bot receives the same angular velocity in the object update on both servers.

### P4.G8.5 Push

Queue Q468. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.45 (Q126), P3.14c (Q149) and P2.6a (Q60).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llPushObject` | 204 | 6588–6695 | inline | L 5888 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `PushObjectTests.cs`.

`llPushObject` with the parcel and estate push rules. Oracle: a push of a prim and of an avatar, on a parcel that restricts pushing, by the parcel owner and by someone else.

Live: the pushed avatar moves on both servers.

### P4.G8.6 Status, volume detect, materials and collision filters

Queue Q469. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.40 (Q121), P3.44 (Q125), P3.50 (Q131) and P4.20 (Q272).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetStatus` | 83 | 2451–2497 | inline | L 1623 | — |
| `llGetStatus` | 84 | 2518–2546 | inline | L 1701 | — |
| `llCollisionFilter` | 149 | 11338–11347 | inline | L 4108 | — |
| `llPassCollisions` | 205 | 11354–11358 | inline | L 6043 | — |
| `llVolumeDetect` | 289 | 11359–11365 | inline | L 8758 | — |
| `llGetPhysicsMaterial` | 770 | 2628–2639 | inline | L 9545 | — |
| `llSetPhysicsMaterial` | 771 | 2641–2648 | inline | L 9582 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AntiAbuseSlowdownTests.cs`, `NumbersFormattingTests.cs`, `PhysicsStatusAndReadoutTests.cs`, `PrimParamsPositionRotationFlagsTests.cs`, `PrimParamsProjectorSliceProbeTests.cs`, `SlConstantsTests.cs` and `UpstreamPortedStubTests.cs`.

`llSetStatus`, `llGetStatus`, `llVolumeDetect`, the physics material calls, `llCollisionFilter` and `llPassCollisions`. Oracle: each `STATUS_*` bit set and read, volume detect on and off, each material field, and a collision that the filter passes and one it drops.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G8.7 Keyframed motion

Queue Q470. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P3.49 (Q130).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetKeyframedMotion` | 821 | 2680–2782 | inline | L 9406 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `VehicleMassKeyframeTests.cs`.

`llSetKeyframedMotion` with each mode and command. Oracle: a two-frame loop, ping-pong, pause, play, stop, a physical prim (refused), and a bad frame list.

Live: the moving prim's updates on both servers match within the Phase 3 tolerance.

### P4.G8.8 Cast ray

Queue Q471. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.17b (Q157) and P3.67 (Q187).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llCastRay` | 820 | 17580–17741 | inline | L 16797 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CastRayHitsTests.cs`, `CastRayRefusedLogTests.cs`, `ErrorPauseTests.cs` and `SlConstantsTests.cs`.

`llCastRay` with each option. Oracle: the harness scene's fixed boxes, a hit, a miss, each reject type, `RC_MAX_HITS`, the normal and link-number options, and a call past the budget.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G8.9 Vehicle parameters

Queue Q472. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.19 (Q159) and P3.20b (Q161).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetVehicleType` | 273 | 2557–2570 | inline | L 8479 | — |
| `llSetVehicleFloatParam` | 274 | 2572–2587 | inline | L 8490 | — |
| `llSetVehicleVectorParam` | 275 | 2589–2603 | inline | L 8501 | — |
| `llSetVehicleRotationParam` | 276 | 2605–2614 | inline | L 8512 | — |
| `llSetVehicleFlags` | 277 | 2617–2621 | inline | L 8521 | — |
| `llRemoveVehicleFlags` | 278 | 2623–2627 | inline | L 8530 | — |
| `llGetVehicleFlags` | 1105 | 22346–22353 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AntiAbuseSlowdownTests.cs`, `HalcyonChecksTests.cs`, `SeatedVehicleCrossingTests.cs`, `SilentWrongResultTests.cs` and `VehicleMassKeyframeTests.cs`.

Type, float, vector and rotation parameters, and the flags. Oracle: each type preset and each parameter code read back through the backend's parameter store.

Live: a scripted boat moves on both servers the way P3.20b measures.

### P4.G8.10 Pathfinding

Queue Q473. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.41 (not queued), P5.42 (not queued), P5.45 (not queued), P5.46 (not queued) and P5.46a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetClosestNavPoint` | 1022 | 20222–20226 | inline | — | — |
| `llGetStaticPath` | 1023 | 20228–20233 | inline | — | — |
| `llExecCharacterCmd` | 1024 | 20234–20242 | inline | — | — |
| `llDeleteCharacter` | 1025 | 20243–20255 | inline | — | — |
| `llCreateCharacter` | 1027 | 20258–20280 | inline | — | — |
| `llNavigateTo` | 1028 | 20282–20292 | inline | — | — |
| `llUpdateCharacter` | 1029 | 20294–20309 | inline | — | — |
| `llPursue` | 1030 | 20311–20320 | inline | — | — |
| `llEvade` | 1031 | 20322–20341 | inline | — | — |
| `llFleeFrom` | 1032 | 20343–20359 | inline | — | — |
| `llWanderWithin` | 1033 | 20361–20369 | inline | — | — |
| `llPatrolPoints` | 1034 | 20371–20390 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `SlConstantsTests.cs`.

The twelve character and navigation calls. At the pin they ask for `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Oracle: create, update and delete a character, each movement call with a reachable and an unreachable point, and `llGetStaticPath`.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G8.11 Damage and health

Queue Q474. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270), P4.20 (Q272) and the health and damage row P5.82 (Q572).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetDamage` | 196 | 6696–6700 | inline | L 5561 | — |
| `llGetHealth` | 1017 | 20124–20132 | inline | L 5566 | — |
| `llAdjustDamage` | 1018 | 20143–20155 | inline | — | — |
| `llSetHealth` | 1019 | 20157–20171 | RunAsync | — | — |
| `llDamage` | 1094 | 21735–21750 | RunAsync | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DamageDoorTests.cs`, `DamageEventsTests.cs`, `OsslAgentTests.cs` and `PrimParamsSitCombatSoundTests.cs`.

`llDamage`, `llAdjustDamage`, `llSetDamage`, `llGetHealth` and `llSetHealth`. Oracle: damage to an avatar on a damage-enabled region and on one that is not, the `final_damage` and `on_damage` events, and health after each call.

Live: none. Nothing on this row reaches a viewer or another server.

## 8. Avatars, animation, camera, permissions and money

P4.S9 (Q303) at the pin: 70 methods. Rows P4.G9.1 to P4.G9.12, queue Q475 to Q486. Of these, 2 stay on the stage-1 rows in the first table below.

The permission grant is P4.12 (done). Animations ride on P2.3b. Sit is Phase 3's sit target (P3.78, P3.79). Teleports ride on P2.0i. Friends are P1.8 (Q31). Money is Phase 5 (P5.36a, P5.36b) and the money server P1.15. The attachments module row is P2.13 (Q571), split into P2.13a to P2.13g (Q571a to Q571g), a Phase 2 follow-on (question 1, answered 9 December 2026). The `Defer` and `RunAsync` calls also wait on P4.21 and P4.19n. `llRequestPermissions` and `llGetPermissions` are P4.12.

| Stage-1 function | Row | `ISystemAPI.cs` | Phlox body |
| --- | --- | --- | --- |
| `llRequestPermissions` | P4.12 | 175 | 3324–3404 |
| `llGetPermissions` | P4.12 | 177 | 3413–3419 |

### P4.G9.1 Controls and the permission key

Queue Q475. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P4.12 (Q246).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llTakeControls` | 150 | 3420–3442 | inline | L 4117 | — |
| `llReleaseControls` | 151 | 3449 | inline | L 4141 | — |
| `llGetPermissionsKey` | 176 | 3406–3411 | inline | L 4880 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ArrivalWaitsForRidersTests.cs`, `AttachCarriedStateTests.cs`, `CarriedStateGrantTests.cs`, `CarriedStateTests.cs`, `EngineSwitchKeepsSharedResourcesTests.cs`, `EventQueueRoutingTests.cs`, `ExperienceBlockedByAvatarTests.cs`, `ExperienceGrantRestoreTests.cs`, `ExperienceStateAtRestartTests.cs`, `ExperienceStateReadTests.cs`, `ExperienceWithdrawnTests.cs`, `GrantRestoreTests.cs`, `NoScriptParcelTests.cs`, `PermissionLifecycleTests.cs`, `SeatedVehicleCrossingTests.cs` and `VehicleCrossingStateTests.cs`.

`llTakeControls`, `llReleaseControls` and `llGetPermissionsKey`. P4.12 bound the grant check. This row adds the region half: the controls registration, the `control` event from the agent's updates, and the release. Oracle: take with and without the grant, pass-on, the `control` events for a held and a released key, and release.

Live: the bot holds a key on both servers and the script's `control` events compare.

### P4.G9.2 Avatar animation and overrides

Queue Q476. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.12 (Q246) and P2.3b2 (Q50).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llStartAnimation` | 168 | 4736 | inline | L 4613 | — |
| `llStopAnimation` | 169 | 4738 | inline | L 4640 | — |
| `llGetAnimation` | 201 | 4653–4666 | inline | L 5775 | — |
| `llGetAnimationList` | 305 | 4668–4686 | inline | L 11836 | — |
| `llGetAnimationOverride` | 925 | 4783–4806 | inline | L 18756 | — |
| `llSetAnimationOverride` | 926 | 4807–4847 | inline | L 18654 | — |
| `llResetAnimationOverride` | 927 | 4848–4871 | inline | L 18711 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AnimationAttachRulesTests.cs`, `OsslAgentTests.cs` and `PermissionLifecycleTests.cs`.

Start, stop, the current animation, the list, and the three override calls. Oracle: an inventory animation and a built-in one, a missing name, a call without the grant, each override state, and the reset.

Live: the bot receives the `AvatarAnimation` packets on both servers.

### P4.G9.3 Object animation

Queue Q477. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P2.5a (Q65).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetObjectAnimationNames` | 942 | 16985–16993 | inline | L 4684 | — |
| `llStartObjectAnimation` | 959 | 17000–17008 | inline | L 4669 | — |
| `llStopObjectAnimation` | 960 | 17011–17014 | inline | L 4679 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `UpstreamPortedStubTests.cs`.

Start, stop and the names list for an animated mesh object. Oracle: start twice, stop a name not playing, the list order.

Live: the bot receives the `ObjectAnimation` packet on both servers.

### P4.G9.4 Attach and detach

Queue Q478. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.12 (Q246) and the attachments parts P2.13a, P2.13c and P2.13d (Q571a, Q571c and Q571d): the presence attachment list and point the two list calls and `llGetAttached` read, `AttachObject` behind `llAttachToAvatar` and `llAttachToAvatarTemp`, and `DetachSingleAttachmentToInv` behind `llDetachFromAvatar` (each read at the pin in `Source/Phlox.ScriptEngine/LSLSystemAPI.cs`).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llAttachToAvatar` | 152 | 3912–3933 | inline | L 4213 | — |
| `llDetachFromAvatar` | 153 | 4012–4030 | inline | L 4287 | — |
| `llGetAttached` | 264 | 4032–4037 | inline | L 7812 | — |
| `llGetAttachedListFiltered` (string, list) | 805 | 10342–10362 | inline | — | — |
| `llAttachToAvatarTemp` | 894 | 3945–3969 | inline | L 4228 | — |
| `llGetAttachedList` | 918 | 5090–5106 | inline | L 7817 | — |
| `llGetAttachedListFiltered` (string, int) | 954 | 5107–5124 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IAttachmentsModule` (`Source/OpenSim.Region.CoreModules/Avatar/Attachments/AttachmentsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AnimationAttachRulesTests.cs`, `AttachedListTests.cs`, `DroppedChecksTests.cs`, `MissingLlFunctionTests.cs` and `PermissionsTests.cs`.

Attach, temporary attach, detach, the attached point and the two attached lists. Oracle: each call with and without the grant, an avatar's attached list with and without filters.

Live: the bot wears the object on both servers.

### P4.G9.5 Sit targets and unsit

Queue Q479. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P3.78 (Q198) and P3.79 (Q199).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llUnSit` | 260 | 4075–4095 | inline | L 7712 | — |
| `llSitTarget` | 279 | 4038–4042 | inline | L 8552 | — |
| `llAvatarOnSitTarget` | 280 | 4069–4074 | inline | L 8573 | — |
| `llAvatarOnLinkSitTarget` | 753 | 4103–4112 | inline | L 8579 | — |
| `llLinkSitTarget` | 784 | 4096–4101 | inline | L 8557 | — |
| `llSitOnLink` | 1068 | 21196–21252 | inline | L 19214 | — |

Region modules the bodies ask for, directly or through a helper: `IGroupsModule` (`Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/GroupsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AnimationAttachRulesTests.cs`, `GroupLandPowersTests.cs`, `LinksetNameNumberBreakTests.cs`, `OsslAgentTests.cs`, `OsslMiscRowTests.cs`, `PrimParamsOmegaClickSitShapeTests.cs`, `PrimParamsSitCombatSoundTests.cs`, `RemainingStubTests.cs` and `SeatedVehicleCrossingTests.cs`.

`llSitTarget`, `llLinkSitTarget`, the two avatar-on-target getters, `llUnSit` and `llSitOnLink`. Oracle: a target on the root and on a child, a zero target, the avatar key after a sit, an unsit by the owner and by someone else on a parcel they do not own.

Live: the bot sits and is unseated on both servers and its position compares.

### P4.G9.6 Camera

Queue Q480. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P4.12 (Q246).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llTakeCamera` | 154 | 3623 | inline | L 4302 | — |
| `llReleaseCamera` | 155 | 3625 | inline | L 4307 | — |
| `llSetCameraEyeOffset` | 284 | 3627–3630 | inline | L 8645 | — |
| `llSetCameraAtOffset` | 285 | 3632–3635 | inline | L 8650 | — |
| `llForceMouselook` | 334 | 3691–3694 | inline | L 13880 | — |
| `llGetCameraPos` | 343 | 2155–2170 | inline | L 14388 | — |
| `llGetCameraRot` | 344 | 2171–2186 | inline | L 14415 | — |
| `llSetCameraParams` | 353 | 3637–3667 | inline | L 14685 | — |
| `llClearCameraParams` | 354 | 3669–3679 | inline | L 14821 | — |
| `llSetLinkCamera` | 787 | 3681–3689 | inline | L 8655 | — |
| `llGetCameraAspect` | 952 | 2187–2192 | inline | L 14461 | — |
| `llGetCameraFOV` | 953 | 2193–2198 | inline | L 14442 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentInfoQueryTests.cs`, `ErrorPauseTests.cs`, `GrantRestoreTests.cs` and `HalcyonChecksTests.cs`.

Camera parameters, eye and at offsets, link camera, the camera getters, mouselook, take and release. Oracle: each parameter code, the getters with and without `PERMISSION_TRACK_CAMERA`, and the offsets on a child prim.

Live: the bot receives `SetFollowCamProperties` and `ClearFollowCamProperties` on both servers.

### P4.G9.7 Game control, floaters and point-at

Queue Q481. Depends on P4.1c (Q232), P4.19 (Q256) and Q432 (in progress).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llPointAt` | 170 | 11328 | inline | L 4696 | — |
| `llStopPointAt` | 171 | 11329 | inline | L 4700 | — |
| `llGetGameControlMode` | 811 | 10537 | inline | — | — |
| `llGetGameControlModeAxes` | 812 | 10539 | inline | — | — |
| `llGetGameControlModeButtons` | 813 | 10541 | inline | — | — |
| `llOpenFloater` | 1066 | 21169–21188 | inline | — | — |
| `llCloseFloater` | 1067 | 21190–21194 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DispatchIndexGuardTests.cs`, `HalcyonChecksTests.cs` and `MissingLlFunctionTests.cs`.

The three game-control getters, `llOpenFloater`, `llCloseFloater`, `llPointAt` and `llStopPointAt`. Oracle: each call's return or shout at the pin.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G9.8 Teleport and agent rotation

Queue Q482. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.12 (Q246), P4.21 (Q273), P4.19n (Q270) and P2.0i3 (Q18c).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llTeleportAgentHome` | 197 | 4452–4473 | RunAsync | L 5577 | — |
| `llTeleportAgent` | 947 | 4599–4635 | Defer | L 5599 | — |
| `llTeleportAgentGlobalCoords` | 948 | 4638–4652 | Defer | L 5651 | — |
| `llSetAgentRot` | 1065 | 21144–21167 | inline | — | — |
| `llGetAgentRot` | 1103 | 22314–22325 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `RemoteLoadPinTests.cs`, `ServiceCallGoldenTests.cs` and `TeleportPowersTests.cs`.

`llTeleportAgent`, `llTeleportAgentHome`, `llTeleportAgentGlobalCoords`, `llGetAgentRot` and `llSetAgentRot`. Oracle: a teleport within the region, to the neighbour, home, without the grant, and an owner-only call by someone else.

Live: the bot is teleported on both servers and arrives at the same place.

### P4.G9.9 Agent information

Queue Q483. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P1.8 (Q31) and P2.3c2 (Q52).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetAgentInfo` | 245 | 4188–4251 | inline | L 7164 | — |
| `llGetAgentSize` | 258 | 4261–4268 | inline | L 7655 | — |
| `llGetAgentLanguage` | 377 | 4252–4259 | inline | L 7271 | — |
| `llGetAgentList` | 777 | 11657–11672 | inline | L 7297 | — |
| `llIsFriend` | 955 | 4287–4294 | inline | L 21555 | — |
| `llGetVisualParams` | 956 | 5048–5066 | inline | L 5366 | — |

Region modules the bodies ask for, directly or through a helper: `IFriendsModule` (`Source/OpenSim.Region.CoreModules/Avatar/Friends/FriendsModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/Friends/HGFriendsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentInfoQueryTests.cs`, `ObjectRegionQueryTests.cs`, `SeatedAvatarLinkTests.cs` and `SlConstantsTests.cs`.

Agent info flags, size, language, the agent list with each scope, `llIsFriend` and `llGetVisualParams`. Oracle: a standing, a flying and a sitting avatar, each `AGENT_LIST_*` scope, a friend and a non-friend.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G9.10 Names

Queue Q484. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270) and P2.3d (Q84).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llKey2Name` | 249 | 4305–4318 | inline | L 7404 | — |
| `llGetUsername` | 402 | 4894–4898 | Defer | L 16392 | — |
| `llRequestUsername` | 403 | 4900–4931 | RunAsync | L 16397 | — |
| `llGetDisplayName` | 404 | 4880–4887 | Defer | L 16439 | — |
| `llRequestDisplayName` | 405 | 4889–4892 | RunAsync | L 16459 | — |
| `llName2Key` | 938 | 5169–5192 | Defer | L 7419 | — |

Region modules the bodies ask for, directly or through a helper: `IDisplayNameModule` (`Source/OpenSim.Region.ClientStack.LindenCaps/DisplayNameModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentDataRowsTests.cs`, `AsyncReturnGuardTests.cs`, `DataserverQueryKeyTests.cs`, `DataserverToPrimTests.cs` and `ServiceCallGoldenTests.cs`.

`llKey2Name`, `llName2Key`, the user name and display name getters and requests. `IDisplayNameModule` has no Ferroan row. The body tests for the module, so the row records the pin with it and without it (question 8). Oracle: a present avatar, an absent one, an object key, and each request's `dataserver` answer.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G9.11 Agent data and user key

Queue Q485. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.21 (Q273), P4.19n (Q270), P1.8 (Q31) and P1.11e (Q34e).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llRequestAgentData` | 194 | 16763–16833 | RunAsync | L 5411 | — |
| `llRequestUserKey` | 1059 | 21008–21055 | inline | L 7445 | — |

Region modules the bodies ask for, directly or through a helper: `IFriendsModule` (`Source/OpenSim.Region.CoreModules/Avatar/Friends/FriendsModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/Friends/HGFriendsModule.cs`), `IProfileModule` (`Source/OpenSim.Region.CoreModules/Avatar/Profile/BasicProfileModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/UserProfiles/UserProfileModule.cs`) and `IUserAccountService` (`Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/UserAccounts/LocalUserAccountServiceConnector.cs`, `Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/UserAccounts/RemoteUserAccountServiceConnector.cs`, `Source/OpenSim.Services.Connectors/UserAccounts/UserAccountServicesConnector.cs`, `Source/OpenSim.Services.HypergridService/UserAccountCache.cs`, `Source/OpenSim.Services.UserAccountService/UserAccountService.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentDataRowsTests.cs`, `AsyncReturnGuardTests.cs`, `DataOnlinePrivacyTests.cs`, `DataserverQueryKeyTests.cs`, `DataserverToPrimTests.cs`, `SlConstantsTests.cs`, `SmallCorrectnessTests.cs` and `UserKeyRequestDelayTests.cs`.

`llRequestAgentData` with each `DATA_*` code and `llRequestUserKey`. Oracle: online and offline, a friend who hides online status, born date, a missing user.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G9.12 Money and pay price

Queue Q486. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.12 (Q246), P5.36a (not queued), P5.36b (not queued) and P1.15 (Q38).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGiveMoney` | 138 | 17336–17365 | inline | L 3383 | — |
| `llSetPayPrice` | 342 | 17482–17492 | inline | L 14365 | — |
| `llTransferLindenDollars` | 921 | 17433–17451 | inline | L 18070 | — |
| `llGetPayPrice` | 1102 | 22298–22311 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IMoneyModule` (`Source/OpenSim.Region.OptionalModules/World/Currency/DTLNSLMoneyModule.cs`, `Source/OpenSim.Region.OptionalModules/World/MoneyModule/SampleMoneyModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ErrorPauseTests.cs`, `HalcyonChecksTests.cs` and `MoneyTransferTests.cs`.

`llGiveMoney`, `llTransferLindenDollars`, `llSetPayPrice` and `llGetPayPrice`. Oracle: each call with the pin's sample money module, without the debit grant, and the pay price list.

Live: the bot's pay dialog shows the price list on both servers.

## 9. Sound and media

P4.S10 (Q304) at the pin: 38 methods. Rows P4.G10.1 to P4.G10.6, queue Q487 to Q492.

Phase 5 ports the sound module (P5.72 triggered sound, P5.72a collision sounds, P5.73 loop sound and gain, P5.73a attached sound, preload, stop and queue), prim media (P5.70, P5.70a) and parcel media (P5.71). The bodies call `ISoundModule` (`Source/OpenSim.Region.CoreModules/World/Sound/SoundModule.cs`) and `IMoapModule`. These rows are the script bodies over those modules.

### P4.G10.1 Play, loop, trigger and stop

Queue Q487. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.72 (not queued), P5.73 (not queued) and P5.73a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSound` | 124 | 9664 | inline | L 2988 | — |
| `llPlaySound` | 125 | 9665–9674 | inline | L 2995 | — |
| `llLoopSound` | 126 | 9706–9715 | inline | L 3052 | — |
| `llTriggerSound` | 130 | 9750–9759 | inline | L 3102 | — |
| `llStopSound` | 131 | 9772–9777 | inline | L 3115 | — |
| `llPreloadSound` | 132 | 9779–9789 | inline | L 3129 | — |
| `llSoundPreload` | 165 | 9796–9802 | inline | L 4582 | — |
| `llAdjustSoundVolume` | 246 | 9839–9844 | inline | L 7379 | — |
| `llSetSoundQueueing` | 247 | 9846–9851 | inline | L 17979 | — |
| `llSetSoundRadius` | 248 | 9853–9858 | inline | L 7393 | — |

Region modules the bodies ask for, directly or through a helper: `ISoundModule` (`Source/OpenSim.Region.CoreModules/World/Sound/SoundModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `HalcyonChecksTests.cs`, `ScriptDelayRowTests.cs` and `SoundMissingTests.cs`.

Ten calls on the script's own prim. Oracle: a sound by name and by key, a missing name, volume past 1, queueing on and off, radius, and the deprecated `llSound` and `llSoundPreload`.

Live: the bot receives `AttachedSound`, `SoundTrigger` and `PreloadSound` on both servers.

### P4.G10.2 Master and slave sound, collision sound

Queue Q488. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.72 (not queued), P5.72a (not queued) and P5.73 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llLoopSoundMaster` | 127 | 9717–9726 | inline | L 3065 | — |
| `llLoopSoundSlave` | 128 | 9728–9737 | inline | L 3077 | — |
| `llPlaySoundSlave` | 129 | 9739–9748 | inline | L 3089 | — |
| `llCollisionSound` | 199 | 9860–9864 | inline | L 5741 | — |
| `llCollisionSprite` | 200 | 9915 | inline | L 17998 | — |
| `llTriggerSoundLimited` | 251 | 9761–9770 | inline | L 7579 | — |

Region modules the bodies ask for, directly or through a helper: `ISoundModule` (`Source/OpenSim.Region.CoreModules/World/Sound/SoundModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `HalcyonChecksTests.cs`, `PrimParamsSitCombatSoundTests.cs` and `SoundMissingTests.cs`.

Master and slave loops, `llPlaySoundSlave`, `llTriggerSoundLimited`, `llCollisionSound` and `llCollisionSprite`. Oracle: a master with two slaves, a limited trigger inside and outside the box, a collision sound set and cleared.

Live: the bot receives the sync flags on both servers.

### P4.G10.3 Link sound

Queue Q489. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.73 (not queued), P5.73a (not queued) and P4.G10.1 (Q487).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llLinkPlaySound` (int, string, float, int) | 972 | 9682–9704 | inline | L 3012 | — |
| `llLinkPlaySound` (int, string, float) | 975 | 9677–9680 | inline | L 3007 | — |
| `llLinkAdjustSoundVolume` | 1074 | 21423–21432 | inline | L 7385 | — |
| `llLinkSetSoundQueueing` | 1075 | 21434–21442 | inline | L 17984 | — |
| `llLinkSetSoundRadius` | 1076 | 21444–21452 | inline | L 7398 | — |
| `llLinkStopSound` | 1077 | 21454–21464 | inline | L 3120 | — |

Region modules the bodies ask for, directly or through a helper: `ISoundModule` (`Source/OpenSim.Region.CoreModules/World/Sound/SoundModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BuiltinOverloadTests.cs` and `SoundMissingTests.cs`.

Both `llLinkPlaySound` forms and the link stop, volume, queue and radius calls. Oracle: `LINK_SET`, `LINK_ALL_OTHERS`, a child number, a number past the count.

Live: the bot receives the sound packets for the child prims on both servers.

### P4.G10.4 Prim media

Queue Q490. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P5.70 (not queued) and P5.70a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetPrimMediaParams` | 391 | 14878–14882 | inline | L 12923 | — |
| `llSetLinkMedia` | 392 | 14883–14889 | inline | L 12929 | — |
| `llGetPrimMediaParams` | 393 | 14890–14894 | inline | L 12798 | — |
| `llGetLinkMedia` | 394 | 14895–14901 | inline | L 12804 | — |
| `llClearPrimMedia` | 395 | 14902–14906 | inline | L 13047 | — |
| `llClearLinkMedia` | 396 | 14907–14913 | inline | L 13053 | — |

Region modules the bodies ask for, directly or through a helper: `IMoapModule` (`Source/OpenSim.Region.CoreModules/World/Media/Moap/MoapModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `SmallCorrectnessTests.cs`.

Set, get and clear media on the script's prim and on a link. Oracle: each `PRIM_MEDIA_*` code, a face past the count, the whitelist, and the return codes.

Live: the bot fetches the media through `ObjectMedia` on both servers.

### P4.G10.5 Parcel media and music

Queue Q491. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P5.71 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetParcelMusicURL` | 306 | 10886–10894 | inline | L 11853 | — |
| `llGetParcelMusicURL` | 307 | 10896–10902 | inline | L 11866 | — |
| `llParcelMediaCommandList` | 338 | 10904–11060 | inline | L 14021 | — |
| `llParcelMediaQuery` | 339 | 11062–11098 | inline | L 14289 | — |

Region modules the bodies ask for, directly or through a helper: `IGroupsModule` (`Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/GroupsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ErrorPauseTests.cs`, `GroupLandPowersTests.cs`, `HalcyonChecksTests.cs` and `TerrainWindMediaBoxTests.cs`.

`llParcelMediaCommandList`, `llParcelMediaQuery`, `llGetParcelMusicURL` and `llSetParcelMusicURL`. Oracle: each command, an agent-targeted command, a parcel the owner does not own.

Live: the bot receives `ParcelMediaCommandMessage` and `ParcelMediaUpdate` on both servers.

### P4.G10.6 Prim URL and particle bursts

Queue Q492. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P2.5a (Q65).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llMakeExplosion` | 139 | 10123 | inline | L 3417 | — |
| `llMakeFountain` | 140 | 10124 | inline | L 3423 | — |
| `llMakeSmoke` | 141 | 10125 | inline | L 3429 | — |
| `llMakeFire` | 142 | 10126 | inline | L 3435 | — |
| `llSetPrimURL` | 345 | 17497 | inline | L 14481 | — |
| `llRefreshPrimURL` | 346 | 17499 | inline | L 14487 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `HalcyonChecksTests.cs` and `StringListRowTests.cs`.

`llSetPrimURL`, `llRefreshPrimURL` and the four deprecated particle bursts. Oracle: what each call returns or shouts at the pin, and the particle system the bursts write.

Live: the bot receives the particle system in the object update on both servers.

## 10. Sensors and detect

P4.S11 (Q305) at the pin: 21 methods. Rows P4.G11.1 to P4.G11.2, queue Q493 to Q494. Of these, 3 stay on the stage-1 rows in the first table below.

The sweep is P4.8. The detect record is P4.5. Touch and collision posts are P4.20. These rows are the getters over the record. `llSensor`, `llSensorRepeat` and `llSensorRemove` stay on P4.8.

| Stage-1 function | Row | `ISystemAPI.cs` | Phlox body |
| --- | --- | --- | --- |
| `llSensor` | P4.8 | 66 | 5279–5285 |
| `llSensorRepeat` | P4.8 | 67 | 5287–5295 |
| `llSensorRemove` | P4.8 | 68 | 5315–5320 |

### P4.G11.1 Detected identity

Queue Q493. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.5 (Q239), P4.8 (Q242) and P4.20 (Q272).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llDetectedName` | 69 | 5214 | inline | L 1464 | — |
| `llDetectedKey` | 70 | 5215 | inline | L 1470 | — |
| `llDetectedOwner` | 71 | 5216 | inline | L 1476 | — |
| `llDetectedType` | 72 | 5217 | inline | L 1482 | — |
| `llDetectedGroup` | 77 | 5222–5246 | inline | L 1512 | — |
| `llDetectedLinkNumber` | 78 | 5247 | inline | L 1522 | — |
| `llDetectedRezzer` | 935 | 5265–5275 | inline | — | — |
| `llDetectedDamage` | 1093 | 21714–21725 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BotDetectTests.cs`, `BuiltinOverloadTests.cs`, `DamageEventsTests.cs`, `DetectDataSourceTests.cs`, `OsslAgentTests.cs`, `TouchRoutingTests.cs` and `UpstreamPortedStubTests.cs`.

Name, key, owner, type, group, link number, rezzer and damage. Oracle: a touch by an avatar, a collision with an object, a sensor hit on each type, an index past the count.

Live: the bot touches a prim on both servers and the script's answers compare.

### P4.G11.2 Detected pose and touch geometry

Queue Q494. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.5 (Q239) and P4.20 (Q272).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llDetectedPos` | 73 | 5218 | inline | L 1488 | — |
| `llDetectedVel` | 74 | 5219 | inline | L 1494 | — |
| `llDetectedGrab` | 75 | 5220 | inline | L 1500 | — |
| `llDetectedRot` | 76 | 5221 | inline | L 1506 | — |
| `llDetectedTouchUV` | 378 | 5253 | inline | L 1576 | — |
| `llDetectedTouchFace` | 379 | 5249 | inline | L 1540 | — |
| `llDetectedTouchPos` | 380 | 5251 | inline | L 1558 | — |
| `llDetectedTouchNormal` | 381 | 5250 | inline | L 1549 | — |
| `llDetectedTouchBinormal` | 382 | 5248 | inline | L 1531 | — |
| `llDetectedTouchST` | 383 | 5252 | inline | L 1567 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DetectDataSourceTests.cs` and `TouchRoutingTests.cs`.

Position, velocity, rotation, grab, and the six touch-surface getters. Oracle: a touch on a face, a touch with no surface data, a grab, an index past the count.

Live: the bot touches a face on both servers and the touch values compare.

## 11. Object, prim and script control

P4.S12 (Q306) at the pin: 104 methods. Rows P4.G12.1 to P4.G12.13, queue Q495 to Q510. Of these, 8 stay on the stage-1 rows in the first table below.

The object model, its updates and its persistence exist (P2.4a1, P2.5a, P2.5c, P2.8b1, P2.8b21, P2.8b22, P2.9a). Link and unlink are P2.8c (Q71). Delete is P2.8d2 (Q213). Physical set position and resize are P3.42 and P3.41. Sleep, memory, timers, the minimum event delay and reset are stage 1: `llSleep` P4.3, the memory getters and `llSetMemoryLimit` P4.4, `llSetTimerEvent` P4.6, `llMinEventDelay` P4.10, `llResetScript` P4.11. The prim-parameter walk is four rows, P4.G12.7a through P4.G12.7d, by rule. The rule lines below are the set walk and the get walk in `LSLSystemAPI.cs`.

| Stage-1 function | Row | `ISystemAPI.cs` | Phlox body |
| --- | --- | --- | --- |
| `llSetTimerEvent` | P4.6 | 146 | 2802–2820 |
| `llSleep` | P4.3 | 147 | 2824 |
| `llMinEventDelay` | P4.10 | 164 | 2832 |
| `llResetScript` | P4.11 | 202 | 2836 |
| `llGetFreeMemory` | P4.4 | 265 | 3134 |
| `llGetUsedMemory` | P4.4 | 266 | 3135 |
| `llSetMemoryLimit` | P4.4 | 780 | 3136–3141 |
| `llGetMemoryLimit` | P4.4 | 781 | 3142 |

### P4.G12.1 Names, keys and link numbers

Queue Q495. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.4a1 (Q53), P2.5c1 (Q208) and P2.9a (Q74).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetOwner` | 156 | 1793 | inline | L 4312 | — |
| `llGetKey` | 160 | 1792 | inline | L 4529 | — |
| `llGetLinkNumber` | 178 | 1848 | inline | L 4897 | — |
| `llGetLinkKey` | 183 | 9407–9417 | inline | L 5131 | — |
| `llGetLinkName` | 184 | 9441–9466 | inline | L 5217 | — |
| `llGetScriptName` | 206 | 1850 | inline | L 6048 | — |
| `llGetOwnerKey` | 221 | 4295–4304 | inline | L 6226 | — |
| `llGetObjectName` | 241 | 1795 | inline | L 7081 | — |
| `llSetObjectName` | 242 | 1798–1804 | inline | L 7086 | — |
| `llGetObjectDesc` | 310 | 1805 | inline | L 11912 | — |
| `llSetObjectDesc` | 311 | 1807–1813 | inline | L 11917 | — |
| `llGetCreator` | 312 | 1794 | inline | L 11922 | — |
| `llGetNumberOfPrims` | 315 | 1842–1846 | inline | L 11932 | — |
| `llGetObjectPrimCount` | 363 | 11369–11374 | inline | L 15412 | — |
| `llGetObjectLinkKey` | 943 | 9419–9431 | inline | L 5165 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AntiAbuseSlowdownTests.cs`, `ArrivalChangedTests.cs`, `BuiltinOverloadTests.cs`, `ChatRangeTests.cs`, `CrossEngineEventsTests.cs`, `DroppedChecksTests.cs`, `ErrorPauseTests.cs`, `EventQueueRoutingTests.cs`, `GiveToAbsentAvatarTests.cs`, `HalcyonChecksTests.cs`, `InventorySelfReadTests.cs`, `KeyValueSlFormTests.cs`, `LinkSelectorTests.cs`, `LinksetNameNumberBreakTests.cs`, `ListenLimitTests.cs`, `LslSystemApiSeamTests.cs`, `MissingLlFunctionTests.cs`, `NoScriptParcelTests.cs`, `NumbersFormattingTests.cs`, `OsslNpcTests.cs`, `OsslReadOnlyTests.cs`, `OsslSideEffectTests.cs`, `PrimParamsFaceAndValidationTests.cs`, `ReturnObjectsTests.cs`, `ScriptCleanupTests.cs`, `ScriptExecutionTests.cs`, `SeatedAvatarLinkTests.cs`, `ServiceCallDeferralTests.cs`, `SlConstantsTests.cs`, `StoppedScriptResetTests.cs`, `TerminatedScriptStaysStoppedTests.cs`, `ThrownSyscallStaysDeadTests.cs`, `TouchLabelToViewerTests.cs` and `YEngineScriptControlOfPhloxTests.cs`.

Fifteen identity getters and the name and description setters. `llGetOwner` is already bound for P4.12; this row proves it against the region. Oracle: a root and a child prim, a two-prim linkset with a sitting avatar, a name and a description past their caps.

Live: the bot receives the changed name in `ObjectProperties` on both servers.

### P4.G12.2 Object details, permission masks and bounds

Queue Q496. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P2.8b22 (Q211).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetBoundingBox` | 317 | 11543–11586 | inline | L 11948 | — |
| `llGetGeometricCenter` | 318 | 2150–2154 | inline | L 12063 | — |
| `llGetObjectPermMask` | 327 | 11618–11631 | inline | L 13567 | — |
| `llSetObjectPermMask` | 328 | 11633–11651 | inline | L 13580 | — |
| `llGetObjectDetails` | 372 | 11418–11489 | inline | L 15531 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DroppedChecksTests.cs`, `ObjectRegionQueryTests.cs`, `SmallCorrectnessTests.cs` and `TerrainWindMediaBoxTests.cs`.

`llGetObjectDetails` with each code, the permission masks, the bounding box and the geometric centre. Oracle: an object, an avatar, a missing key, each `OBJECT_*` code, and a mask set the owner may not set.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G12.3 Position and rotation

Queue Q497. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.8b1 (Q69) and P3.42 (Q123).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetPos` | 96 | 1988–1993 | inline | L 2519 | — |
| `llGetPos` | 97 | 1963 | inline | L 2651 | — |
| `llGetLocalPos` | 98 | 1983 | inline | L 2656 | — |
| `llSetRot` | 99 | 2006–2018 | inline | L 2673 | — |
| `llGetRot` | 100 | 1995 | inline | L 2748 | — |
| `llGetLocalRot` | 101 | 1996 | inline | L 2814 | — |
| `llGetRootPosition` | 308 | 1984 | inline | L 11877 | — |
| `llGetRootRotation` | 309 | 1999–2000 | inline | L 11892 | — |
| `llSetLocalRot` | 324 | 2020–2025 | inline | L 2694 | — |
| `llSetRegionPos` | 409 | 2211–2245 | inline | L 2534 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BlockedOwnerRezTests.cs`, `BotDetectTests.cs`, `BuiltinOverloadTests.cs`, `CompileTimeTypeErrorTests.cs`, `CrossEngineEventsTests.cs`, `ListenSaveTests.cs`, `LlSetPosSharesPrimPositionTests.cs`, `NoScriptParcelTests.cs`, `OsslNpcTests.cs`, `OsslReadOnlyTests.cs`, `OsslWorldTests.cs`, `PositionRotationForceTests.cs`, `PrimParamsOmegaClickSitShapeTests.cs`, `PrimParamsPositionRotationFlagsTests.cs`, `PrimParamsProjectorSliceProbeTests.cs`, `PrimParamsTextPositionRotationTests.cs`, `RezObjectWithParamsKeyTests.cs`, `SetRegionPosTests.cs`, `SlParityLeftoverTests.cs`, `SyscallSleepRaceTests.cs` and `UpstreamPortedStubTests.cs`.

Ten pose calls, including `llSetRegionPos`. Oracle: a root and a child, a move past the 10 m limit, a region position off the region and under the ground, and a physical prim.

Live: the bot sees the moved prim at the same place on both servers.

### P4.G12.4 Scale

Queue Q498. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.8b21 (Q210) and P3.41 (Q122).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetScale` | 85 | 2039–2048 | inline | L 1762 | — |
| `llGetScale` | 86 | 2033 | inline | L 1787 | — |
| `llScaleByFactor` | 949 | 2049–2076 | inline | L 1721 | — |
| `llGetMaxScaleFactor` | 950 | 2077–2091 | inline | L 1742 | — |
| `llGetMinScaleFactor` | 951 | 2092–2109 | inline | L 1752 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AntiAbuseSlowdownTests.cs` and `PositionRotationForceTests.cs`.

Set and get scale, scale by factor, and the two factor limits. Oracle: a linkset, a factor that would cross the size limits, a physical prim.

Live: the bot sees the new size on both servers.

### P4.G12.5 Colour and alpha

Queue Q499. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P2.8b21 (Q210).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetColor` | 87 | 9480–9483 | inline | L 1809 | — |
| `llGetAlpha` | 88 | 9520 | inline | L 2024 | — |
| `llSetAlpha` | 89 | 9515–9518 | inline | L 2049 | — |
| `llGetColor` | 90 | 9485 | inline | L 2207 | — |
| `llSetLinkColor` | 179 | 9634–9638 | inline | L 4910 | — |
| `llGetNumberOfSides` | 207 | 1849 | inline | L 6068 | — |
| `llSetLinkAlpha` | 314 | 9628–9632 | inline | L 2055 | — |
| `llGetLinkNumberOfSides` | 401 | 9468–9476 | inline | L 6053 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `EventMaskRegistrationTests.cs`, `OsslReadOnlyTests.cs` and `PrimParamsSurfaceMaterialTests.cs`.

Colour, alpha, their link forms, and the side counts. Oracle: `ALL_SIDES`, a face past the count, a link number past the count.

Live: the bot sees the texture entry change on both servers.

### P4.G12.6 Textures and texture animation

Queue Q500. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.8b21 (Q210) and P2.4a2 (Q54).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetTexture` | 91 | 9522–9526 | inline | L 2251 | — |
| `llScaleTexture` | 92 | 9575–9579 | inline | L 2370 | — |
| `llOffsetTexture` | 93 | 9581–9585 | inline | L 2410 | — |
| `llRotateTexture` | 94 | 9587–9591 | inline | L 2450 | — |
| `llGetTexture` | 95 | 9528–9541 | inline | L 2487 | — |
| `llGetTextureOffset` | 217 | 9593–9603 | inline | L 6172 | — |
| `llGetTextureScale` | 218 | 9605–9615 | inline | L 6190 | — |
| `llGetTextureRot` | 219 | 9617–9626 | inline | L 6200 | — |
| `llSetTextureAnim` | 250 | 9653–9656 | inline | L 7534 | — |
| `llSetLinkTexture` | 369 | 9640–9645 | inline | L 2257 | — |
| `llSetLinkTextureAnim` | 400 | 9647–9651 | inline | L 7540 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `LinksetNameNumberBreakTests.cs`, `PrimParamsSurfaceMaterialTests.cs` and `TextureKeyPrivacyTests.cs`.

Set, offset, rotate, scale and get, and both texture-animation calls. Oracle: a texture by name and by key, a missing name, each face, each animation mode.

Live: the bot sees the texture entry and the animation on both servers.

### P4.G12.7a Prim params: the walk, pose, size, name and text

Queue Q501. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.8b1 (Q69), P2.8b21 (Q210), P2.8b22 (Q211), P3.41 (Q122) and P3.42 (Q123).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetPrimitiveParams` | 299 | 7009–7014 | inline | L 9340 | — |
| `llGetPrimitiveParams` | 319 | 7016–7020 | inline | L 12068 | — |
| `llSetLinkPrimitiveParams` | 368 | 7022–7027 | inline | L 9347 | — |
| `llSetLinkPrimitiveParamsFast` | 397 | 7029–7034 | inline | L 9354 | — |
| `llGetLinkPrimitiveParams` | 398 | 7036–7040 | inline | L 12088 | — |

Region modules the bodies ask for, directly or through a helper: `IMaterialsModule` (`Source/OpenSim.Region.OptionalModules/Materials/MaterialsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AntiAbuseSlowdownTests.cs`, `ConstantLoadTests.cs`, `ErrorPauseTests.cs`, `FaceMaterialWriteTests.cs`, `GltfOverrideScriptTests.cs`, `LinkSelectorTests.cs`, `LlSetPosSharesPrimPositionTests.cs`, `PositionRotationForceTests.cs`, `PrimParamsFaceAndValidationTests.cs`, `PrimParamsOmegaClickSitShapeTests.cs`, `PrimParamsPositionRotationFlagsTests.cs`, `PrimParamsProjectorSliceProbeTests.cs`, `PrimParamsRuleWalkTests.cs`, `PrimParamsSitCombatSoundTests.cs`, `PrimParamsSurfaceMaterialTests.cs`, `PrimParamsTextPositionRotationTests.cs`, `ScriptDataFixesTests.cs`, `SeatedAvatarLinkTests.cs`, `SlConstantsTests.cs` and `TextureKeyPrivacyTests.cs`.

The rule walk, `PRIM_LINK_TARGET`, the fast form, and the pose, size, name, description and text rules. Set walk: 7983–8047, 8488–8496, 8537–8554, 8657. Get walk: 9048, 9232–9248, 9368–9376. Oracle: a list with each of these rules, a link target in the middle of a list, a rule with a missing argument (the shout and where the walk stops), and the get list in order.

Live: the bot sees the changed pose, size and text on both servers.

### P4.G12.7b Prim params: shape

Queue Q502. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G12.7a (Q501) and P2.8b21 (Q210).

Functions: the five on P4.G12.7a. This row adds the rules named below to their walks.

`PRIM_TYPE`, `PRIM_SLICE`, `PRIM_MATERIAL`, `PRIM_FLEXIBLE`, `PRIM_POINT_LIGHT`, `PRIM_PROJECTOR` and `PRIM_REFLECTION_PROBE` on the same five functions. Set walk: 7969, 8098, 8137, 8296, 8304, 8373, 8395. Get walk: 9176–9228, 9296–9320. Oracle: each type with its arguments, a sculpt and a mesh, each extra parameter on and off.

Live: the bot sees the shape and the extra parameters on both servers.

### P4.G12.7c Prim params: faces and materials

Queue Q503. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G12.7a (Q501), P2.8b21 (Q210) and P2.5a3c2 (Q65c3b).

Functions: the five on P4.G12.7a. This row adds the rules named below to their walks.

The face rules: colour, texture, glow, fullbright, bump and shiny, texgen, normal, specular, alpha mode, render material and the four GLTF rules. Set walk: 7875–7969, 8162–8250, 8507–8515. Get walk: 9053–9115, 9388–9392. Oracle: each rule on `ALL_SIDES` and on one face.

Live: the bot sees the texture entry and the material override on both servers.

### P4.G12.7d Prim params: physics, sit and behaviour

Queue Q504. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G12.7a (Q501), P3.40 (Q121), P3.50 (Q131), P3.78 (Q198) and P4.G8.11 (Q474).

Functions: the five on P4.G12.7a. This row adds the rules named below to their walks.

Physics, phantom, temporary, omega, click action, sit target, physics shape, physics material, cast shadows, allow unsit, scripted sit only, sit flags, damage, health and collision sound. Set walk: 8017–8090, 8250–8287, 8384. Get walk: 9146–9172, 9254–9292. Oracle: each rule set and read.

Live: the bot sees the flags change on both servers.

### P4.G12.8 GLTF and render materials

Queue Q505. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.5a3c2 (Q65c3b) and P2.8b21 (Q210).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetRenderMaterial` | 1010 | 19764–19771 | inline | L 21728 | — |
| `llSetRenderMaterial` | 1011 | 19773–19780 | inline | L 21805 | — |
| `llIsLinkGLTFMaterial` | 1012 | 19782–19802 | inline | L 21772 | — |
| `llSetLinkGLTFOverrides` | 1013 | 19809–19858 | inline | L 21823 | — |
| `llRenderMaterial` | 1014 | 20117–20120 | inline | — | — |
| `llGetMaterialOverride` | 1070 | 21383–21401 | inline | — | — |
| `llSetLinkRenderMaterial` | 1095 | 21753–21763 | inline | L 21811 | — |
| `llGetLinkGLTFOverrides` | 1106 | 22356–22407 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `GltfOverrideScriptTests.cs` and `TextureKeyPrivacyTests.cs`.

The render-material calls and the GLTF override calls. Oracle: a material by name and by key, an override on one face and on `ALL_SIDES`, an override cleared.

Live: the bot receives the material override on both servers.

### P4.G12.9 Text, sit and touch text, click action and particles

Queue Q506. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.5c1 (Q208) and P2.8b21 (Q210).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetText` | 191 | 9658–9661 | inline | L 5350 | — |
| `llParticleSystem` | 270 | 9919 | inline | L 7955 | — |
| `llSetTouchText` | 282 | 4140–4159 | inline | L 8629 | — |
| `llSetSitText` | 283 | 4128–4138 | inline | L 8637 | — |
| `llSetClickAction` | 374 | 4161–4165 | inline | L 1792 | — |
| `llLinkParticleSystem` | 399 | 9920–9924 | inline | L 7944 | — |
| `llGetLinkSitFlags` | 961 | 17023–17027 | inline | L 21611 | — |
| `llSetLinkSitFlags` | 962 | 17063–17067 | inline | L 21657 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `EventMaskRegistrationTests.cs`, `PrimParamsOmegaClickSitShapeTests.cs`, `PrimParamsProjectorSliceProbeTests.cs`, `PrimParamsSitCombatSoundTests.cs`, `PrimParamsTextPositionRotationTests.cs`, `RemainingStubTests.cs`, `SeatedVehicleCrossingTests.cs`, `SlConstantsTests.cs`, `SyscallCompletionTests.cs` and `TouchLabelToViewerTests.cs`.

`llSetText`, the sit and touch text, click action, the two particle calls and the link sit flags. Oracle: text past its cap, colour and alpha, each click action, a particle list with each rule, an empty list.

Live: the bot receives the text and the particle system on both servers.

### P4.G12.10 Link and unlink

Queue Q507. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.8c (Q71) and P4.12 (Q246).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llCreateLink` | 180 | 6797–6837 | inline | L 4924 | — |
| `llBreakLink` | 181 | 6880–6896 | inline | L 5001 | — |
| `llBreakAllLinks` | 182 | 6957–6982 | inline | L 5099 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CreateLinkOrderTests.cs`, `DroppedChecksTests.cs`, `ErrorPauseTests.cs`, `HalcyonChecksTests.cs`, `LinksetNameNumberBreakTests.cs`, `NumbersFormattingTests.cs`, `OsslSideEffectTests.cs` and `SlConstantsTests.cs`.

`llCreateLink`, `llBreakLink` and `llBreakAllLinks`. Oracle: each call with and without `PERMISSION_CHANGE_LINKS`, link to an object of another owner, break of the root, the `changed` events.

Live: the bot sees the linkset change on both servers.

### P4.G12.11 Die, pass touches, HUD position and start parameters

Queue Q508. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P2.8d2 (Q213) and P4.G6.4 (Q450).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llDie` | 79 | 6563–6575 | inline | L 1583 | — |
| `llGetStartParameter` | 173 | 3128–3131 | inline | L 4720 | — |
| `llPassTouches` | 193 | 11348–11352 | inline | L 5361 | — |
| `llWorldPosToHUD` | 978 | 17094–17099 | inline | L 22195 | — |
| `llGetStartString` | 1081 | 21503–21507 | inline | L 4725 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CarriedStateTests.cs`, `ObjectRegionQueryTests.cs`, `RestoreBookkeepingTests.cs`, `SavedStateCompatTests.cs`, `StatusTextTests.cs`, `TouchRoutingTests.cs`, `UpstreamPortedStubTests.cs` and `VehicleCrossingStateTests.cs`.

`llDie`, `llPassTouches`, `llWorldPosToHUD`, `llGetStartParameter` and `llGetStartString`. Oracle: die on a root and on an attachment, the start values of a rezzed and of a region-start object.

Live: the object leaves the bot's view on both servers after `llDie`.

### P4.G12.12 Other scripts and the profiler

Queue Q509. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.11 (Q245), P4.1e (Q235) and P4.4 (Q238).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llSetScriptState` | 187 | 2941–2960 | inline | L 763 | — |
| `llResetOtherScript` | 290 | 2837–2853 | inline | L 671 | — |
| `llGetScriptState` | 291 | 2922–2939 | inline | L 746 | — |
| `llGetSPMaxMemory` | 941 | 16974–16980 | inline | L 17962 | — |
| `llScriptProfiler` | 1078 | 3151–3162 | inline | L 17974 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CompileOffSchedulerTests.cs`, `CrossEngineScriptControlTests.cs`, `ErrorPauseTests.cs`, `ObjectRegionQueryTests.cs`, `PermissionLifecycleTests.cs`, `RemainingStubTests.cs`, `ScriptCleanupTests.cs`, `StoppedScriptResetTests.cs`, `TerminatedScriptStaysStoppedTests.cs` and `YEngineScriptControlOfPhloxTests.cs`.

`llResetOtherScript`, `llGetScriptState`, `llSetScriptState`, `llScriptProfiler` and `llGetSPMaxMemory`. Oracle: a reset and a stop of a second script, a missing name, the script's own name, and the profiler's maximum after a call that grows memory.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G12.13 Time

Queue Q510. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and P4.3 (Q237).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `llGetWallclock` | 120 | 1912 | inline | L 2955 | — |
| `llGetTime` | 121 | 1932 | inline | L 2969 | — |
| `llResetTime` | 122 | 1934–1937 | inline | L 2975 | — |
| `llGetAndResetTime` | 123 | 1939–1944 | inline | L 2980 | — |
| `llGetDate` | 243 | 1883 | inline | L 7091 | — |
| `llGetTimestamp` | 313 | 1884 | inline | L 11927 | — |
| `llGetGMTclock` | 322 | 1913 | inline | L 13328 | — |
| `llGetUnixTime` | 356 | 1914 | inline | L 14867 | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentDataRowsTests.cs`, `LslSystemApiHostSeamsTests.cs`, `ObjectRegionQueryTests.cs`, `RemainingStubTests.cs`, `TimerLifecycleTests.cs` and `WallclockTimeZoneTests.cs`.

Script time and its reset, the timestamp, Unix time, the wall clock, the GMT clock and the date. The harness clock is the pin's test seam, so the values are exact. Oracle: each getter at a fixed clock, `llGetAndResetTime`, and the wall clock across the Pacific daylight change.

Live: none. Nothing on this row reaches a viewer or another server.

## 12. `os` avatars, teleport, attach and groups

P4.S14 (Q308) at the pin: 39 methods. Rows P4.G14.1 to P4.G14.6, queue Q511 to Q516.

Every row in the `os` groups waits on P4.16 (the gate, done) and Q418 (P4.16a, the routing patch, in review). Teleports ride on P2.0i, animation on P2.3b, sit on P3.78. The attachments module row is P2.13 (Q571), split into P2.13a to P2.13g (Q571a to Q571g), a Phase 2 follow-on (question 1, answered 9 December 2026). Groups are Phase 5 (P5.26, P5.27).

### P4.G14.1 Teleports

Queue Q511. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.21 (Q273), P4.19n (Q270) and P2.0i3 (Q18c).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osTeleportAgent` (string, string, vector, vector) | 418 | 4515–4519 | inline | O 952 | Severe; estate form (225) |
| `osTeleportAgent` (string, vector, vector) | 421 | 4544–4570 | RunAsync | O 1032 | Severe; estate form (225), through `osTeleportAgent` |
| `osTeleportAgent` (string, int, int, vector, vector) | 424 | 4573–4577 | inline | O 996 | Severe; estate form (225) |
| `osLocalTeleportAgent` | 614 | 13123–13130 | inline | O 936 | no `OsslCheck` |
| `osTeleportOwner` (string, vector, vector) | 617 | 13147–13152 | Defer | O 1077 | None; estate form (89) |
| `osTeleportOwner` (int, int, vector, vector) | 618 | 13155–13160 | Defer | O 1085 | None; estate form (89) |
| `osTeleportOwner` (vector, vector) | 619 | 13163–13168 | Defer | O 1092 | None; estate form (89) |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BuiltinOverloadTests.cs`, `CompileErrorToOwnerTests.cs`, `ServiceCallGoldenTests.cs`, `SyscallCompletionTests.cs` and `TeleportPowersTests.cs`.

The three `osTeleportAgent` forms, the three `osTeleportOwner` forms and `osLocalTeleportAgent`. Oracle: each form within the region and to the neighbour, a region name that does not resolve, the gate refusal.

Live: the bot is teleported on both servers.

### P4.G14.2 Attachments

Queue Q512. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.21 (Q273), P4.19n (Q270) and the attachments parts P2.13a, P2.13c, P2.13d and P2.13e (Q571a, Q571c, Q571d and Q571e): the presence list and per-point count, `AttachObject`, `DetachSingleAttachmentToInv` and `DetachSingleAttachmentToGround`, and `RezSingleAttachmentFromInventory` behind the two `osForceAttach...FromInventory` calls (each read at the pin in `Source/Phlox.ScriptEngine/LSLSystemAPI.cs`).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osForceAttachToAvatar` | 601 | 12954–12963 | inline | O 4256 | High; estate form (156) |
| `osForceAttachToAvatarFromInventory` | 602 | 12982–12986 | Defer | O 4264 | High; estate form (157) |
| `osForceAttachToOtherAvatarFromInventory` | 604 | 13008–13013 | Defer | O 4294 | VeryHigh; `false` (209) |
| `osForceDetachFromAvatar` | 605 | 13016–13024 | inline | O 4349 | High; `false` (210) |
| `osForceDropAttachment` | 606 | 13027–13034 | inline | O 4623 | High; estate form (160) |
| `osForceDropAttachmentAt` | 607 | 13037–13044 | inline | O 4637 | High; estate form (161) |
| `osDropAttachment` | 636 | 13369–13377 | inline | O 4616 | Moderate; estate form (131) |
| `osDropAttachmentAt` | 637 | 13380–13388 | inline | O 4630 | Moderate; estate form (132) |
| `osGetNumberOfAttachments` | 713 | 14009–14023 | inline | O 4385 | Moderate; estate form (140) |

Region modules the bodies ask for, directly or through a helper: `IAttachmentsModule` (`Source/OpenSim.Region.CoreModules/Avatar/Attachments/AttachmentsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AnimationAttachRulesTests.cs`, `OsslReadOnlyTests.cs` and `ServiceCallGoldenTests.cs`.

Nine attach, detach and drop calls. Oracle: each call with the shipped gate, with an attachment present and absent.

Live: the bot wears and drops the object on both servers.

### P4.G14.3 Kick, avatar animation and forced sit

Queue Q513. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.19 (not queued), P2.3b2 (Q50) and P3.78 (Q198).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osKickAvatar` (string, string, string) | 620 | 13171–13181 | inline | O 3768 | Severe; estate form (224) |
| `osKickAvatar` (string, string) | 621 | 13184–13192 | inline | O 3793 | Severe; estate form (224) |
| `osAvatarPlayAnimation` | 622 | 13195–13205 | inline | O 1178 | VeryHigh; `false` (207) |
| `osAvatarStopAnimation` | 623 | 13208–13219 | inline | O 1210 | VeryHigh; `false` (208) |
| `osForceOtherSit` (string) | 633 | 13342–13346 | inline | O 1106 | VeryHigh; `false` (211) |
| `osForceOtherSit` (string, string) | 634 | 13349–13353 | inline | O 1119 | VeryHigh; `false` (211) |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AnimationAttachRulesTests.cs` and `OsslAgentTests.cs`.

`osKickAvatar` (both), `osAvatarPlayAnimation`, `osAvatarStopAnimation` and `osForceOtherSit` (both). The shipped `Allow_` is `false` for the animation and sit calls, so the first case is the refusal. Oracle: the refusal, then each call with the line set true.

Live: the bot is kicked on both servers and its logout compares.

### P4.G14.4 Avatar lists, names and details

Queue Q514. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.21 (Q273), P4.19n (Q270), P2.3d (Q84) and P1.14 (Q37).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetAvatarList` | 425 | 14577–14596 | inline | O 4033 | no `OsslCheck` |
| `osGetAgents` | 436 | 11813–11819 | inline | O 1145 | None; estate form (79) |
| `osAvatarName2Key` | 624 | 13222–13231 | Defer | O 2495 | Low; estate form (115) |
| `osKey2Name` | 625 | 13234–13243 | Defer | O 2541 | Low; estate form (117) |
| `osGetAgentIP` | 626 | 13246–13253 | inline | O 1159 | Severe; `true` (229) |
| `osAvatarType` (string) | 640 | 13418–13424 | inline | O 6483 | no `OsslCheck` |
| `osAvatarType` (string, string) | 641 | 13427–13432 | inline | O 6495 | no `OsslCheck` |
| `osGetAvatarHomeURI` | 712 | 14000–14006 | Defer | O 2694 | Low; estate form (124) |
| `osDetectedCountry` | 718 | 14074–14079 | Defer | O 5298 | Moderate; estate form (130) |
| `osGetAgentCountry` | 719 | 14082–14088 | Defer | O 5314 | Moderate; estate form (133) |
| `osGetGender` | 720 | 14091–14106 | inline | O 3603 | None; none |

Region modules the bodies ask for, directly or through a helper: `IUserManagement` (`Source/OpenSim.Region.CoreModules/Framework/UserManagement/HGUserManagementModule.cs`, `Source/OpenSim.Region.CoreModules/Framework/UserManagement/UserManagementModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslAgentTests.cs`, `OsslInfoFunctionsTests.cs`, `OsslReadOnlyTests.cs` and `ServiceCallGoldenTests.cs`.

Eleven getters, including the agent IP (always restricted to administrators by the shipped line) and the home URI. Oracle: each with one and two avatars, a missing name, an NPC, the gate refusal.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G14.5 Save appearance

Queue Q515. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P2.3c2 (Q52) and P4.G19.3 (Q537).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osAgentSaveAppearance` (string, string) | 487 | 12195 | inline | O 3552 | VeryHigh; `ESTATE_MANAGER,ESTATE_OWNER` (202), through `osAgentSaveAppearance` |
| `osAgentSaveAppearance` (string, string, int) | 489 | 12198–12210 | inline | O 3562 | VeryHigh; `ESTATE_MANAGER,ESTATE_OWNER` (202) |
| `osOwnerSaveAppearance` (string) | 627 | 13260 | inline | O 3538 | High; estate form (190), through `osOwnerSaveAppearance` |
| `osOwnerSaveAppearance` (string, int) | 628 | 13263–13270 | inline | O 3545 | High; estate form (190) |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslMiscRowTests.cs`.

`osAgentSaveAppearance` and `osOwnerSaveAppearance`, both forms each. The notecard is written into the prim. Oracle: the notecard text for the harness avatar and the gate refusal.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G14.6 Group invite and eject

Queue Q516. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.21 (Q273), P4.19n (Q270), P5.26 (not queued) and P5.27 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osInviteToGroup` | 638 | 13391–13403 | Defer | O 4085 | VeryLow; estate form (101) |
| `osEjectFromGroup` | 639 | 13406–13415 | Defer | O 4123 | VeryLow; estate form (97) |

Region modules the bodies ask for, directly or through a helper: `IGroupsModule` (`Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/GroupsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ServiceCallGoldenTests.cs`.

`osInviteToGroup` and `osEjectFromGroup`. Oracle: a prim with a group, without one, an owner without the power.

Live: the bot receives the invitation on both servers.

## 13. `os` land, estate, region, sun and terrain

P4.S15 (Q309) at the pin: 34 methods. Rows P4.G15.1 to P4.G15.5, queue Q517 to Q521.

Parcels are loaded (P2.6a, P2.6b). Subdivide, join, dwell, restart, the region messages, water, terrain textures and the brush are Phase 5 (P5.2, P5.3, P5.12b, P5.13e, P5.18a, P5.18b, P5.18d, P5.18k, P5.19). The map texture is P5.55a. The sun calls ask for `IEnvironmentModule` and `ISunModule`; no class implements `ISunModule` at the pin, so the sun calls read the environment module, and its Ferroan row is P5.80 (Q569) (question 1, answered 9 December 2026).

### P4.G15.1 Parcel details, join and subdivide

Queue Q517. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P2.6a (Q60), P5.1c (not queued), P5.2 (not queued), P5.3 (not queued) and P5.12b (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osParcelJoin` | 663 | 13632–13637 | inline | O 1796 | High; `ESTATE_MANAGER,ESTATE_OWNER` (191) |
| `osParcelSubdivide` | 664 | 13640–13645 | inline | O 1808 | High; `ESTATE_MANAGER,ESTATE_OWNER` (192) |
| `osSetParcelDetails` | 665 | 13648–13652 | inline | O 1827 | High; estate form (220) |
| `osParcelSetDetails` | 666 | 13655–13659 | inline | O 1820 | High; none |
| `osGetParcelDetails` | 673 | 13802–13807 | inline | O 6514 | no `OsslCheck` |
| `osGetParcelDwell` | 737 | 14203 | inline | O 1785 | no `OsslCheck` |
| `osGetParcelID` | 738 | 14206–14211 | inline | O 6550 | no `OsslCheck` |
| `osGetParcelIDs` | 739 | 14214–14225 | inline | O 6530 | no `OsslCheck` |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslReadOnlyTests.cs` and `OsslWorldTests.cs`.

Eight calls. Oracle: details and ids for each parcel of a two-parcel region, set details by the owner and by another, join and subdivide by an estate manager, the dwell.

Live: the bot receives the new parcel overlay on both servers.

### P4.G15.2 Region notice, restart, water and map

Queue Q518. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.13e (not queued), P5.18b (not queued), P5.19 (not queued) and P5.55a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetRegionSize` | 433 | 11788–11793 | inline | O 3703 | master switch only |
| `osGetMapTexture` | 437 | 11822–11826 | inline | O 3645 | master switch only |
| `osRegionRestart` (float) | 648 | 13497 | inline | O 612 | High; `ESTATE_MANAGER,ESTATE_OWNER` (193), through `osRegionRestart` |
| `osRegionRestart` (float, string) | 649 | 13500–13508 | inline | O 638 | High; `ESTATE_MANAGER,ESTATE_OWNER` (193) |
| `osRegionNotice` (string) | 650 | 13511–13517 | inline | O 664 | High; `ESTATE_MANAGER,ESTATE_OWNER` (194) |
| `osRegionNotice` (string, string) | 651 | 13520–13529 | inline | O 678 | High; `ESTATE_MANAGER,ESTATE_OWNER` (194) |
| `osSetRegionWaterHeight` | 652 | 13532–13536 | inline | O 1488 | High; `ESTATE_MANAGER,ESTATE_OWNER` (196) |
| `osGetRegionMapTexture` | 714 | 14026–14035 | Defer | O 3657 | High; estate form (164) |

Region modules the bodies ask for, directly or through a helper: `IRestartModule` (`Source/OpenSim.Region.CoreModules/World/Region/RestartModule.cs`) and `IDialogModule` (`Source/OpenSim.Region.CoreModules/Avatar/Dialog/DialogModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslInfoFunctionsTests.cs`, `OsslWorldTests.cs` and `ServiceCallGoldenTests.cs`.

Region size, the two map-texture getters, restart (both), notice (both) and water height. Oracle: each with the shipped estate-role line, the refusal, a restart cancelled.

Live: the bot receives the region notice and the water height on both servers.

### P4.G15.3 Terrain height and textures

Queue Q519. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P2.0e (Q14), P3.2e (Q114), P5.18a (not queued), P5.18d (not queued) and P5.18k (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osSetTerrainHeight` | 643 | 13449–13456 | inline | O 548 | High; `ESTATE_MANAGER,ESTATE_OWNER` (197) |
| `osTerrainSetHeight` | 644 | 13459–13466 | inline | O 555 | High; none |
| `osGetTerrainHeight` | 645 | 13469–13474 | inline | O 577 | master switch only |
| `osTerrainGetHeight` | 646 | 13477–13482 | inline | O 583 | master switch only |
| `osTerrainFlush` | 647 | 13487–13494 | inline | O 599 | VeryLow; `ESTATE_MANAGER,ESTATE_OWNER` (112) |
| `osSetTerrainTexture` | 670 | 13757–13764 | Defer | O 4154 | High; `ESTATE_MANAGER,ESTATE_OWNER` (198) |
| `osSetTerrainTextures` | 671 | 13767–13790 | Defer | O 4180 | High, key `osSetTerrainTexture`; `ESTATE_MANAGER,ESTATE_OWNER` (198) |
| `osSetTerrainTextureHeight` | 672 | 13793–13799 | Defer | O 4240 | High; `ESTATE_MANAGER,ESTATE_OWNER` (199) |

Region modules the bodies ask for, directly or through a helper: `ITerrainModule` (`Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs`) and `IEstateModule` (`Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslWorldTests.cs` and `ServiceCallGoldenTests.cs`.

Eight calls, including the two flush-free and flush forms. Oracle: heights at three points, a set past the region, each texture slot and height.

Live: the bot receives `LayerData` after a flush on both servers.

### P4.G15.4 Sun

Queue Q520. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.13 (not queued) and P5.80 (Q569).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osSetRegionSunSettings` | 653 | 13539–13551 | inline | O 1501 | High; `ESTATE_MANAGER,ESTATE_OWNER` (94) |
| `osSetEstateSunSettings` | 654 | 13554–13557 | inline | O 1524 | High; `ESTATE_MANAGER,ESTATE_OWNER` (93) |
| `osGetCurrentSunHour` | 655 | 13560–13565 | inline | O 1548 | master switch only |
| `osGetSunParam` | 656 | 13584 | inline | O 1633 | master switch only |
| `osSunGetParam` | 657 | 13587 | inline | O 1626 | None; none |
| `osSetSunParam` | 658 | 13590–13594 | inline | O 1667 | None; `ESTATE_MANAGER,ESTATE_OWNER` (88) |
| `osSunSetParam` | 659 | 13597–13601 | inline | O 1660 | None; none |

Region modules the bodies ask for, directly or through a helper: `IEnvironmentModule` (`Source/OpenSim.Region.CoreModules/World/LightShare/EnvironmentModule.cs`) and `ISunModule` (no class at the pin). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslWorldTests.cs`.

Seven sun calls. Oracle: each getter and setter with the pin's environment module and a fixed clock.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G15.5 Parcel media, music and SIP

Queue Q521. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review) and P5.71 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osSetParcelMusicURL` | 667 | 13728–13733 | inline | O 2023 | VeryLow; estate form (108) |
| `osSetParcelMediaURL` | 668 | 13736–13741 | inline | O 2031 | VeryLow; estate form (107) |
| `osSetParcelSIPAddress` | 669 | 13744–13754 | inline | O 2039 | VeryLow; estate form (109) |

Region modules the bodies ask for, directly or through a helper: `IVoiceModule` (`Source/OpenSim.Region.OptionalModules/Avatar/Voice/FreeSwitchVoice/FreeSwitchVoiceModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslWorldTests.cs`.

`osSetParcelMediaURL`, `osSetParcelMusicURL` and `osSetParcelSIPAddress`. Oracle: a parcel the owner owns and one it does not, the gate refusal.

Live: the bot receives the parcel media update on both servers.

## 14. `os` drawing

P4.S16 (Q310) at the pin: 31 methods. Rows P4.G16.1 to P4.G16.4, queue Q522 to Q525.

The draw-list calls only build the command string and pass the gate's master switch. They need no region service and can start once Q418 merges. The renderer is Phase 5: P5.61 (draw-command parameters), P5.61a (vector JPEG 2000 and the font), P5.60 (the asset on the face), P5.60a (URL images), P5.60b (blend) and P5.62 (reuse and expiry). The bodies call `IDynamicTextureManager`.

### P4.G16.1 Draw commands

Queue Q522. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253) and Q418 (P4.16a, in review).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osMovePen` | 687 | 13884 | inline | O 1270 | master switch only |
| `osDrawLine` (string, int, int, int, int) | 688 | 13886 | inline | O 1278 | master switch only |
| `osDrawLine` (string, int, int) | 689 | 13888 | inline | O 1286 | master switch only |
| `osDrawText` | 690 | 13890 | inline | O 1294 | master switch only |
| `osDrawEllipse` | 691 | 13892 | inline | O 1302 | master switch only |
| `osDrawFilledEllipse` | 692 | 13894 | inline | O 1310 | master switch only |
| `osDrawRectangle` | 693 | 13896 | inline | O 1318 | master switch only |
| `osDrawFilledRectangle` | 694 | 13898 | inline | O 1326 | master switch only |
| `osDrawFilledPolygon` | 695 | 13908 | inline | O 1334 | master switch only |
| `osDrawPolygon` | 696 | 13910 | inline | O 1351 | master switch only |
| `osDrawImage` | 706 | 13934 | inline | O 1466 | master switch only |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslDrawTests.cs`.

Eleven shape and image commands, both `osDrawLine` forms included. Oracle: each command's string with integer, negative and large arguments.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G16.2 Pen, font and transforms

Queue Q523. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253) and Q418 (P4.16a, in review).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osDrawResetTransform` | 683 | 13876 | inline | O 1238 | master switch only |
| `osDrawRotationTransform` | 684 | 13878 | inline | O 1246 | master switch only |
| `osDrawScaleTransform` | 685 | 13880 | inline | O 1254 | master switch only |
| `osDrawTranslationTransform` | 686 | 13882 | inline | O 1262 | master switch only |
| `osSetFontSize` | 697 | 13912 | inline | O 1368 | master switch only |
| `osSetFontName` | 698 | 13914 | inline | O 1376 | master switch only |
| `osSetPenSize` | 699 | 13916 | inline | O 1384 | master switch only |
| `osSetPenColor` (string, string) | 700 | 13918 | inline | O 1392 | master switch only |
| `osSetPenColor` (string, vector) | 702 | 13920 | inline | O 1392 | master switch only, through `osSetPenColor` |
| `osSetPenColor` (string, vector, float) | 703 | 13923–13928 | inline | O 1422 | master switch only |
| `osSetPenColour` | 704 | 13930 | inline | O 1449 | master switch only |
| `osSetPenCap` | 705 | 13932 | inline | O 1458 | master switch only |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslDrawTests.cs` and `OverloadByTypeTests.cs`.

Twelve state commands, the three `osSetPenColor` forms included. Oracle: each command's string, a colour by name and by vector.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G16.3 Dynamic texture data and string size

Queue Q524. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.60 (not queued), P5.60b (not queued), P5.61 (not queued), P5.61a (not queued) and P5.62 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osSetDynamicTextureData` | 678 | 13843–13844 | inline | O 784 | VeryLow; estate form (103), through `OsslDynamicTextureData` |
| `osSetDynamicTextureDataFace` | 680 | 13857–13858 | inline | O 790 | VeryLow, key `osSetDynamicTextureData`; estate form (103), through `OsslDynamicTextureData` |
| `osSetDynamicTextureDataBlend` | 681 | 13861–13868 | inline | O 819 | VeryLow; estate form (105) |
| `osSetDynamicTextureDataBlendFace` | 682 | 13871–13872 | inline | O 847 | VeryLow; estate form (106), through `OsslDynamicTextureData` |
| `osGetDrawStringSize` | 707 | 13937–13944 | inline | O 1474 | master switch only |

Region modules the bodies ask for, directly or through a helper: `IDynamicTextureManager` (`Source/OpenSim.Region.CoreModules/Scripting/DynamicTexture/DynamicTextureModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DispatchIndexGuardTests.cs`, `OsslDrawPixelTests.cs` and `OsslDrawTests.cs`.

The four `osSetDynamicTextureData*` calls and `osGetDrawStringSize`. Oracle: the texture key, a face, a blend, an alpha, and a string size for each font the pin ships. The image bytes compare under question 1 of the Phase 5 region-features plan.

Live: the bot sees the new texture on the face on both servers.

### P4.G16.4 Dynamic texture URL

Queue Q525. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.60a (not queued) and P5.60b (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osSetDynamicTextureURL` | 675 | 13816–13822 | inline | O 721 | VeryHigh; `ESTATE_MANAGER,ESTATE_OWNER` (216) |
| `osSetDynamicTextureURLBlend` | 676 | 13825–13831 | inline | O 742 | VeryHigh; `ESTATE_MANAGER,ESTATE_OWNER` (217) |
| `osSetDynamicTextureURLBlendFace` | 677 | 13834–13840 | inline | O 763 | VeryHigh; `ESTATE_MANAGER,ESTATE_OWNER` (218) |

Region modules the bodies ask for, directly or through a helper: `IDynamicTextureManager` (`Source/OpenSim.Region.CoreModules/Scripting/DynamicTexture/DynamicTextureModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslDrawTests.cs`.

The three URL forms. Oracle: a reachable image from a local test server, an unreachable URL, the blend.

Live: the bot sees the new texture on the face on both servers.

## 15. `os` NPC

P4.S17 (Q311) at the pin: 26 methods. Rows P4.G17.1 to P4.G17.4, queue Q526 to Q529.

At the pin every `osNpc*` body reaches the bot manager through `NpcMgr()` (`LSLSystemAPI.cs` 14323), and `BotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`) wraps `INPCModule` (154). YEngine's `osNpc*` calls `INPCModule` directly. The Phase 5 region-features plan records the same split. So these rows wait on both: the NPC-module rows P5.41 through P5.44 and the bot rows P5.45 through P5.47c.

### P4.G17.1 Create, remove and list

Queue Q526. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.21 (Q273), P4.19n (Q270), P5.41 (not queued), P5.44 (not queued) and P5.45 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetNPCList` | 481 | 12165–12174 | inline | O 4051 | None; estate form (84) |
| `osIsNpc` | 537 | 14369–14373 | inline | O 2871 | master switch only |
| `osNpcCreate` (string, string, vector, string) | 538 | 14376–14380 | Defer | O 2886 | High; estate form (171) |
| `osNpcCreate` (string, string, vector, string, int) | 539 | 14383–14388 | Defer | O 2900 | High; estate form (171) |
| `osNpcGetOwner` | 543 | 14414–14420 | inline | O 3098 | None; estate form (87) |
| `osNpcRemove` | 558 | 14530–14535 | inline | O 3385 | High; estate form (178) |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BotDetectTests.cs`, `ListenSaveTests.cs`, `OsslMiscRowTests.cs`, `OsslNpcTests.cs` and `ServiceCallGoldenTests.cs`.

Both `osNpcCreate` forms, `osNpcRemove`, `osIsNpc`, `osGetNPCList` and `osNpcGetOwner`. Oracle: create with each option bit, remove by the owner and by another, the list.

Live: the bot sees the NPC arrive and leave on both servers.

### P4.G17.2 Appearance and profile

Queue Q527. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.47a (not queued) and P5.47c (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osNpcSaveAppearance` (string, string) | 540 | 14391–14395 | inline | O 3038 | High; estate form (179) |
| `osNpcSaveAppearance` (string, string, int) | 541 | 14398–14402 | inline | O 3043 | High; estate form (179) |
| `osNpcLoadAppearance` | 542 | 14405–14411 | inline | O 3068 | High; estate form (174) |
| `osNpcSetProfileAbout` | 550 | 14469–14474 | inline | O 3237 | Low; estate form (125) |
| `osNpcSetProfileImage` | 551 | 14477–14484 | inline | O 3255 | Low; estate form (126) |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). No test in `Tests/InWorldz.Phlox.Tests` names these functions.

Save and load appearance and the two profile setters. Oracle: a save to a notecard, a load from it, a missing notecard.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G17.3 Movement

Queue Q528. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.42 (not queued), P5.46 (not queued) and P5.46a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osNpcGetPos` | 544 | 14423–14428 | inline | O 3118 | High; estate form (172) |
| `osNpcMoveTo` | 545 | 14431–14435 | inline | O 3140 | High; estate form (175) |
| `osNpcMoveToTarget` | 546 | 14438–14442 | inline | O 3157 | High; estate form (176) |
| `osNpcGetRot` | 547 | 14445–14450 | inline | O 3180 | High; estate form (173) |
| `osNpcSetRot` | 548 | 14453–14458 | inline | O 3202 | High; estate form (182) |
| `osNpcStopMoveToTarget` | 549 | 14461–14466 | inline | O 3221 | High; estate form (187) |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslNpcTests.cs`.

Move to, move to target with each option, stop, and the pose getters and setter. Oracle: each call on the bot manager's fixed region.

Live: the bot sees the NPC move on both servers.

### P4.G17.4 Chat, sit, animation and touch

Queue Q529. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.42 (not queued), P5.43 (not queued), P5.47 (not queued) and P5.47a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osNpcSay` (string, string) | 552 | 14487–14490 | inline | O 3280 | High; estate form (180), through `osNpcSay` |
| `osNpcSay` (string, int, string) | 553 | 14493–14497 | inline | O 3285 | High; estate form (180) |
| `osNpcShout` | 554 | 14500–14504 | inline | O 3335 | High; estate form (183) |
| `osNpcWhisper` | 555 | 14507–14511 | inline | O 3480 | High; estate form (189) |
| `osNpcSit` | 556 | 14514–14519 | inline | O 3353 | High; estate form (184) |
| `osNpcStand` | 557 | 14522–14527 | inline | O 3369 | High; estate form (185) |
| `osNpcPlayAnimation` | 559 | 14538–14547 | inline | O 3405 | High; estate form (177) |
| `osNpcStopAnimation` | 560 | 14550–14559 | inline | O 3444 | High; estate form (186) |
| `osNpcTouch` | 561 | 14562–14575 | inline | O 3496 | High; estate form (188) |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslNpcTests.cs`.

Say (both), shout, whisper, sit, stand, play and stop animation, and touch. Oracle: each call, a sit on a missing object, a touch that posts `touch_start`.

Live: the bot hears the NPC's chat on both servers.

## 16. `os` physics, wind and health

P4.S18 (Q312) at the pin: 22 methods. Rows P4.G18.1 to P4.G18.5, queue Q530 to Q534.

Volume detect is P3.40 (done). The engine name is a fixed string at the pin. The inertia overrides, avatar speed and float-on-water are the Phase 3 rows P3.86 to P3.88 (Q573 to Q575), health and damage are P5.82 (Q572) and wind is the module row P5.81 (Q570); questions 1 to 3 were answered on 9 December 2026 (section 24).

### P4.G18.1 Inertia

Queue Q530. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P3.5 (Q118) and the inertia row P3.86 (Q573).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetInertiaData` | 479 | 12143–12162 | inline | O 4790 | master switch only |
| `osSetInertia` | 580 | 12791–12798 | inline | O 4833 | master switch only |
| `osSetInertiaAsBox` | 581 | 12801–12808 | inline | O 4871 | master switch only |
| `osSetInertiaAsSphere` | 582 | 12811–12818 | inline | O 4911 | master switch only |
| `osSetInertiaAsCylinder` | 583 | 12821–12831 | inline | O 4946 | master switch only |
| `osClearInertia` | 584 | 12834–12840 | inline | O 4982 | master switch only |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslMiscRowTests.cs`.

Six calls. Oracle: each set and the data read back on a physical prim, and a clear.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G18.2 Volume detect and engine name

Queue Q531. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review) and P3.40 (Q121).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetPhysicsEngineType` | 438 | 11829–11835 | inline | O 2105 | no `OsslCheck` |
| `osGetPhysicsEngineName` | 439 | 11838–11843 | inline | O 2129 | master switch only |
| `osCheckODE` | 505 | 12317–12321 | inline | O 2091 | master switch only |
| `osVolumeDetect` | 572 | 12696–12701 | inline | O 4768 | master switch only |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslInfoFunctionsTests.cs` and `OsslPureHelpersTests.cs`.

`osVolumeDetect`, `osGetPhysicsEngineName`, `osGetPhysicsEngineType` and `osCheckODE`. Oracle: the strings the pin returns with Jolt loaded, volume detect on and off.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G18.3 Health and damage

Queue Q532. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.21 (Q273), P4.19n (Q270), P4.G8.11 (Q474) and P5.82 (Q572).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetHealth` | 442 | 11865–11871 | inline | O 3812 | None; none |
| `osCauseDamage` | 629 | 13277–13290 | RunAsync | O 3827 | High; estate form (152) |
| `osCauseHealing` | 630 | 13293–13300 | inline | O 3863 | High; estate form (153) |
| `osSetHealth` | 631 | 13306–13319 | RunAsync | O 3883 | High; estate form (154) |
| `osSetHealRate` | 632 | 13322–13328 | inline | O 3903 | High; estate form (155) |
| `osGetHealRate` | 721 | 14109–14114 | inline | O 3917 | None; none |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslAgentTests.cs`, `OsslInfoFunctionsTests.cs` and `OsslReadOnlyTests.cs`.

Six calls. Oracle: damage, healing and the heal rate on an avatar in a damage-enabled region, the gate refusal.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G18.4 Speed and float on water

Queue Q533. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P3.13b (Q145), P3.87 (Q574) and P3.88 (Q575).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osSetSpeed` | 568 | 12663–12669 | inline | O 3744 | Moderate; estate form (146) |
| `osSetOwnerSpeed` | 569 | 12672–12678 | inline | O 3756 | Moderate; estate form (147) |
| `osSetPrimFloatOnWater` | 571 | 12689–12693 | inline | O 889 | VeryLow; `true` (110) |

No test in `Tests/InWorldz.Phlox.Tests` names these functions.

`osSetSpeed`, `osSetOwnerSpeed` and `osSetPrimFloatOnWater`. Oracle: each call and the backend command it sends.

Live: the bot walks faster after `osSetOwnerSpeed` on both servers.

### P4.G18.5 Wind parameters

Queue Q534. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.G7.11 (Q463) and the wind module row P5.81 (Q570).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osWindActiveModelPluginName` | 660 | 13604–13608 | inline | O 1679 | None; none |
| `osSetWindParam` | 661 | 13611–13620 | inline | O 1692 | VeryLow; estate form (111) |
| `osGetWindParam` | 662 | 13623–13629 | inline | O 1772 | VeryLow; `true` (100) |

Region modules the bodies ask for, directly or through a helper: `IWindModule` (`Source/OpenSim.Region.CoreModules/World/Wind/WindModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslWorldTests.cs` and `WindVolumeFunctionTests.cs`.

`osSetWindParam`, `osGetWindParam` and `osWindActiveModelPluginName`. Oracle: each parameter of the pin's default wind model.

Live: none. Nothing on this row reaches a viewer or another server.

## 17. Remaining inventory names

P4.S19 (Q313) at the pin: 16 methods. Rows P4.G19.1 to P4.G19.3, queue Q535 to Q537.

The notecard reads are P4.F3.12. The task inventory is on the part (P2.4a2). `osMakeNotecard` writes an asset and an item and is `Defer`.

### P4.G19.1 Inventory names and keys

Queue Q535. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review) and P2.4a2 (Q54).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetInventoryLastOwner` | 740 | 14229–14234 | inline | O 5600 | no `OsslCheck` |
| `osGetInventoryItemKey` | 741 | 14236–14240 | inline | O 5614 | no `OsslCheck` |
| `osGetInventoryName` | 742 | 14242–14246 | inline | O 5630 | no `OsslCheck` |
| `osGetInventoryDesc` | 743 | 14248 | inline | O 5653 | no `OsslCheck` |
| `osGetInventoryItemKeys` | 744 | 14250–14257 | inline | O 5737 | no `OsslCheck` |
| `osGetInventoryNames` | 745 | 14259–14266 | inline | O 5776 | no `OsslCheck` |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslReadOnlyTests.cs`.

Six getters on the script's prim. Oracle: by name and by key, a missing name, the key lists in order.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G19.2 Link inventory

Queue Q536. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P2.4a2 (Q54) and P2.9a (Q74).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osRemoveLinkInventory` | 483 | 12177–12185 | inline | O 5810 | master switch only |
| `osGetLinkInventoryName` | 746 | 14268–14273 | inline | O 5639 | no `OsslCheck` |
| `osGetLinkInventoryDesc` | 747 | 14275 | inline | O 5662 | no `OsslCheck` |
| `osGetLinkInventoryKey` | 748 | 14277–14283 | inline | O 5675 | no `OsslCheck` |
| `osGetLinkInventoryKeys` | 749 | 14285–14293 | inline | O 5695 | no `OsslCheck` |
| `osGetLinkInventoryItemKey` | 750 | 14295–14299 | inline | O 5717 | no `OsslCheck` |
| `osGetLinkInventoryItemKeys` | 751 | 14301–14309 | inline | O 5754 | no `OsslCheck` |
| `osGetLinkInventoryNames` | 752 | 14311–14319 | inline | O 5791 | no `OsslCheck` |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslMiscRowTests.cs` and `OsslReadOnlyTests.cs`.

Seven getters on a link and `osRemoveLinkInventory`. Oracle: a child prim, a link number past the count, a remove and the list after it.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G19.3 Make a notecard

Queue Q537. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.21 (Q273), P4.19n (Q270), P2.4a2 (Q54) and P2.9a (Q74).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osMakeNotecard` (string, string) | 491 | 12213–12217 | Defer | O 2239 | High; estate form (167) |
| `osMakeNotecard` (string, list) | 493 | 12220–12227 | Defer | O 2239 | High; estate form (167) |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DispatchIndexGuardTests.cs`, `NotecardReaderTests.cs`, `OsMakeNotecardTests.cs` and `YEngineOsslSettingsTests.cs`.

Both `osMakeNotecard` forms. Oracle: a string and a list, a name already used, the notecard text read back.

Live: the notecard is in the prim after a save and a reopen on both servers.

## 18. `os` sound

P4.S20 (Q314) at the pin: 13 methods. Rows P4.G20.1 to P4.G20.2, queue Q538 to Q539.

The same sound module rows as group G10.

### P4.G20.1 Play, loop and stop on a link

Queue Q538. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.73 (not queued) and P5.73a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osPreloadSound` | 477 | 12128–12137 | inline | O 5236 | master switch only |
| `osPlaySound` | 591 | 12897 | inline | O 5116 | no `OsslCheck` |
| `osLoopSound` | 592 | 12899 | inline | O 5133 | no `OsslCheck` |
| `osLoopSoundMaster` | 593 | 12901 | inline | O 5149 | no `OsslCheck` |
| `osLoopSoundSlave` | 594 | 12903 | inline | O 5165 | no `OsslCheck` |
| `osPlaySoundSlave` | 595 | 12905 | inline | O 5179 | no `OsslCheck` |
| `osStopSound` | 598 | 12918–12923 | inline | O 5223 | no `OsslCheck` |

Region modules the bodies ask for, directly or through a helper: `ISoundModule` (`Source/OpenSim.Region.CoreModules/World/Sound/SoundModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslMiscRowTests.cs`.

Seven calls. Oracle: a link number, `LINK_SET`, a missing sound.

Live: the bot receives the sound packets on both servers.

### P4.G20.2 Trigger, volume, radius and collision sound

Queue Q539. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P5.72 (not queued), P5.72a (not queued) and P5.73 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osAdjustSoundVolume` | 589 | 12883 | inline | O 5103 | no `OsslCheck` |
| `osSetSoundRadius` | 590 | 12885 | inline | O 5109 | no `OsslCheck` |
| `osTriggerSound` | 596 | 12907 | inline | O 5193 | no `OsslCheck` |
| `osTriggerSoundLimited` | 597 | 12909–12916 | inline | O 5207 | no `OsslCheck` |
| `osTriggerSoundAtPos` | 599 | 12925–12932 | inline | O 5253 | no `OsslCheck` |
| `osCollisionSound` | 600 | 12934–12950 | inline | O 4736 | master switch only |

Region modules the bodies ask for, directly or through a helper: `ISoundModule` (`Source/OpenSim.Region.CoreModules/World/Sound/SoundModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslSideEffectTests.cs`.

Six calls, including `osTriggerSoundAtPos`. Oracle: each call, a position off the region.

Live: the bot receives `SoundTrigger` on both servers.

## 19. `os` object, prim, sit, particles and script engine

P4.S21 (Q315) at the pin: 36 methods. Rows P4.G21.1 to P4.G21.4, queue Q540 to Q543.

These follow the `ll` rows they share bodies with: prim params (P4.G12.7a through P4.G12.7d), link (P4.G12.10), sit (P3.78, P3.79), particles (P4.G12.9), die (P4.G12.11) and rez (P4.G6.4). The engine name and switch follow question 4's answer (section 24, answered 9 December 2026): the pin's Phlox answer.

### P4.G21.1 Prim params and projection

Queue Q540. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.G12.7a (Q501), P4.G12.7b (Q502), P4.G12.7c (Q503) and P4.G12.7d (Q504).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osSetRot` | 563 | 12620–12628 | inline | O 701 | VeryHigh; `false` (219) |
| `osSetPrimitiveParams` | 573 | 12704–12711 | inline | O 3940 | master switch only |
| `osGetPrimitiveParams` | 574 | 12714–12721 | inline | O 3932 | master switch only |
| `osGetLinkPrimitiveParams` | 575 | 12724–12728 | inline | O 2818 | High; estate form (162) |
| `osSetProjectionParams` (int, string, float, float, float) | 576 | 12755–12756 | inline | O 3951 | no `OsslCheck` |
| `osSetProjectionParams` (int, int, string, float, float, float) | 577 | 12759–12764 | inline | O 3959 | no `OsslCheck` |
| `osSetProjectionParams` (string, int, string, float, float, float) | 579 | 12771–12781 | inline | O 3959 | no `OsslCheck` |
| `osGetLinkColor` | 728 | 14154–14159 | inline | O 6729 | no `OsslCheck` |

Region modules the bodies ask for, directly or through a helper: `IMaterialsModule` (`Source/OpenSim.Region.OptionalModules/Materials/MaterialsModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslReadOnlyTests.cs`, `OsslSideEffectTests.cs`, `OverloadByTypeTests.cs`, `StoppedScriptResetTests.cs`, `TerminatedScriptStaysStoppedTests.cs` and `YEngineScriptControlOfPhloxTests.cs`.

`osSetPrimitiveParams`, `osGetPrimitiveParams`, `osGetLinkPrimitiveParams`, the three `osSetProjectionParams` forms, `osGetLinkColor` and `osSetRot`. Oracle: each call on another prim by key, the shipped `false` line on `osSetRot`.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G21.2 Forced link and counts

Queue Q541. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review) and P4.G12.10 (Q507).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osForceCreateLink` | 564 | 12631–12635 | inline | O 2847 | VeryLow; estate form (159) |
| `osForceBreakLink` | 565 | 12638–12642 | inline | O 2855 | VeryLow; estate form (99) |
| `osForceBreakAllLinks` | 566 | 12645–12649 | inline | O 2863 | VeryLow; estate form (98) |
| `osGetLinkNumber` | 715 | 14038–14044 | inline | O 5065 | master switch only |
| `osGetPrimCount` () | 733 | 14183 | inline | O 6647 | no `OsslCheck` |
| `osGetPrimCount` (string) | 734 | 14186–14190 | inline | O 6652 | no `OsslCheck` |
| `osGetSittingAvatarsCount` () | 735 | 14193 | inline | O 6660 | no `OsslCheck` |
| `osGetSittingAvatarsCount` (string) | 736 | 14196–14200 | inline | O 6665 | no `OsslCheck` |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CreateLinkOrderTests.cs`, `NumbersFormattingTests.cs`, `OsslReadOnlyTests.cs` and `OsslSideEffectTests.cs`.

Forced link, break and break-all, link number, prim count and sitting count (both forms each). Oracle: each call, and the counts with an avatar seated.

Live: the bot sees the linkset change on both servers.

### P4.G21.3 Sit ranges and stand targets

Queue Q542. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P3.78 (Q198) and P3.79 (Q199).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetSitTargetPos` | 453 | 11930 | inline | O 6072 | no `OsslCheck` |
| `osGetSitTargetRot` | 455 | 11933 | inline | O 6077 | no `OsslCheck` |
| `osSetSitActiveRange` | 585 | 12843–12848 | inline | O 6082 | no `OsslCheck` |
| `osSetLinkSitActiveRange` | 586 | 12851–12859 | inline | O 6095 | no `OsslCheck` |
| `osSetStandTarget` | 587 | 12862–12868 | inline | O 6138 | no `OsslCheck` |
| `osSetLinkStandTarget` | 588 | 12871–12879 | inline | O 6147 | no `OsslCheck` |
| `osGetSitActiveRange` | 729 | 14162 | inline | O 6119 | no `OsslCheck` |
| `osGetLinkSitActiveRange` | 730 | 14165–14170 | inline | O 6124 | no `OsslCheck` |
| `osGetStandTarget` | 731 | 14173 | inline | O 6171 | no `OsslCheck` |
| `osGetLinkStandTarget` | 732 | 14176–14180 | inline | O 6176 | no `OsslCheck` |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslMiscRowTests.cs`, `OsslReadOnlyTests.cs` and `OsslSideEffectTests.cs`.

Ten getters and setters. Oracle: each on the root and on a link, and a sit attempt outside the range.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G21.4 Particles, die, teleport object and script engine

Queue Q543. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review), P4.11 (Q245), P4.G12.9 (Q506), P4.G12.11 (Q508), P4.G6.4 (Q450) and P4.G9.3 (Q477). Question 4 is answered (section 24): the row follows the pin's Phlox answer.

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetScriptEngineName` | 443 | 11874–11880 | inline | O 2062 | High; `true` (165) |
| `osParticleSystem` | 473 | 12112–12117 | inline | O 6405 | master switch only |
| `osLinkParticleSystem` | 475 | 12120–12125 | inline | O 6411 | master switch only |
| `osTeleportObject` | 567 | 12652–12660 | inline | O 5040 | Severe; estate form (226) |
| `osSetScriptEngine` | 603 | 12989–13005 | Defer | O 4276 | High; estate form (158) |
| `osResetAllScripts` | 609 | 13061–13076 | inline | O 6027 | no `OsslCheck` |
| `osClearObjectAnimations` | 613 | 13120 | inline | O 6190 | no `OsslCheck` |
| `osDie` | 635 | 13356–13366 | inline | O 2199 | Low; estate form (127) |
| `osGetRezzingObject` | 716 | 14047–14053 | inline | O 4547 | None; none |
| `osGetLastChangedEventKey` | 727 | 14151 | inline | O 5987 | no `OsslCheck` |

Region modules the bodies ask for, directly or through a helper: `IUrlModule` (`Source/OpenSim.Region.CoreModules/Scripting/LSLHttp/UrlModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `CrossEngineScriptControlTests.cs`, `DispatchIndexGuardTests.cs`, `EngineSwitchStartsFreshTests.cs`, `OsslAgentTests.cs`, `OsslMiscRowTests.cs`, `OsslReadOnlyTests.cs`, `OsslSideEffectTests.cs`, `SetScriptEngineFunctionTests.cs` and `YEngineScriptControlOfPhloxTests.cs`.

Ten calls. Oracle: each call with the shipped gate; the engine name and switch record what the pin returns with Phlox and YEngine loaded.

Live: none. Nothing on this row reaches a viewer or another server.

## 20. `os` grid and simulator queries

P4.S22 (Q316) at the pin: 11 methods. Rows P4.G22.1 to P4.G22.2, queue Q544 to Q545.

Grid names and URIs come from the region's `[GridInfo]` and hypergrid settings. Stats are P4.17. The version string follows question 5's answer (section 24, answered 9 December 2026): Ferroan's own version in the pin's layout.

### P4.G22.1 Grid names and URIs

Queue Q544. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253) and Q418 (P4.16a, in review).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetGridName` | 427 | 11753 | inline | O 2643 | no `OsslCheck` |
| `osGetGridNick` | 428 | 11756 | inline | O 2638 | no `OsslCheck` |
| `osGetGridHomeURI` | 429 | 11759–11763 | inline | O 2664 | Moderate; estate form (136) |
| `osGetGridLoginURI` | 430 | 11766–11770 | inline | O 2648 | Moderate; estate form (137) |
| `osGetGridGatekeeperURI` | 431 | 11773–11777 | inline | O 2671 | Moderate; estate form (135) |
| `osGetGridCustom` | 432 | 11780–11785 | inline | O 2678 | Moderate; estate form (134) |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `GetEnvProductKeysTests.cs` and `OsslInfoFunctionsTests.cs`.

Six getters. Oracle: the shipped `[GridInfo]` values and a custom key, present and absent.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G22.2 Simulator version, memory, stats and console

Queue Q545. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review) and P4.17 (Q254). Question 5 is answered (section 24): Ferroan's own version string in the pin's layout.

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetRegionStats` | 434 | 11796–11803 | inline | O 3689 | Moderate; estate form (141) |
| `osGetSimulatorVersion` | 435 | 11806–11810 | inline | O 2143 | High; `true` (166) |
| `osGetSimulatorMemory` | 440 | 11846–11852 | inline | O 3714 | Moderate; estate form (142) |
| `osGetSimulatorMemoryKB` | 441 | 11855–11862 | inline | O 3728 | Moderate; estate form (143) |
| `osConsoleCommand` | 615 | 13133–13139 | inline | O 875 | Severe; `false` (223) |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ThrownSyscallStaysDeadTests.cs`.

`osGetRegionStats`, `osGetSimulatorVersion`, both memory getters and `osConsoleCommand` (shipped `false`). Oracle: the list layout of the stats, the refusal of the console command, and the types of the memory values. The values themselves are not compared.

Live: none. Nothing on this row reaches a viewer or another server.

## 21. `os` time and creation stamps

P4.S23 (Q317) at the pin: 8 methods. Rows P4.G23.1 to P4.G23.2, queue Q546 to Q547.

The creation stamps are the region settings P2.4c loads and the OAR load writes (P2.0e4.7). The apparent-time calls ask for `IEnvironmentModule`, and its Ferroan row is P5.80 (Q569) (question 1, answered 9 December 2026).

### P4.G23.1 Creation stamps and Pacific wall clock

Queue Q546. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review) and P2.4c (Q56).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osLoadedCreationDate` | 457 | 11936–11940 | inline | O 2784 | Low; estate form (119) |
| `osLoadedCreationTime` | 459 | 11943–11947 | inline | O 2791 | Low; estate form (121) |
| `osLoadedCreationID` | 461 | 11950–11954 | inline | O 2798 | Low; estate form (120) |
| `osGetPSTWallclock` | 726 | 14144–14148 | inline | O 5996 | no `OsslCheck` |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslMiscRowTests.cs` and `OsslReadOnlyTests.cs`.

`osLoadedCreationDate`, `osLoadedCreationTime`, `osLoadedCreationID` and `osGetPSTWallclock`. Oracle: a region with stamps and one without, and the wall clock at a fixed clock across the daylight change.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G23.2 Apparent time

Queue Q547. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.16 (Q253), Q418 (P4.16a, in review) and P4.G7.9 (Q461).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `osGetApparentTime` | 722 | 14127 | inline | O 1559 | master switch only |
| `osGetApparentTimeString` | 723 | 14129 | inline | O 1591 | master switch only |
| `osGetApparentRegionTime` | 724 | 14131 | inline | O 1602 | master switch only |
| `osGetApparentRegionTimeString` | 725 | 14133 | inline | O 1613 | master switch only |

Region modules the bodies ask for, directly or through a helper: `IEnvironmentModule` (`Source/OpenSim.Region.CoreModules/World/LightShare/EnvironmentModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslReadOnlyTests.cs`.

Four calls. Oracle: each at three fixed clocks with the pin's environment module.

Live: none. Nothing on this row reaches a viewer or another server.

## 22. `bot`

P4.S26 (Q320) at the pin: 58 methods. Rows P4.G26.0 to P4.G26.8, queue Q548 to Q556.

Q418 routes `os*` and `iw*` and leaves the `bot` table out (`docs/found/Q418.md` on that branch). P4.G26.0 adds it. The bodies are the bot manager, Phase 5: P5.45 (session), P5.45a and P5.45b (persistence), P5.46 and P5.46a (movement), P5.47 (chat, IM, sit, stand, touch), P5.47a (give, animation, profile), P5.47b (path events and collision registration) and P5.47c (outfits and tags). YEngine declares none of these names, so the Phlox harness is the only recording.

### P4.G26.0 Route the `bot` table

Queue Q548. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and Q418 (P4.16a, in review).

Functions: none bound here; the 58 `bot*` declarations on `ISystemAPI.cs` 827 onward.

Extends Q418's generated declarations to the 58 `bot*` names on `ISystemAPI.cs`, routed to the SLua `bot` table, with Q418's placeholder answer until each row binds its bodies. Oracle: the Phlox compiler's verdict on one call of each arity, compared with Ferroan's compile.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G26.1 Create, remove and identity

Queue Q549. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P4.21 (Q273), P4.19n (Q270) and P5.45 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botCreateBot` | 827 | 18558–18582 | RunAsync | — | — |
| `botRemoveBot` | 832 | 18584–18601 | RunAsync | — | — |
| `botGetOwner` | 843 | 18603–18612 | inline | — | — |
| `botIsBot` | 844 | 18614–18623 | inline | — | — |
| `botGetPos` | 847 | 18936–18945 | inline | — | — |
| `botGetName` | 848 | 18625–18634 | inline | — | — |
| `botChangeOwner` | 852 | 18637 | inline | — | — |
| `botGetAllBotsInRegion` | 853 | 18639–18646 | inline | — | — |
| `botGetAllMyBotsInRegion` | 854 | 18648–18655 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AsyncReturnGuardTests.cs`, `BotNavigationTimeoutTests.cs`, `BotUpdateEventTests.cs`, `BotWanderUpdateTests.cs`, `DispatchIndexGuardTests.cs`, `HalcyonChecksTests.cs`, `OsslNpcTests.cs` and `SyscallSingleReturnTests.cs`.

Nine calls. Oracle: create with an outfit and without, remove by the owner and by another, the region lists.

Live: the bot sees the scripted bot arrive and leave on both servers.

### P4.G26.2 Persistence

Queue Q550. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P5.45a (not queued) and P5.45b (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botSetPersistent` | 1109 | 22412–22422 | inline | — | — |
| `botRemovePersistent` | 1110 | 22425–22434 | inline | — | — |
| `botIsPersistent` | 1111 | 22437–22446 | inline | — | — |
| `botGetPersistentData` | 1112 | 22449–22458 | inline | — | — |
| `botSetPersistentData` | 1113 | 22461–22470 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). No test in `Tests/InWorldz.Phlox.Tests` names these functions.

Five calls. Oracle: set, read and remove persistent data, and the flag across a region restart in the harness.

Live: the scripted bot comes back after a restart on both servers.

### P4.G26.3 Tags

Queue Q551. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P4.21 (Q273), P4.19n (Q270) and P5.47c (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botAddTag` | 828 | 19416–19424 | inline | — | — |
| `botRemoveTag` | 829 | 19426–19434 | inline | — | — |
| `botGetBotsWithTag` | 830 | 19458–19469 | inline | — | — |
| `botRemoveBotsWithTag` | 831 | 19471–19485 | RunAsync | — | — |
| `botHasTag` | 912 | 19436–19445 | inline | — | — |
| `botGetBotTags` | 913 | 19447–19456 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `OsslNpcTests.cs`.

Six calls. Oracle: add, remove, list and remove-by-tag.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G26.4 Outfits

Queue Q552. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P4.21 (Q273), P4.19n (Q270) and P5.47c (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botSetOutfit` | 871 | 18747–18766 | RunAsync | — | — |
| `botRemoveOutfit` | 872 | 18768–18782 | RunAsync | — | — |
| `botChangeOutfit` | 873 | 18784–18806 | RunAsync | — | — |
| `botGetBotOutfits` | 874 | 18808–18826 | RunAsync | — | — |
| `botSearchBotOutfits` | 903 | 18828–18860 | RunAsync | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AsyncReturnGuardTests.cs`.

Five calls, all `RunAsync`. Oracle: save, change, list, search and remove.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G26.5 Movement

Queue Q553. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P5.46 (not queued) and P5.46a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botPauseMovement` | 833 | 18906–18914 | inline | — | — |
| `botResumeMovement` | 834 | 18916–18924 | inline | — | — |
| `botSetMovementSpeed` | 846 | 18926–18934 | inline | — | — |
| `botTeleportTo` | 851 | 18947–18955 | inline | — | — |
| `botFollowAvatar` | 855 | 18967–19006 | inline | — | — |
| `botStopMovement` | 856 | 19008–19016 | inline | — | — |
| `botSetNavigationPoints` | 857 | 19018–19067 | inline | — | — |
| `botSetRotation` | 861 | 18957–18965 | inline | — | — |
| `botWanderWithin` | 875 | 19077–19100 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BotFollowTests.cs`, `BotNavigationArgsTests.cs`, `BotNavigationTimeoutTests.cs`, `BotNavigationWaitTests.cs`, `BotUpdateEventTests.cs`, `BotWanderUpdateTests.cs` and `ErrorPauseTests.cs`.

Nine calls. Oracle: each call, and the `bot_update` events the movement posts.

Live: the bot sees the scripted bot move on both servers.

### P4.G26.6 Chat, IM, typing, listen and link message

Queue Q554. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P4.21 (Q273), P4.19n (Q270), P5.47 (not queued), P4.30 (Q331), P4.7 (Q241) and P4.9 (Q243).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botWhisper` | 835 | 19136–19145 | inline | — | — |
| `botSay` | 836 | 19147–19156 | inline | — | — |
| `botShout` | 837 | 19158–19167 | inline | — | — |
| `botStartTyping` | 838 | 19169–19178 | inline | — | — |
| `botStopTyping` | 839 | 19180–19189 | inline | — | — |
| `botSendInstantMessage` | 840 | 19191–19211 | RunAsync | — | — |
| `botListen` | 867 | 19352–19368 | inline | — | — |
| `botMessageLinked` | 876 | 19370–19412 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AntiAbuseSlowdownTests.cs`, `BotDetectTests.cs`, `CrossEngineEventsTests.cs` and `ListenSaveTests.cs`.

Eight calls. Oracle: each call, the listen it opens, and the link message it sends.

Live: the bot hears the scripted bot on both servers.

### P4.G26.7 Sit, stand, touch, animation and give

Queue Q555. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P4.21 (Q273), P4.19n (Q270), P5.47 (not queued) and P5.47a (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botSitObject` | 841 | 19215–19227 | inline | — | — |
| `botStandUp` | 842 | 19229–19238 | inline | — | — |
| `botTouchObject` | 845 | 19240–19252 | inline | — | — |
| `botStartAnimation` | 849 | 19104–19117 | inline | — | — |
| `botStopAnimation` | 850 | 19119–19132 | inline | — | — |
| `botGiveInventory` | 862 | 19254–19307 | RunAsync | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AnimationAttachRulesTests.cs`, `AntiAbuseSlowdownTests.cs` and `BotNavigationArgsTests.cs`.

Six calls. Oracle: each call, a sit on a missing object, the `touch_start` the touch posts.

Live: the bot sees the scripted bot sit and animate on both servers.

### P4.G26.8 Profile, events and sensors

Queue Q556. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), P4.G26.0 (Q548), P5.47a (not queued), P5.47b (not queued) and P4.8 (Q242).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `botRegisterForNavigationEvents` | 858 | 18864–18872 | inline | — | — |
| `botSetProfile` | 859 | 18659–18670 | inline | — | — |
| `botSensor` | 863 | 19311–19327 | inline | — | — |
| `botSensorRepeat` | 864 | 19329–19345 | inline | — | — |
| `botSensorRemove` | 865 | 19347–19350 | inline | — | — |
| `botRegisterForCollisionEvents` | 868 | 18884–18892 | inline | — | — |
| `botDeregisterFromCollisionEvents` | 869 | 18894–18902 | inline | — | — |
| `botDeregisterFromNavigationEvents` | 870 | 18874–18882 | inline | — | — |
| `botSetProfileParams` | 877 | 18672–18706 | inline | — | — |
| `botGetProfileParams` | 878 | 18708–18743 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBotManager` (`Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `BotDetectTests.cs`, `BotFollowTests.cs`, `BotProfileParamsTests.cs`, `BotUpdateEventTests.cs` and `EngineSwitchKeepsSharedResourcesTests.cs`.

Ten calls. Oracle: profile parameters, the registration calls and the events they enable, and the bot sensor with its repeat and remove.

Live: none. Nothing on this row reaches a viewer or another server.

## 23. The remaining `iw*` names

P4.S27 (Q321) at the pin: 57 methods. Rows P4.G27.1 to P4.G27.11, queue Q557 to Q567.

Q418 routes the `iw` table. The pure `iw*` calls are on P4.F1 and P4.F2 and the notecard reads on P4.F3.11. Most rows below share a body with an `ll` row of this plan and wait on it.

### P4.G27.1 Link inventory getters

Queue Q557. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review) and P2.4a2 (Q54).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwGetLinkInventoryNumber` | 410 | 5972–5980 | inline | — | — |
| `iwGetLinkInventoryType` | 411 | 5981–5988 | inline | — | — |
| `iwGetLinkInventoryPermMask` | 412 | 5993–6012 | inline | — | — |
| `iwGetLinkInventoryName` | 413 | 6014–6015 | inline | — | — |
| `iwGetLinkInventoryKey` | 414 | 6016–6026 | inline | — | — |
| `iwGetLinkInventoryCreator` | 415 | 6031–6042 | inline | — | — |
| `iwGetLastOwner` | 754 | 5125 | inline | — | — |
| `iwGetLinkInventoryDesc` | 765 | 6258–6265 | inline | — | — |
| `iwGetLinkInventoryLastOwner` | 767 | 6266–6273 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `HalcyonChecksTests.cs`, `LinkInventoryOrderTests.cs` and `TextureKeyPrivacyTests.cs`.

Nine getters, `iwGetLastOwner` included. Oracle: a child prim, a link number past the count, each type.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.2 Inventory and link search, and link inventory remove

Queue Q558. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review), P2.4a2 (Q54) and P2.9a (Q74).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwRemoveLinkInventory` | 755 | 6043–6063 | inline | — | — |
| `iwSearchInventory` | 898 | 5954–5957 | inline | — | — |
| `iwSearchLinkInventory` | 899 | 5958–5971 | inline | — | — |
| `iwSearchLinksByName` | 910 | 18492–18511 | inline | — | — |
| `iwSearchLinksByDesc` | 911 | 18512–18531 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `ErrorPauseTests.cs`, `InventoryLockReentryTests.cs` and `LinkInventoryOrderTests.cs`.

Five calls. Oracle: each search mode, a pattern that matches nothing, a remove and the list after it.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.3 Give and deliver

Queue Q559. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review) and P4.G6.3 (Q449).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwGiveLinkInventory` | 756 | 6064–6069 | RunAsync | — | — |
| `iwGiveLinkInventoryList` | 757 | 6232–6257 | RunAsync | — | — |
| `iwDeliverInventory` | 916 | 6280–6285 | RunAsync | — | — |
| `iwDeliverInventoryList` | 917 | 6293–6298 | RunAsync | — | — |

Region modules the bodies ask for, directly or through a helper: `IMessageTransferModule` (`Source/OpenSim.Region.CoreModules/Avatar/InstantMessage/HGMessageTransferModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/InstantMessage/MessageTransferModule.cs`) and `IMuteListService` (`Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/MuteList/LocalMuteListServiceConnector.cs`, `Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/MuteList/RemoteMuteListServiceConnector.cs`, `Source/OpenSim.Services.Connectors/MuteList/MuteListServicesConnector.cs`, `Source/OpenSim.Services.MuteListService/MuteListService.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AsyncReturnGuardTests.cs`, `GiveDelaysAndNoticesTests.cs`, `GiveListAllOrNoneTests.cs`, `GiveToAbsentAvatarTests.cs` and `MuteListGiveTests.cs`.

Four calls, all `RunAsync`. Oracle: the same cases as P4.G6.3 on a link and a folder.

Live: the bot receives the offer on both servers.

### P4.G27.4 Rez

Queue Q560. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review) and P4.G6.4 (Q450).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwRezObject` | 773 | 6505–6506 | RunAsync | — | — |
| `iwRezAtRoot` | 774 | 6507–6508 | RunAsync | — | — |
| `iwRezAt` | 775 | 6537–6549 | RunAsync | — | — |
| `iwRezPrim` | 776 | 6552–6556 | inline | — | — |
| `iwCheckRezError` | 825 | 6785–6793 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IBlockedOwnerModule` (`Source/OpenSim.Region.CoreModules/World/Objects/BlockedOwners/BlockedOwnerModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AsyncReturnGuardTests.cs`, `BlockedOwnerRezTests.cs`, `CheckRezErrorTests.cs`, `ErrorPauseTests.cs`, `HalcyonChecksTests.cs` and `ObjectRegionQueryTests.cs`.

Five calls, including `iwRezPrim` and `iwCheckRezError`. Oracle: the same cases as P4.G6.4, a prim rezzed from parameters, and each rez error code.

Live: the bot sees the rezzed object on both servers.

### P4.G27.5 Notecard and remote script

Queue Q561. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review), P4.G19.3 (Q537) and P4.G6.6 (Q452).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwMakeNotecard` | 406 | 5700–5768 | RunAsync | — | — |
| `iwRemoteLoadScriptPin` | 915 | 2969–2972 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `HalcyonChecksTests.cs`, `NotecardReadRulesTests.cs` and `RemoteLoadPinTests.cs`.

`iwMakeNotecard` and `iwRemoteLoadScriptPin`. Oracle: the cases of P4.G19.3 and P4.G6.6 on these names.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.6 Agent queries

Queue Q562. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review), P4.G9.9 (Q483), P4.G9.10 (Q484) and P4.G9.11 (Q485).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwAvatarName2Key` | 407 | 5134–5167 | RunAsync | — | — |
| `iwActiveGroup` | 762 | 5068–5079 | inline | — | — |
| `iwAvatarOnLink` | 763 | 5080–5089 | inline | — | — |
| `iwGetAgentList` | 778 | 11713–11740 | inline | — | — |
| `iwRequestAnimationData` | 819 | 17293–17332 | inline | — | — |
| `iwDetectedBot` | 866 | 5258–5263 | inline | — | — |
| `iwGetAppearanceParam` | 879 | 5037–5047 | inline | — | — |
| `iwGetAgentData` | 892 | 4948–4981 | Defer | — | — |
| `iwIsPlusUser` | 893 | 5067 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IFriendsModule` (`Source/OpenSim.Region.CoreModules/Avatar/Friends/FriendsModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/Friends/HGFriendsModule.cs`) and `IProfileModule` (`Source/OpenSim.Region.CoreModules/Avatar/Profile/BasicProfileModule.cs`, `Source/OpenSim.Region.CoreModules/Avatar/UserProfiles/UserProfileModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentDataRowsTests.cs`, `AntiAbuseSlowdownTests.cs`, `AsyncReturnGuardTests.cs`, `AvatarName2KeyTests.cs`, `BotDetectTests.cs`, `DataserverQueryKeyTests.cs`, `ListenSaveTests.cs`, `ObjectRegionQueryTests.cs`, `ScriptLogRateTests.cs`, `ServiceCallDeferralTests.cs`, `ServiceCallGoldenTests.cs`, `SlConstantsTests.cs` and `SyscallSingleReturnTests.cs`.

Nine calls. Oracle: each call with a present and an absent avatar, and a bot.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.7 Groups, parcel powers, money and teleport

Queue Q563. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review), P4.G9.8 (Q482), P4.G9.12 (Q486), P4.G14.6 (Q516) and P5.30 (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwTeleportAgent` | 417 | 4475–4492 | RunAsync | — | — |
| `iwHasParcelPowers` | 817 | 11120–11124 | inline | — | — |
| `iwGroupInvite` | 890 | 18403–18445 | Defer | — | — |
| `iwGroupEject` | 891 | 18448–18471 | Defer | — | — |
| `iwGiveMoney` | 922 | 17464–17471 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `IGroupsModule` (`Source/OpenSim.Region.OptionalModules/Avatar/XmlRpcGroups/GroupsModule.cs`) and `IMoneyModule` (`Source/OpenSim.Region.OptionalModules/World/Currency/DTLNSLMoneyModule.cs`, `Source/OpenSim.Region.OptionalModules/World/MoneyModule/SampleMoneyModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DroppedChecksTests.cs`, `ErrorPauseTests.cs`, `GroupLandPowersTests.cs`, `MoneyTransferTests.cs`, `ServiceCallGoldenTests.cs` and `TeleportPowersTests.cs`.

Five calls. Oracle: each call with and without the power it needs.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.8 Link animation, stand target and link spin

Queue Q564. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review), P4.G9.2 (Q476), P4.G21.3 (Q542) and P4.G8.4 (Q467).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwLinkTargetOmega` | 408 | 11261–11265 | inline | — | — |
| `iwStartLinkAnimation` | 906 | 4740–4744 | inline | — | — |
| `iwStopLinkAnimation` | 907 | 4746–4750 | inline | — | — |
| `iwStandTarget` | 923 | 4113–4116 | inline | — | — |
| `iwLinkStandTarget` | 924 | 4117–4127 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AnimationAttachRulesTests.cs` and `ObjectRegionQueryTests.cs`.

Five calls. Oracle: each call on a child prim.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.9 Readouts

Queue Q565. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review), P4.G8.2 (Q465), P4.G12.2 (Q496) and P4.G7.5 (Q457).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwGetAngularVelocity` | 116 | 2143 | inline | — | — |
| `iwGetWorldBoundingBox` | 779 | 11592–11617 | inline | — | — |
| `iwGetObjectMassMKS` | 786 | 2388 | inline | — | — |
| `iwGroundSurfaceNormal` | 818 | 10662–10676 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `GiveToAbsentAvatarTests.cs` and `TerrainWindMediaBoxTests.cs`.

`iwGetAngularVelocity`, `iwGetObjectMassMKS`, `iwGetWorldBoundingBox` and `iwGroundSurfaceNormal`. Oracle: the same cases as the `ll` rows they share a body with.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.10 Wind and ground edits

Queue Q566. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress), Q418 (P4.16a, in review), P4.G7.11 (Q463) and P5.18k (not queued).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwSetGround` | 788 | 6741–6768 | inline | — | — |
| `iwSetWind` | 795 | 10265–10273 | inline | — | — |
| `iwWind` | 796 | 10278–10288 | inline | — | — |
| `iwWindVolumeCreate` | 798 | 10296–10304 | inline | — | — |
| `iwWindVolumeRemove` | 800 | 10307–10313 | inline | — | — |
| `iwWindVolumes` | 802 | 10316–10324 | inline | — | — |

Region modules the bodies ask for, directly or through a helper: `ITerrainModule` (`Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs`) and `IWindModule` (`Source/OpenSim.Region.CoreModules/World/Wind/WindModule.cs`). Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `DispatchIndexGuardTests.cs`, `HalcyonChecksTests.cs`, `OsslWorldTests.cs`, `TerrainWindMediaBoxTests.cs` and `WindVolumeFunctionTests.cs`.

Six calls, including the three wind-volume calls. Oracle: each call with the pin's wind module, and `iwSetGround` on a parcel that allows terraform and one that does not.

Live: none. Nothing on this row reaches a viewer or another server.

### P4.G27.11 Local time

Queue Q567. Depends on P4.1c (Q232), P4.19 (Q256), Q432 (in progress) and Q418 (P4.16a, in review).

| Function | `ISystemAPI.cs` | Phlox body | Shim | YEngine | Gate, shipped `Allow_` |
| --- | --- | --- | --- | --- | --- |
| `iwGetLocalTime` | 822 | 1949 | inline | — | — |
| `iwGetLocalTimeOffset` | 823 | 1950 | inline | — | — |
| `iwFormatTime` | 824 | 1951–1959 | inline | — | — |

Pin tests in `Tests/InWorldz.Phlox.Tests` that name them: `AgentDataRowsTests.cs`.

`iwGetLocalTime`, `iwGetLocalTimeOffset` and `iwFormatTime`. These read the host time zone. Oracle: the harness runs with `TZ` fixed, and the values at a fixed clock across a daylight change.

Live: none. Nothing on this row reaches a viewer or another server.

## 24. Open questions

The questions in [PHASE4-SCRIPTING.md](PHASE4-SCRIPTING.md) section 6 and in the two earlier function plans stay as they are. These are new. The rows that wait on a question are `BLOCKED` in [WORK_QUEUE.md](../../WORK_QUEUE.md) and name it. Questions 1 to 6 were answered by the maintainer on 9 December 2026 (Q435); each answer is recorded under its question, with the rows it added or unblocked.

1. **Four region modules have no row.** `XMLRPCModule` (`Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs`) serves P4.G5.1. `EnvironmentModule` (`Source/OpenSim.Region.CoreModules/World/LightShare/EnvironmentModule.cs`) serves P4.G7.9, P4.G7.10, P4.G7.11 and P4.G15.4, and P4.G23.2 through P4.G7.9. `WindModule` (`Source/OpenSim.Region.CoreModules/World/Wind/WindModule.cs`) serves P4.G7.11, P4.G18.5 and P4.G27.10; Phase 3 left wind to a later phase (question 10 of [PHASE3-PHYSICS.md](PHASE3-PHYSICS.md)). `AttachmentsModule` (`Source/OpenSim.Region.CoreModules/Avatar/Attachments/AttachmentsModule.cs`) serves P4.G9.4 and P4.G14.2; [TASKS.md](../../TASKS.md) leaves attachments to later scene work. `ISunModule` has no class at the pin, so the sun calls read the environment module. Proposal: an XML-RPC module row in Phase 4 beside P4.30 through P4.33, the environment and wind modules in the Phase 5 region-features plan, and attachments as a Phase 2 follow-on, since a viewer that logs in wearing attachments needs them before any script does. Until then those rows stay blocked.

   **Answered 9 Dec 2026 (Q435): add new rows in their own phases.** The proposal's placements are the rows: `XMLRPCModule` is **P4.36 (Q568)** in Phase 4 beside P4.30 through P4.33 (its TASKS.md row), `EnvironmentModule` is **P5.80 (Q569)** and `WindModule` is **P5.81 (Q570)** in [PHASE5-REGION-FEATURES.md](PHASE5-REGION-FEATURES.md) section 4, and `AttachmentsModule` is **P2.13 (Q571)**, the Phase 2 follow-on. Each is about a day, cites its C# files and lines at Pin10, and carries a `READY after` list on real dependencies; the queue numbers run from Q568 because Q440 to Q567 are this plan's rows. The rows that waited name them now: Q443 waits on P4.36; Q461, Q462 and Q520 wait on P5.80, Q463 on P5.80 and P5.81, and Q534 on P5.81; Q478 and Q512 wait on P2.13. `ISunModule` still has no class at the pin, so the sun rows read P5.80.
2. **Health and damage have no row.** `llDamage`, `llAdjustDamage`, `llSetDamage`, `llGetHealth`, `llSetHealth`, the six `os*` health calls, and the `PRIM_DAMAGE` and `PRIM_HEALTH` rules read and write state on the presence and the region's damage setting, and post `on_damage` and `final_damage`. P4.G8.11, P4.G18.3 and P4.G12.7d wait. Should a Phase 3 row or a Phase 5 row own that state, or should P4.G8.11 add it?

   **Answered 9 Dec 2026 (Q435): add a new row, in the region-features plan.** The state is not physics, so of the two phases offered it takes Phase 5: **P5.82 (Q572)** in [PHASE5-REGION-FEATURES.md](PHASE5-REGION-FEATURES.md) section 4 owns the presence's health and heal-rate state, the region's `AllowDamage` as the script rows read it, and the `on_damage` / `final_damage` door, including the collision damage batch that consumes the Phase 3 collision contacts. It waits on Q432 because it posts the two script events. P4.G8.11 (Q474) and P4.G18.3 (Q532) name it, and P4.G12.7d (Q504) follows through Q474. The script bodies stay on those rows; the `AllowDamage` write path stays with the estates plan's region-options row.
3. **Three physics overrides have no Phase 3 row.** Inertia overrides (the six `osSetInertia*`, `osGetInertiaData` and `osClearInertia`), avatar speed (`osSetSpeed`, `osSetOwnerSpeed`) and float on water (`osSetPrimFloatOnWater`). P4.G18.1 and P4.G18.4 wait. Add Phase 3 rows, or let those two rows own the Jolt side?

   **Answered 9 Dec 2026 (Q435): add Phase 3 rows.** The Jolt side gets its own rows in [PHASE3-PHYSICS.md](PHASE3-PHYSICS.md) section 4: the inertia overrides **P3.86 (Q573)**, avatar speed **P3.87 (Q574)** and float on water **P3.88 (Q575)**, each about a day. P4.G18.1 (Q530) names P3.86, and P4.G18.4 (Q533) names P3.87 and P3.88; neither script row owns the Jolt side. At the pin the Jolt module implements neither inertia override nor float-on-water — the base `PhysicsActor` virtuals stand — so those rows record the stored-override and no-op behaviour the pin shows, measured against the body, rather than invent an override.
4. **Which engine Ferroan names.** Ferroan runs one engine ([D10](../DECISIONS.md)). `osGetScriptEngineName`, `osSetScriptEngine` and the `llGetEnv` keys that name an engine answer from the pin's two-engine host. Recommendation: return the pin's Phlox answer, so a script that branches on it takes the branch it takes at the pin, and answer a switch to another engine the way the pin answers one to an engine that is not loaded: the result `World.SetScriptEngine` gives, shouted as `osSetScriptEngine: {result} for '{name}'`, and 0 (`LSLSystemAPI.cs` 12989–13005). P4.G21.4 and P4.G7.8 follow the answer.

   **Answered 9 Dec 2026 (Q435): return the pin's Phlox answer, as recommended.** P4.G21.4 (Q543) and P4.G7.8 (Q460) follow it; Q543 is no longer blocked.
5. **Which version Ferroan reports.** `osGetSimulatorVersion` and the version keys of `llGetEnv`. Recommendation: Ferroan's own version string, with the layout the pin uses. P4.G22.2 compares the layout and not the value.

   **Answered 9 Dec 2026 (Q435): Ferroan's own version string in the pin's layout, as recommended.** P4.G22.2 (Q545) compares the layout and not the value; it is no longer blocked.
6. **Every row waits on Q432.** This plan makes every row wait on the registration refactor, so that no row edits the shared files Q432 removes from the recipe. The other choice is to start rows that touch only their own files now and fold them into the new layout afterwards. Recommendation: wait. Q432 is in progress, and the cost it removes is the merge rounds of 8 December.

   **Answered 9 Dec 2026 (Q435): wait, as recommended.** Every row keeps waiting on Q432, and the new rows that post or register script events (P5.82) wait on it too.
7. **The `bot` table.** Q418 left `bot*` out. P4.G26.0 extends Q418's generated declarations to the 58 `bot*` names. The upstream proposal Q418 names, a hook for extra builtin tables offered to Linden, stays where Q418 left it.
8. **Display names.** `llGetDisplayName` returns the presence name when `IDisplayNameModule` is absent (`LSLSystemAPI.cs` 4880–4887). No Ferroan row ports `DisplayNameModule`. P4.G9.10 records both branches, and Ferroan answers the module-absent branch until a row ports the module.
9. **Phase 5 order.** Fifty-eight rows are `BLOCKED`. Forty-four wait only on Phase 5 rows that are not queued, thirteen wait on questions 1 to 5, and P4.G15.4 waits on both. When the Phase 5 rows are queued and the questions answered, each blocked row's `READY after` list becomes its status.

   Updated 9 December 2026 (Q435): questions 1 to 5 are answered and the rows the answers added are queued (Q568 to Q575). The rows that waited on those questions now carry the new rows or the answers in their `READY after` lists, and no row waits on a question any more; the `BLOCKED` rows that remain wait on Phase 5 rows that are not queued. The current counts are in [WORK_QUEUE.md](../../WORK_QUEUE.md).
10. **YEngine-only names.** Twelve `os*` names are on `IOSSL_Api` and not on `ISystemAPI` (the Q418 finding). They are not in this plan. A script that calls one does not compile on Phlox or on Ferroan.
