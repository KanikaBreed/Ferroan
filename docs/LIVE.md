# Live harness

The live harness (P0.10 in [ACTION_PLAN.md](ACTION_PLAN.md)) runs a real Tranquillity region on this machine and drives it with `ferroan-bot`. It is Linux-only. Run state, the scratch Tranquillity tree and the generated password stay under `.scratch/live/`. The password is not printed. The reference checkout is only read. Set `FERROAN_REF` when that checkout is not `~/Git/reference`.

Pin10 is OpenSim-NGC `develop` at `7dbaf74dd6d4c520d31875b7e37a31fade29323a` ([D157](DECISIONS.md)), which has the maintainer's carried fixes merged. Its Jolt module loads the stock Jolt 5.7.0 joltc from JoltPhysics.Native 1.3.0; the harness runs ubODE or `basicphysics`, so no live run loads it. Only the Jolt oracles stay on Pin9, through the `OpenSim-Tranquillity-jolt` row of [REFERENCES.md](REFERENCES.md). Pin9 was [KanikaBreed/OpenSim-Tranquillity](https://github.com/KanikaBreed/OpenSim-Tranquillity) `dev-build` at `41f18f983bb2bfc82e033fed410d361ba57d5aa4` (tag `ferroan-pin9`, [D21](DECISIONS.md), [D144](DECISIONS.md)): Pin8 plus the Jolt 5.6 move, so the C# region built from it shipped the deterministic linux-x64 joltc `886e0886`, which `JoltNative.targets` copies over the package file. Pin8 was `dev-build` `c401bceecd` (tag `ferroan-pin8`). Pin7 was OpenSim-NGC `develop` `1052cbae82`. Pin6 was KanikaBreed/OpenSim-Tranquillity `dev-build` `1d7abb8337`. Pin5 was that fork's `dev-build` `c70fee205f`. Pin4 was OpenSim-NGC `develop` `f67db54399`. Pin3 (`40432e0`, the maintainer's `dev-build`) merged in [#56](https://github.com/KanikaBreed/Ferroan/pull/56). The shared reference checkout supplies objects for those scratch copies and is not modified. A scratch build checks out the pin even when that checkout's HEAD is another commit. If the pin is not in the checkout, the command names both revisions and stops. CI reads both the clone URL and revision from [REFERENCES.md](REFERENCES.md). `FERROAN_REF` selects an alternate reference root when needed.

The fixed C# sends `LogoutReply` immediately. The strict login checks still require that packet and a fresh arrival on the current circuit. The Rust region also follows pending ViaLogin connections, clears stranded GridUser users at startup, and attempts independent close notifications. Controlled C# observations for those cases and trusted-host parsing are regenerated with `cargo xtask pin3 generate` and checked with `cargo xtask pin3 verify`; see [the fixture provenance](../fixtures/pin3/README.md).

`cargo xtask live build` clones the pinned revision, applies the capture patch in [tools/live/README.md](../tools/live/README.md), and publishes the region server and a self-contained GridServer. `cargo xtask live up` starts the region on `127.0.0.1` and prints the login URL. Add `--assets ferroan` to start `ferroan-robust` on a seeded asset store and point the region at it. `cargo xtask live down` stops the region and its asset process. `cargo xtask live run <scenario>|all` builds if needed, runs the scenarios, records UDP and HTTP, and runs `check`, then `redact`, then `replay`. A failing check fails the run. `cargo xtask live record-twice` runs standalone `login` twice on that one region and compares per-type counts, the first appearance of the handshake and logout messages, and the stable fields. A repeat of a reliable sequence in the same direction must carry the resent flag and the original message ID and decoded body. The comparator checks this before redaction or cross-login wildcards. Appended ACKs may change. A verified resend counts once with its original, and the report states how many resends each type had. `cargo xtask live run <scenario>|all|neighbour grid` starts GridServer and two neighbouring regions instead of one standalone region. `cargo xtask live compare assets` (and `cargo xtask live assets`, the same command) runs texture and inventory against the C# asset service and against `ferroan-robust`, then compares the normalized HTTP. `cargo xtask live compare accounts` (and `cargo xtask live accounts`, the same command) posts the same user-account forms to the C# connector and to `ferroan-robust` and compares the replies after folding `Created` and `NameChanged`. Plain `live up` uses the in-process asset service. Neither `live up` mode records a capture.

`live build` also builds the pinned Ferrobot with `cargo build --locked`. A clean checkout at `FERROAN_REF/Ferrobot` supplies a scratch clone when its revision matches [REFERENCES.md](REFERENCES.md); otherwise the harness clones the public repository at that pin. Source and build output remain in `.scratch/ferrobot-src` and `.scratch/ferrobot-target`. An existing scratch checkout with changes or a different revision is refused and preserved for inspection. No reference checkout is built in. Ferrobot is a separate executable, with no vendored code or dependency from a Ferroan crate.

## Scenarios

`all` runs these, in order. Each line is the report the command prints when the check passes.

Every harness login waits, for at most ten seconds, until GridUser shows the
account offline and Presence has no session for it. A missing griduser row
(`Failure` from `getgriduserinfo`) counts as offline, so the first login is
not held. That includes texture and
then inventory on a standalone region, and the wait between grid scenarios.
Walk, avatars and chat also wait for the second account. The probe reads Robust in grid mode
and, in standalone, the region's own Presence and GridUser handlers
(`ServiceProbe` in the capture patch; see [tools/live/README.md](../tools/live/README.md)).
When the bound runs out, the login is not attempted. LogoutReply remains
required wherever strict logout is enabled. At Pin3 the reply can arrive before
asynchronous service cleanup, so it alone cannot authorize the next login.

| Name | Pass line |
| --- | --- |
| login | `login: pass` |
| walk | `walk: pass (forward movement, observer kills=1, leaving viewer kills=0)` |
| chat | `chat: pass`. A second account, `Chat Bot`, hears `ferroan harness chat` as a channel-0 say and `ferroan harness debug` as type 6 on DEBUG_CHANNEL |
| build | `build: pass`. A prim is rezzed, changed and deleted |
| teleport | `teleport: pass` with the landing position |
| texture | `texture: pass` with the uploaded size and the library texture size. Both are JPEG 2000 |
| inventory | `inventory: pass`. The skeleton and a folder fetch include the uploaded item |

`assets` is texture and inventory, used by `cargo xtask live compare assets` and by `cargo xtask live assets`, which is the same comparison. `accounts` is the user-account form comparison, used by `cargo xtask live compare accounts` and by `cargo xtask live accounts`. It does not start regions or bots. `cargo xtask live run login grid --rust accounts` and `--rust assets,accounts` serve those tables from `ferroan-robust` on a separate SQLite file. C# Robust login uses the remote account connector. `auth` is the authentication form comparison, used by `cargo xtask live compare auth` and by `cargo xtask live auth`. It does not start regions or bots. `cargo xtask live run login grid --rust auth` serves authentication from `ferroan-robust` on a separate AuthStore file. C# Robust login stays on `PasswordAuthenticationService` and opens that same file. The harness posts `setpassword` itself, because `AuthenticationServicesConnector.SetPassword` returns false. `griduser` is the grid-user form comparison, used by `cargo xtask live compare griduser` and by `cargo xtask live griduser`. It does not start regions or bots. `cargo xtask live run hop grid --rust griduser` serves that table from `ferroan-robust` on a copy of `fixtures/db/sqlite/GridUserStore.db`. Login's `GridUserService` becomes `GridUserServicesConnector`. The account service's grid-user class stays in process. A C# `hop grid` records the folded GridUser row for the estate owner. The Rust hop fails unless that row matches and that owner is the `UserID` column. The bot waits for the owner to settle at the expected landing height before logout. Only the owner’s `LastPosition` Z may differ by at most 0.05 m, Pin9 `ScenePresence.POSITION_SMALLTOLERANCE`, because a slower change is not sent and `ActivityDetector` stores `AbsolutePosition` on MakeRoot and again at logout. All other users’ folded rows and all remaining fields, including the owner’s X and Y text, stay exact. A missing table is a failure. The saved C# row is read only up to `http.query-bytes`. Login and logout integers at or above 1000000000 stay folded to `clock`. A day that month does not have, including 29 February outside a Gregorian leap year, stays as written. `agentprefs` is the agent-preference form comparison, used by `cargo xtask live compare agentprefs` and by `cargo xtask live agentprefs`. `cargo xtask live run login grid --rust agentprefs` points regions and Robust at `AgentPreferencesServerURI` on a separate `AgentPrefs.db`. `presence` is the presence form comparison, used by `cargo xtask live compare presence` and by `cargo xtask live presence`. On SQLite both sides use the Null provider, in separate processes, and `METHOD=login` is Failure. `--rust presence` on a SQLite grid leaves presence in the C# process. MySQL and PostgreSQL compare a shared table: C# login still writes it, and Ferroan serves report, logout and the reads. Each run creates its own three databases and drops only those it created. `avatar` is the avatar form comparison, used by `cargo xtask live compare avatar` and by `cargo xtask live avatar`. It does not start regions or bots. Separate copies of the Avatar fixture take the same forms. One more copy is written by one side and read by the other after the writer has stopped. `cargo xtask live run login grid --rust avatar` serves avatars from `ferroan-robust` on its own copy of that fixture. C# Robust does not open that file. `[LoginService] AvatarService` and `[UserAccountService] AvatarService` become `OpenSim.Services.Connectors.dll:AvatarServicesConnector`, `[AvatarService]` keeps only `AvatarServerURI`, and each region's `GridCommon.ini` `AvatarServerURI` is that same URI. Before a C# login the harness stores Pin9's constructor default visual parameters with the first byte set to 200, and the bot requires those bytes. `cargo xtask live run login grid` records that packet body. `cargo xtask live run login grid --rust avatar` logs in a second time, associates each `AvatarAppearance` with the `UseCircuitCode` that opened that login, and requires both bodies to equal the stored parameters and the recorded C# body. A capture or avatar-service log longer than 64 MiB is refused. XBakes stays off.

## Ferrobot

Run the dedicated second-client scenario separately from `all`:

```sh
cargo xtask live run ferrobot
cargo xtask live run ferrobot grid
cargo xtask live run ferrobot grid --region ferroan
```

The harness starts Ferrobot as its test account. The generated password and `FERRO_SHARED_SECRET` stay in a private `ferrobot/environment.json` under the run's `.scratch/` directory. `FERRO_HTTP_BIND=127.0.0.1` and `FERRO_HTTP_PORT=0` give the API a free loopback port. Relog and IM commands are disabled. Requests to `/api/Run` follow the pinned client's API: form fields `commandName`, `args` joined with `~#~`, `unixtime`, and a SHA-1 signature over command, arguments, timestamp and shared secret. API responses and logs are bounded; diagnostics do not print generated credentials. The controller records Ferrobot's process identity so `live down` can recover an interrupted run.

Login requires the signed `SimName` response and captured circuit, handshake/reply, movement request and fresh reliable `AgentMovementComplete` for the test account. The client then stays connected for 120 seconds before the companion bot logs in. The check requires continuing matching ping replies and repeated event polls with captured valid responses: held empty 502 replies or LLSD event batches. Merely seeing poll requests is insufficient. All three variants then exchange a channel 0 say both ways with `ferroan-bot` and compare `ChatFromViewer` and `ChatFromSimulator` with the Pin9 datagrams in `fixtures/ferrobot/chat-pin9.cap`. C# runs also deliver an IM to Ferrobot. The Ferroan region leaves region IM pending. All three variants require a matching captured `LogoutRequest` and subsequent `LogoutReply` after SIGTERM; server log lines cannot satisfy this check.

| Check | C# standalone and grid | Ferroan region |
| --- | --- | --- |
| Arrival | `ferrobot login: pass` | Same |
| Connected session | `ferrobot connected: pass (120 s; pings and event-queue polls)` | Same |
| Local chat | `ferrobot chat receive: pass`, `ferrobot chat send: pass`, `ferrobot chat bytes: ChatFromViewer channel 0 type 1 (say, 20 m, reliable) both ways and ChatFromSimulator type 1 (say, 20 m, source 1, audible 1, reliable, not zero-coded) both ways match the Pin9 C# ferrobot capture` | Same |
| IM | `ferrobot IM: pass` | `ferrobot IM: pending (region IM support)` |
| SIGTERM logout | `ferrobot logout: pass (SIGTERM; LogoutReply)` | Same |

These are required report lines, not a claim that an unrun validation passed; [TASKS.md](../TASKS.md) records completed local and CI evidence. Firestorm validation remains separate.

Ferrobot's region HTTP passes through capture proxies; C# UDP uses the existing capture patch. The Rust-region variant uses a bounded loopback UDP relay for its single test circuit. Captures must pass `check`, `redact` and `replay` without filtering unsupported packets. The relay records original datagrams before forwarding, and the private raw capture stays in scratch. API control requests are not part of region-traffic fixtures. Ferrobot bugs must be recorded and reported upstream with the maintainer's agreement, never patched or silently worked around here.

## Keeping the Ferroan region up

```sh
cargo xtask live build
cargo xtask live up grid --region ferroan
```

This leaves C# Robust, the C# neighbour and the Ferroan home region running for
the maintainer's [informal Firestorm checks](MANUAL_CHECKS.md#firestorm-on-the-ferroan-region-before-g2).
Use the printed Robust login URL, account name and password file path. The
report also identifies each process's ports and the Ferroan commit. The
password stays in scratch and is never printed. These direct listeners do not
record captures. All listeners default to `127.0.0.1`.

To use a trusted test network explicitly, add `--bind <IPv4>` with a concrete
address assigned to this machine. The command binds and advertises that address
and warns that the test grid, including Robust's private services, is exposed
beyond loopback. Wildcard, broadcast and multicast addresses are refused.
Automated checks use loopback; external-network access is not part of them.

Run `cargo xtask live down` from the same worktree after logging out, or to
recover an interrupted launch. Stop this setup before starting other live
commands. `cargo xtask live persistent-grid-check` automates startup, two bot
logins through the printed URL, strict LogoutReply checks and bounded service
cleanup between sessions, then shutdown and process/listener cleanup checks.
The CI live job runs this check. Firestorm observations remain pending until
the maintainer records them; this command does not pass G2.

## Keeping the Ferroan asset service up

```sh
cargo xtask live build
cargo xtask live up --assets ferroan
cargo xtask live run assets --running
cargo xtask live down
```

After the build, `live up --assets ferroan` seeds the library by starting `ferroan-robust` with `DefaultAssetLoader` pointed at the pin's `AssetSets.xml`, then copies that SQLite store for the serving `ferroan-robust` (loader off) and starts the asset service and region on loopback. The region's `Include-Asset` override selects the Rust service after `Standalone.ini` is loaded. The command prints the login URL and both service ports and leaves the processes running. The account is `Test User`; its generated password stays in `.scratch/live/run/password`.

`live run assets --running` uses that existing region and the saved credentials to check a texture upload, a library texture fetch, and inventory through `ferroan-bot`. It leaves both services running. Use this before the [Firestorm G0 checks](MANUAL_CHECKS.md); run `live down` after the viewer logs out. The normal `live run` commands start their own regions and require the persistent setup to be stopped first.

`live compare assets` is the C#/Rust comparison, and `live assets` is the same command: each starts the asset service in turn, runs the same texture and inventory scenarios, and requires their normalized HTTP to match. `live compare accounts` does the same for user-account forms, folding `Created` and `NameChanged`, and `live accounts` is that command. `live compare auth` does the same for authentication forms, folding the issued token, and `live auth` is that command. The C# side of that compare names a scratch asset SQLite file so `AuthorizationService` can start; Ferroan opens no asset database for that section (D34). The C# asset-service configuration explicitly sets `[Network] bind_ip_address = "127.0.0.1"`; an unset address binds every interface and fails the harness's loopback check. `--db sqlite` is the default. `--db mysql` and `--db pgsql` stop before any service starts and say they need P1.A1, except `live compare presence`, which compares that engine's shared table. The authentication compare stays on SQLite. `live compare griduser` and `live griduser` fold login and logout times on separate copies of `fixtures/db/sqlite/GridUserStore.db`. `live compare agentprefs` and `live agentprefs` compare the three agent-preference forms on separate copies of `fixtures/db/sqlite/AgentPrefs.db`. `live compare presence` and `live presence` compare the Null provider on SQLite. `--db mysql` and `--db pgsql` compare that engine only. HTTP `METHOD=login` is Failure. `live compare avatar` does the same for avatar forms, and `live avatar` is that command. The response read stops at `http.query-bytes`. Height and the other stored fields are not folded.

`cargo xtask live run <scenario> [grid] --physics basicphysics` writes `[Startup] physics = basicphysics` for each C# region in that run. The default omits the key, so the C# region stays ubODE (`RegionServerDefaults.ini` line 313). `live compare region` and `live up` reject the flag. Ferroan has no physics switch and always runs the walking stand-in. A run that asks for basicphysics fails unless the C# region log names `basicphysics` (the scene name `basicphysics/<region>`, or the module line) and does not show the ubODE library line. `fixtures/walk/walk.cap` is one such walk on the C# region; [fixtures/walk/README.md](../fixtures/walk/README.md) says how to record it again.

## Grid mode

`cargo xtask live run all grid` starts Tranquillity GridServer (Robust) and two regions, `Ferroan Test` at 1000,1000 and `Ferroan Neighbour` at 1001,1000. The regions use the shipped `Grid.ini` and a copy of `GridCommon.ini.example`. That copy stays unchanged unless `--rust` names a service. `--rust assets` starts `ferroan-robust` on `127.0.0.1` with the seeded SQLite store, omits C# Robust's asset connector, and writes each region its own `GridCommon.ini` whose `AssetServerURI` is the Rust service. `--rust accounts` uses a separate copy of the UserAccount fixture on that process, omits `UserAccountServiceConnector`, points `[LoginService] UserAccountService` at `OpenSim.Services.Connectors.dll:UserAccountServicesConnector`, and sets `UserAccountServerURI` to the same URI. `--rust auth` uses a separate copy of the AuthStore fixture, omits `AuthenticationServiceConnector`, and sets `AuthenticationServerURI` to the Rust service. `[LoginService] AuthenticationService` stays `PasswordAuthenticationService` and its connection string is that same `auth.db`, because `LLLoginService` loads the plugin with `(config, userAccountService)` and `AuthenticationServicesConnector` has no such constructor. When accounts stay in process, `[UserAccountService] AuthenticationService` is the connector. Regions already read `AuthenticationServerURI` through `RemoteAuthenticationServicesConnector`. The harness posts `setpassword` to the Rust service, because the connector's `SetPassword` returns false. `assets,accounts` is one process and both keys. `--rust griduser` copies `fixtures/db/sqlite/GridUserStore.db` to `griduser.db` for that same process, omits `GridUserServiceConnector`, points `[LoginService] GridUserService` at `OpenSim.Services.Connectors.dll:GridUserServicesConnector`, and sets `GridUserServerURI` on Robust and both regions. `[UserAccountService] GridUserService` stays the in-process class. The logout settle reads GridUser from that Ferroan listener and Presence from Robust's private proxy. `--rust agentprefs` copies `fixtures/db/sqlite/AgentPrefs.db` to `agentprefs.db`, omits `AgentPreferencesServiceConnector`, and sets `AgentPreferencesServerURI`. `--rust presence` on SQLite starts no Ferroan presence service, leaves `PresenceServiceConnector` and the Null provider in C#, and does not change `[LoginService] PresenceService`. A login, hop or teleport prints one folded `griduser rows:` line. Login and logout integers at or above 1000000000 fold to `clock`, and `0` stays `0`. `--rust avatar` uses a separate copy of the Avatar fixture, omits `AvatarServiceConnector`, points `[LoginService] AvatarService` and `[UserAccountService] AvatarService` at `OpenSim.Services.Connectors.dll:AvatarServicesConnector`, and sets `AvatarServerURI` to the Rust service. Each region's `AvatarServerURI` is rewritten to that URI. C# Robust does not open the Rust file. A login under `--rust avatar` logs in again and requires the same `AvatarAppearance` body. The GridUser setposition check stays on the first login's private capture and online observation. XBakes stays off. Other services stay on C# Robust. `cargo xtask live run assets grid --rust assets`, `cargo xtask live run login grid --rust accounts`, `cargo xtask live run login grid --rust auth` and `cargo xtask live run login grid --rust avatar` are the grid checks. The published example files are not edited. Each region has its own working directory, so the relative SQLite files in `SQLiteStandalone.ini` stay separate. Robust listens on `127.0.0.4`. Each region listens for HTTP on `127.0.0.2` or `127.0.0.3` and advertises `127.0.0.1` at the same port, where a `ferroan-capture` proxy is bound. UDP stays on `127.0.0.1`. The bot logs in through Robust's own public port. The same scenarios as standalone run, then a teleport to the neighbour and back prints `teleport neighbour: pass (1001,1000 and back)`. The bot polls the source region's `EventQueueGet`. The first hop opens the destination with `UseCircuitCode` when `EnableSimulator` names that handle, and sends `CompleteAgentMovement` only after `TeleportFinish`. The source circuit stays open. The return hop sends `CompleteAgentMovement` on that circuit instead of a second `UseCircuitCode`. The hop waits for the destination's `AgentMovementComplete` before the return trip. `neighbour` runs only that teleport. The run fails unless the Robust private proxy and at least one region proxy recorded an HTTP request. Standalone `live up` and `live run` are unchanged.

`FERROAN_LIVE_PORT_BASE`, or `--port-base`, moves every fixed listener that run opens (the harness, C# Robust and region ports, Ferroan servers, the capture proxy, and Docker smoke) to `base` plus a fixed offset, and puts that run's files under `.scratch/live/runs/<base>-<pid>/`. Standalone `live up`, `live run assets --running` and `live down` share `runs/<base>-persistent/` so each process can validate the same server identities and read the same state. The base must be a multiple of 32, the width of one run's block, so two bases never share a port (25024, not 25000). Its block must lie outside the kernel's ephemeral range in `/proc/sys/net/ipv4/ip_local_port_range` (32768–60999 by default), because any socket bound to port 0 can take a port there; a base at or below 32736, or from 61024 up, is fine on a default machine. With no base, a region slot's ephemeral port is also checked free for UDP. Both refusals name the limit `live.port-base`. Region ports are checked free for UDP as well as TCP. Three helpers still bind port 0, which is why the ephemeral range is off limits to a base: the TCP_NODELAY sample listener, the console-forms grid stub and the Ferrobot UDP relay's upstream socket. With no setting, ports and directories stay as they are today, including ephemeral listeners and Docker smoke on 3100, 9095, 4317 and 4318. `cargo xtask live down` still stops a based run. Fixture compares rewrite the run's recorded ports to 9000, 9001, 8002 and 8003 the way loopback addresses are rewritten. A number that is not one of those ports stays in the compare.

Standalone, grid and asset runs save their controller and child process identities under `.scratch/live/grid-state` (or `runs/<base>-<pid>/grid-state` when a port base is set). An interruption can leave services alive because they have separate process groups. After interrupting the command, run `cargo xtask live down` to stop its recorded processes, including a service interrupted before startup completed. A new harness start refuses surviving processes in its own state file instead of replacing their files. Cleanup checks process start time, executable and command fingerprint before signalling a saved process; it refuses to race a still-running controller. Before each spawn, the controller saves a unique launch marker and expected executable, working directory and command fingerprint, then records the child before waiting for readiness. This lets cleanup recover a child even if interruption happened before its PID was recorded, without adopting an unrelated process running the same command.

Recovery skips unrelated unreadable process environments and those exceeding 64 KiB. A possible owned child with inaccessible identity, or the overall scan limits (32,768 entries, 16 MiB, five seconds), preserves state and reports an error. If that persists, interrupt the controller and inspect `.scratch/live/grid-state`. Verify each recorded or pending child's start time, executable, working directory and process group before stopping it. Only after every owned child is confirmed gone, archive the state file elsewhere under `.scratch/` and run `live down` again. Do not remove the lock file while a controller can hold it, or stop unrelated processes to reduce the scan.

The grid's runtime links exclude standalone SQLite databases and their journal/WAL sidecars, so standalone followed by grid leaves three separate region stores. The harness builds Rust binaries with Cargo's JSON artifact output and uses the reported executable, including `CARGO_TARGET_DIR` or Cargo configuration overrides. Secret files are restricted to mode 0600 on every write, including existing files.

Every grid and asset proxy permits a complete upstream reply to take 70 seconds, longer than Tranquillity's 58-second event-queue hold. The bot permits a poll to take 65 seconds. The proxy explicitly closes each connection after one exchange; captured headers are the originals received from each endpoint. Log diagnostics redact every known generated password before selecting the last 4000 bytes.

Interim `1xx` responses do not end an exchange or reset its deadline. Any exchange failure fails the proxy and harness run; shutdown drains accepted exchanges before reporting success. The proxy CLI also exits unsuccessfully on exchange failure.

The return teleport requires a fresh `RegionHandshake` and `AgentMovementComplete`; a region UUID left from the outbound circuit is insufficient. A hint that changes the destination after its circuit is open is rejected. The one-second grace after arrival remains: C#'s `IncomingUpdateChildAgent` polls the root flag every 250 ms, and an immediate return could make the avatar a child again before that operation notices arrival. This grace is separate from the corrected proxy timeout.

## Memory

Every `live run … grid` reads `VmRSS` and `VmHWM` from `/proc/<pid>/status` of each server it started: the home region (C# or Ferroan), the C# neighbour, C# Robust and, with `--rust`, `ferroan-robust`. It takes `idle` two seconds after the regions are up, `handshake 1`, `handshake 2`, … as each bot login finishes its handshake (before the region has sent the scene), and `after logout` once the scenario's bots have left. When both `roots` bots are in, it also takes `settled` after driving them for two seconds. The report prints one line per process, after a line with the machine's CPU count and the C# GC mode, and on GitHub the job summary lists the same lines under the run's command:

```text
memory: machine 16 CPUs, C# GC server, concurrent
memory: region ferroan (debug) idle 33.3 MiB, handshake 1 34.4 MiB, handshake 2 34.8 MiB, settled 34.8 MiB, after logout 34.8 MiB, peak 34.8 MiB
```

`peak` is the larger of `VmHWM` and `VmRSS` over the reads, since the kernel's counters lag a little: the process's high-water mark since it started. On a host the grid runs use debug builds of `ferroan-region` and `ferroan-robust`, so their lines say `ferroan (debug)` and the summary title ends `(debug Ferroan builds)`. Ferrobot and `limits` runs log in outside the bot, so their lines have only `idle` and `after logout`. The handoff runs (`store-handoff`, `prim-load`) start their regions one after another and print no memory lines. Past 15 points a line keeps `after logout` and counts the dropped points (`live.memory-points`).

`cargo xtask live memory` puts the two region servers side by side on the same scenes, one region process at a time against one C# Robust. Each server runs the empty region with the two `roots` bots (`handshake 1`, `handshake 2`, `settled`), then the 500-part `prim-load` store (`fixtures/prim-load/README.md`), where `scene arrived` is taken once the bot has every part. Then one and four C# regions in one process start in turn, three times each: the lines give the median idle with its range, and `per extra region` is the median of a third of each four-region idle over the one-region idle before it. The last line is that Robust, from `idle` two seconds after its accounts were provisioned and after each step. `--bulk` adds both servers at idle on QR22's single-prim stores of 500 to 40,000 prims and the idle growth per prim over the median one-region C# idle and the empty Ferroan region. The Ferroan region is the release build, and C# runs BasicPhysics. C#'s Server GC sizes its heaps by CPU count, so compare numbers only between machines with the same count. The sampler is Linux only; the limit ids are `live.memory-status-bytes` and `live.memory-points` ([LIMITS.md](LIMITS.md)).

## Login onto the Ferroan region

Readiness on both C# and Rust requires a fresh reliable `AgentMovementComplete` for the current circuit, in addition to its handshake and seed. `cargo xtask live arrival-fixtures <udp-capture>` extracts the request/reply and manifest in [fixtures/arrival](../fixtures/arrival/README.md) from a C# login capture. It folds test identities and the wall-clock timestamp; the captured position, look direction, region handle and channel/version remain intact. The Rust region preserves the `CreateAgent` start position until terrain is implemented and advertises its own server version.

`cargo xtask live trailing-fixtures <udp-capture>` extracts the C# `ImprovedInstantMessage` evidence in [fixtures/trailing](../fixtures/trailing/README.md). It requires the pinned C# channel/version and harness IM marker, checks the original capture before redaction, and retains the original packet length and viewer-defined `EstateBlock` suffix. The fixture was selected from the preserved Q10 candidate's standalone capture.

For the first Ferroan region login, run `cargo xtask live run login grid --region ferroan`. Robust and the neighbour remain C#; only the home region is Ferroan. The bot requires `LogoutReply`, with no C# log-line fallback. The harness compares the region's registration and Robust's `QueryAccess`/`CreateAgent` requests and replies with scrubbed C# fixtures. The seed advertises `EventQueueGet`, with Tranquillity's 58-second empty-poll hold and 502 response. When the client asks, the same seed also returns the configured inventory and asset fetch capabilities. `cargo xtask live run assets grid --region ferroan` runs the texture and inventory scenarios on the Ferroan home region and compares those fetches with the C# neighbour. The login scenario also requires one avatar `ObjectUpdate` and one unbaked `AvatarAppearance` for the logged-in agent.

The region uses C#'s configurable retransmission and inactivity timers; an active circuit has no fixed lifetime. `cargo test -p ferroan-client --test login_loss` separately drops the handshake or arrival for one second through a UDP relay and requires the bot to finish login and logout. Same-agent replacement and generation-scoped CAPS cleanup are covered by region HTTP tests. The Rust login command now polls Robust's GridUser/Presence services for offline state, completes a second login/logout, then checks both services again. Six HTTP probes compare admission refusals and version negotiation with [C# captures](../fixtures/region-parity/README.md). `cargo xtask live run login grid` records those probes from C#; `cargo xtask live region-parity-fixtures .scratch/live/grid` regenerates the fixtures. See the [region guide](../crates/ferroan-region/README.md) for settings and D19/D20 for bounded input differences.

Run `cargo xtask live run store-handoff grid --physics basicphysics` on Linux for a local SQLite handoff. It keeps Robust running while the C# home commits a resize and exits, reopens C# for the reference viewer, then starts Ferroan on the same file. The private viewer captures stay in the run directory. See the [handoff fixture](../fixtures/store-handoff/README.md).

Run `cargo xtask live run prim-load grid --physics basicphysics` for the 500-part version. It checks each viewer’s Task request, maps every part and parent, and fails if the Ferroan entity queue drops or refuses an update. The [per-circuit receipts](../fixtures/prim-load/README.md) show first deliveries and repeats.

Run `cargo xtask live run prim-arrival grid --physics basicphysics` to capture two viewers receiving the stored prims on Pin8. The command writes redacted per-circuit captures and the ordered transcript under the grid run directory. Run `cargo xtask live run prim-arrival grid --region ferroan` to compare the same two-viewer scene with those captured properties. [Capture and replay](../fixtures/prim-arrival/README.md).

Run `cargo xtask live run material-override grid --physics basicphysics` to capture the negotiated material-override datagram, and `cargo xtask live run material-override grid --region ferroan` to compare Ferroan with it. [Material overrides](../fixtures/material-overrides/README.md).

Run `cargo xtask live run object-properties grid --physics basicphysics` to capture family replies, object properties, the physics event and two root kills for the estate owner and a second viewer. `cargo xtask live run object-properties grid --region ferroan` compares Ferroan with those eleven bodies. [Object properties](../fixtures/object-properties/README.md).

Run `cargo xtask live run seated-cross grid --physics basicphysics` to sit a rider on the seeded linkset and cross it both ways between two C# regions. `cargo xtask live seated-cross-fixtures <grid-capture-directory>` extracts the object posts, the rider transfer and the three viewer streams. [Seated crossing](../fixtures/seated-cross/README.md).

Run `cargo xtask live run object-culling grid --physics basicphysics` to capture distance culling with the viewer object cache off: both viewers, a kill of the seven stored roots, and the re-entry blocks (run 28064-2678684, Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`). `cargo xtask live run object-culling grid --region ferroan` (run 28064-2681375) compares Ferroan with those seventeen bodies. [Distance culling](../fixtures/object-culling/README.md). `cargo xtask live run object-culling-edge grid --physics basicphysics` (run 28064-2683731) records each viewer's kill and re-entry order at a flown range edge and at a landing that straddles the 160 m bucket. `cargo xtask live run object-culling-edge grid --region ferroan` (run 28064-2692193) compares those orders.

Run `cargo xtask live run edit-linkset grid --physics basicphysics` to capture the estate owner editing the stored two-part linkset, with an observer. `cargo xtask live run edit-linkset grid --region ferroan` compares Ferroan with those blocks. [Linkset edits](../fixtures/edit-linkset/README.md).

Both dedicated grid login commands also inspect Robust while the bot is online. Presence must name its current region; GridUser must be online with the same last region and exact `f32` position as its received arrival. The observer keeps the circuit active and attempts logout on either success or failure. `cargo xtask live root-arrival-fixtures .scratch/live/grid` captures the two C# report forms and the online observation after a C# login run. [Root-arrival evidence](../fixtures/root-arrival/README.md) describes identity folding and the still-pending terrain-Z difference; Rust is compared with its actual arrival, not an injected C# position.

The dedicated login baseline disables map generation for both C# and Rust using `[Map] GenerateMaptiles = false` and a zero static map UUID. This C# setting produces zero map image IDs during registration. It leaves map rendering outside this login task. The normal `all grid` scenarios retain their existing map configuration. The process's supported configuration and current bounds are in [ferroan-region](../crates/ferroan-region/README.md).

`cargo xtask live login-fixtures <capture-dir>` regenerates the scrubbed control-plane fixtures from a local C# login capture directory. Use only test accounts on the harness grid. The generator validates required exchange shapes, bounds decompression, and substitutes generated identities and test endpoints; raw captures stay in `.scratch/`. The fixture README records the source revision and substitutions.

`cargo xtask live circuit-fixtures <udp-capture>` extracts C# circuit evidence into `fixtures/circuit`: the immediate and established ACKs, handshake and logout reply, plus their sequence context. Run a C# login in grid mode first and use its UDP capture. The generator checks each datagram's re-encoding and applies the existing P0.10d identity scrubber; it refuses a capture missing required evidence. Tests compare actual region-side sends with these bytes, retaining reliability, zero coding and sequence allocation rules.

`cargo xtask live run child-view grid --physics basicphysics` captures two C# roots and the home viewer's separate child circuit. The [fixture guide](../fixtures/child-view/README.md) describes the scene, redaction and offline replay.

`cargo xtask live run child-mirror grid --physics basicphysics` compares the Ferroan neighbour with that Pin8 capture. The home region stays C#. Run it under the shared live lock with a free port base and `UseSharedCompilation=false`.

`cargo xtask live run hop grid --region ferroan` teleports once from the Ferroan home region onto the C# neighbour and requires `teleport hop: pass (1001,1000)`. The destination’s full avatar update identifies the owner. Only that avatar’s full or terse position can establish the landing. The bot waits for 400 ms of quiet within 0.05 m of the expected resting centre on the island peak before logout. Five Pin9 ubODE hop pairs placed that centre at 26.032 m. BasicPhysics places it at 27.1 m. The source keeps the child, its caps and its circuit. `hop` is a dedicated probe rather than part of `all`. The both-ways compare stays `cargo xtask live run neighbour grid`. `cargo xtask live run neighbour grid --region ferroan` is that same both-ways compare with Ferroan as the home region: the C# neighbour delivers the avatar back, and the parked circuit becomes root again.

The two-way neighbour scenario seeds its C# destination with flat terrain under the Q18a landing at (128, 128, 30). Pin8's physics box is the visual height plus 0.2 m (`AvatarAppearance.AVBOXAJUST`), and ubODE places the capsule centre at the requested position, so a 1.9 m avatar extends about 1.05 m below that point. The seed sits 5 cm under that capsule. A sample taken while `MakeRootAgent`'s Robust calls are still running then falls from the landing, and the resting centre stays below it. Both transfer requests are checked for the captured standing animation, sequence 1 and on-surface motion state.

`cargo xtask live compare region` runs `report` in grid mode twice: login, chat, the in-region teleport and the teleport to the neighbour, once with a C# home region and once with the Ferroan home region. Each side uses its own port base and its own run directory, one after the other. The command prints `region: match` only when both sides print the same report lines: `login: pass`, `chat: pass`, `teleport: pass` with the landing position, `teleport neighbour: pass (1001,1000 and back)`, and `live: run passed`. Any other difference fails it. The queue names no TB or D id for these lines, so the command lists no known difference. Capture packet counts are not part of that compare. The maintainer's Firestorm check for the same steps is [G2](MANUAL_CHECKS.md#g2-first-login) and stays pending.

`cargo xtask live gate` checks the Phase 2 manifest. It does not start a region. Each line names the obligation, its C# baseline, its Ferroan result, and pass, skip, fail or pending. The baseline file names the Pin9 comparator, the scenario, and the observation to capture. A scenario that covers several obligations lists those members, and a missing member fails the command. `all` and `report` name the child results they gather. A pass or a fail keeps the shipped baseline `xtask/src/gate_baselines/<name>.txt`. A submitted citation that omits the fixture or the digest does not drop that identity. It is the measured value in the C# evidence and the Ferroan evidence for that obligation and side, those values must agree, and a fixture digest on the shipped baseline must be the digest named by the comparison. An archive row records `forced-cache` or `existence-reply` as the capture mode and compares the restored asset id and the digest of the fetched bytes. Matching modes with a missing or different asset fail. Unrelated text does not pass. A required obligation that is absent, skipped, pending, failed, or missing its baseline or its observation fails the command. Skip is reserved for an explicitly optional check. The shipped manifest fails: build and all accept a Ferroan target, and the required rows are still pending. A Ferroan `build` or `all` finish that has no child observation does not inherit the login compare. The five-line region comparison stays the command above. The later green run records the observations.

`cargo xtask live run caps grid` checks the C# seed and event queue, and `cargo xtask live run caps grid --region ferroan` repeats the probe with Ferroan as the home region. The probe requests `EventQueueGet` by string and URI, checks malformed and non-POST seed requests, drains startup events, and requires an empty 502 response after the hold. Binary seed cases cover invalid and unpadded base64, unsupported encoding with text or explicit empty content, and C#'s self-closing binary exception. It keeps the UDP session active throughout. Both run in live CI; `caps` is a dedicated probe rather than part of `all`.

`cargo xtask live caps-fixtures <capture-dir>` extracts the seed and event-poll HTTP from a C# probe run into `fixtures/caps`. Its manifest records response status, content type, Connection headers, event URL shape and elapsed time. Generated capability URLs and identities are substituted; response bytes otherwise stay as captured. The directory must also contain the corresponding `capture-udp.cap`. Circuit, arrival and CAPS extractors require the exact pinned Tranquillity channel/version on the matching login circuit, since the Rust region shares the test account and region identifiers. Raw captures remain under `.scratch/`.

`cargo xtask live run uploads grid --region ferroan` logs both harness accounts into the Ferroan home region together. Each account's login reply must name a Textures folder. Each uploads one texture, the two asset ids differ, and each fetches those bytes back. They must equal the harness texture. The pass line is `uploads: pass (N bytes, two avatars)`. `uploads` is its own row in [tools/bot/src/register.rs](../tools/bot/src/register.rs), and `all` leaves that row out. On a Ferroan home region the same run also compares both accounts' QueryAccess and CreateAgent replies with the C# login fixtures, the way `roots` does. The pass line for that compare is `two roots: QueryAccess and CreateAgent for both harness accounts match the C# fixtures`.

`cargo xtask live run animations grid --physics basicphysics` and `cargo xtask live run animations grid --region ferroan` log the owner in, then the second account. The owner walks forward and stops, then starts and stops one animation with `AgentAnimation`; the second account must see the owner's `STAND` 1, `WALK` n, `STAND` n + 1, the started animation at n + 2 and its stop. The pass line is `animations: pass (the observer saw STAND 1, WALK n, STAND n + 1, the started animation at n + 2 and its stop)` with the numbers. On a Ferroan home region the run also prints `animation bytes: …` once the owner's `AvatarAnimation` packets match [the C# capture](../fixtures/animations/README.md) byte for byte with the sequence numbers taken relative. `animations` is its own row in [tools/bot/src/register.rs](../tools/bot/src/register.rs).

`cargo xtask live run parcel-hide grid --physics basicphysics` and `cargo xtask live run parcel-hide grid --region ferroan` log the owner in on the west half of the region and the second account on the east half. The east parcel has `SeeAVs` off. The west viewer gets the east avatar's full update and then one `KillObject`, and no appearance and no `AvatarAnimation` for it. The east viewer gets the west avatar's full update, appearance and `STAND` sequence 1. The east account then logs out, and the west viewer gets the second kill. The pass line is `parcel-hide: pass (the west viewer got the east avatar's full update and one kill and no appearance or animation, the east viewer got the west avatar's full update, appearance and STAND 1, and the east logout added the second kill)`. On a Ferroan home region the run also prints `parcel-hide bytes: …` once those packets match [the C# capture](../fixtures/parcel-hide/README.md). `parcel-hide` is its own row in [tools/bot/src/register.rs](../tools/bot/src/register.rs).

## Adding a scenario

Add one row to `SCENARIOS` in [tools/bot/src/register.rs](../tools/bot/src/register.rs). The row names the scenario, the grid modes and `--physics` / `--region` flags it accepts, the bot scenario it runs, its comparison, its parcel seed, its Docker policy and its help line. Parse rules, help text and the scenario lists come from that table. Implement the check the row's bot kind points at. The function returns the report line, or an error whose text is the failure. `cargo xtask live run <name>` runs that one scenario. `all` runs every row marked for it. `uploads` is a row that `all` leaves out. The new scenario's captured chat must be synthetic. Do not put a password, a session id or a circuit code into the message text. The redacted session committed under `fixtures/captures/` is produced by `live run all`.

## What CI runs

[`.github/workflows/live.yml`](../.github/workflows/live.yml) runs seven work jobs in parallel. The scenarios job runs the oracles, harness and CAPS probes. Ferrobot runs the second client. Memory runs `cargo xtask live memory` alone on its runner, with its own Rust cache key so its release `ferroan-region` build is kept ([Memory](#memory)). Three services jobs cover region traffic, mixed-grid services and persistence, and asset stores and consoles. The images job runs `cargo xtask docker smoke`. Each services job has a fresh hosted runner with a private checkout and `.scratch/`. Their port bases are 24832 (region), 24864 (grid) and 24896 (assets). SQLite stores stay inside that runner. Only assets starts SQL containers, each with its own `ferroan_assets` database. The grid job always runs `live down` after the persistent probes. A final job named `live (ubuntu-latest)` runs `cargo xtask ci gate` and fails unless all seven succeeded. That name is the required check on `main`. `cargo xtask ci scope` decides whether the pull request is documentation-only before those jobs start. The Ferrobot job runs `cargo xtask live build` first: standalone Ferrobot does not publish the region, and a cache miss would otherwise fail with `run cargo xtask live build first`. Each work job installs .NET SDK 10.0.114 with `actions/setup-dotnet` pinned by commit, runs `cargo xtask ci ensure-sqlite`, and clones the pinned Tranquillity, libopenmetaverse and Ferrobot checkouts into `FERROAN_REF` with `--filter=blob:none` (full history). Checkout fetches the files at the pin. The setup step then fetches historical `version.json` blobs from `git log -m --raw --no-renames`, because Nerdbank.GitVersioning reads them with its own git reader and that reader does not ask Git to fetch a missing blob. Listing every object would download every missing blob. Rename detection would also fetch blobs, so it is off. `ensure-sqlite` skips `apt-get` when `sqlite3` is already on `PATH`. The images job runs on the maintainer's self-hosted runners (labels `self-hosted`, `linux`, `x64`, `ferroan`; the registered machines are Home1, anubis and osiris, one runner per host; Home1 is a dedicated user on Arch Linux with Docker 29.7.2, Compose 5.8.0, rustup toolchain 1.100.0 and `sqlite3` on `PATH`) only when the repository variable `FERROAN_SELF_HOSTED` is `true` and the run is not a pull request from a fork. Otherwise it stays on `ubuntu-latest`. Unset the variable to turn those runners off. Each runner needs Docker with host networking for smoke, and `sqlite3` on `PATH`. When rustup is missing, [pull request #235](https://github.com/KanikaBreed/Ferroan/pull/235) installs it from the live setup. With the variable set, the images job is not in a concurrency group, because GitHub cancels an older pending job in a group when a newer one queues. Each runner keeps its waiting job and takes one images job at a time. Home1, anubis and osiris run different jobs at the same time. Smoke on a self-hosted runner waits on `flock -o` of `$RUNNER_TEMP/../ferroan-live-images.lock` (that runner's work directory, not `/tmp`) so a second job on the same runner does not bind the same ports and a child process does not keep the lock. Fork pull requests never use those runners. [TESTING.md](TESTING.md) records the setup. It restores from nuget.org only and needs no grid credentials. The Tranquillity publish tree and the Rust build are restored through `actions/cache` pinned by commit. A self-hosted images job saves its Rust cache only on `main` and the nightly schedule, and restores it on every other run. A GitHub-hosted images job still saves `rust-live-<os>-`. The Tranquillity key is the pin, the capture patch and `xtask/src/live.rs`: the publish steps live in that file next to the scenario runners, and the cached tree is `.scratch/live/src`, so narrowing the key would miss the warm publish. The jobs run nightly, on `workflow_dispatch`, and on every pull request. A pull request that changes only Markdown, other than `README.md`, `docs/REFERENCES.md` and `docs/LIMITS.md`, skips the seven work jobs. The required check then runs `cargo xtask ci scope` and `cargo xtask ci gate` from the cached Rust build and does not build Tranquillity or start a server. Scheduled and manual runs always run everything. The ordinary CI job does not start Tranquillity.

The Ferrobot revision and role are recorded in [REFERENCES.md](REFERENCES.md) and [D17](DECISIONS.md). Historical blockers and their prerequisite fixes remain in [WORK_QUEUE.md](../WORK_QUEUE.md); current acceptance evidence belongs in P0.10h's task row.

## Manual recipe (Linux)

The commands above automate this recipe. It was run by hand on Linux on 17 November 2026 at Tranquillity `713857f10b8e91a639a967d4354a4682b080793c`: the region started without a console, created its estate owner, and accepted an XML-RPC login (`login: true`, seed capability on `127.0.0.1:9100`). The same recipe, built from Tranquillity PR #412 (on `develop` at `578db56`) with `bind_ip_address = "127.0.0.1"`, on databases a PR #411 build had created, was then used by the maintainer with Firestorm 7.2.3.80036: login, avatar, textures, building, upload, chat and movement all worked, with the C# asset service. That session is not the phase-gate check (G0). The commands below now select Pin8, KanikaBreed/OpenSim-Tranquillity `dev-build` `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`. The historical viewer observations are not a claim of manual validation at this pin. The harness sets `bind_ip_address` and starts the region once.

Start from a Ferroan worktree root; the commands create a separate scratch clone. Never build in `~/Git/reference`.

1. Clone and build the pinned revision. The NuGet restore uses nuget.org only and needs no credentials: Tranquillity dropped its GitHub Packages feed in `a4ebd66006` (29 September 2026). Its `Docs/BUILDING.md` still describes the old feed and its `GITHUB_TOKEN`; ignore that part.

   ```sh
   W="$PWD/.scratch/tranquillity-live"
   git clone --no-checkout https://github.com/KanikaBreed/OpenSim-Tranquillity.git "$W"
   git -C "$W" checkout --detach 41f18f983bb2bfc82e033fed410d361ba57d5aa4
   cd "$W"
   dotnet publish Source/OpenSim.Server.RegionServer/OpenSim.Server.RegionServer.csproj -c Release -r linux-x64
   P="$W/Source/OpenSim.Server.RegionServer/bin/Release/net10.0/linux-x64/publish"
   cp "$P/config-include/StandaloneCommon.ini.example" "$P/config-include/StandaloneCommon.ini"
   cp "$P/config-include/FlotsamCache.ini.example" "$P/config-include/FlotsamCache.ini"
   ```

   The build takes about a minute with a warm package cache.

2. Write the run configuration in `$W/run` (generate the password per run; never commit it):

   `$W/run/config/RegionServer.ini`

   ```ini
   [Const]
       BaseHostname = "127.0.0.1"
       BaseURL = http://${Const|BaseHostname}
       PublicPort = "9100"
       PrivURL = ${Const|BaseURL}
       PrivatePort = "9103"

   [Startup]
       regionload_regionsdir = "<W>/run/Regions"

   [Network]
       http_listener_port = 9100
       bind_ip_address = "127.0.0.1"

   [Estates]
       DefaultEstateName = "Ferroan Test Estate"
       DefaultEstateOwnerName = "Test User"
       DefaultEstateOwnerEMail = "test@example.invalid"
       DefaultEstateOwnerUUID = "4f0c8d2e-7a51-4b8e-9c3d-2e6f1a0b7c55"
       DefaultEstateOwnerPassword = "<generated>"

   [Architecture]
       Include-Architecture = "config-include/Standalone.ini"
   ```

   `$W/run/Regions/Regions.ini`

   ```ini
   [Ferroan Test]
   RegionUUID = 6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01
   Location = 1000,1000
   InternalAddress = 127.0.0.1
   InternalPort = 9100
   AllowAlternatePorts = False
   ExternalHostName = 127.0.0.1
   ```

3. Start it. Ready when the log prints `INITIALIZATION COMPLETE FOR Ferroan Test - LOGINS ENABLED` (about 45 seconds):

   ```sh
   cd "$P"
   ./OpenSim.Server.RegionServer --inidirectory "$W/run/config" --background > "$W/run/region.log" 2>&1 &
   ```

4. Log in: the login URL is `http://127.0.0.1:9100/`, the account is `Test User` with the generated password. The XML-RPC `login_to_simulator` call takes the password as `$1$` followed by its MD5 hex.

5. Stop: `kill` the process (SIGTERM), or remove `$P/*.db` and `$W/run` to start fresh.

## Gotchas found running the recipe

1. **`[Const]` needs `BaseURL`, `PrivURL` and `PrivatePort`,** not only `BaseHostname` and `PublicPort`. Without them startup fails with `Expand key not found: BaseURL`.
2. **`--background` cannot answer console prompts.** At this pin, `ConsoleBase` takes and logs a prompt's default when standard input is redirected. A prompt without a default fails with an error naming the question and asking for a configuration value. This replaces the redirected-console key error seen at earlier pins. The harness still supplies the estate owner's settings, including `DefaultEstateOwnerUUID`, explicitly. `RemoteConsole` can still answer prompts over HTTP.
3. **SQLite user columns.** At `713857f`, SQLite `UserAccount.migrations` stopped at version 3 and omitted `DisplayName` and `NameChanged`, so creating a user failed. At this pin, version 4 of that file adds both columns. PostgreSQL `UserAccount` is version 6 for the same columns. The harness starts the region once and does not alter the table.
4. **HTTP listen address.** `[Network] bind_ip_address` is read by `RegionHttpServerFactory` and `GridHttpServerFactory`. Empty or unset means every interface. The harness sets `bind_ip_address = "127.0.0.1"`. The region's UDP port still follows `InternalAddress`.
5. **Expected noise:** `Can't load experience service` (`Could not find a storage interface in the given module OpenSim.Data.SQLite.dll`). Tranquillity has no SQLite store for Experiences; the region runs without them.
6. Databases and the console history are written into the publish folder (`$P`), not into `$W/run`. A fresh run deletes `$P/*.db`.
