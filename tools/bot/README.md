# ferroan-bot

A headless viewer for the live harness. It speaks the viewer's side of login and the region circuit. It does not start a region and it does not draw anything.

`xmlrpc.rs`, `login.rs`, `circuit.rs`, `throttle.rs` and `caps.rs` follow libopenmetaverse (`Login.cs`, `Simulator.cs`, `AgentThrottle.cs`, `Caps.cs`, `EventQueueClient.cs`) and Tranquillity at Pin10 (`LLLoginHandlers.cs`, `LLLoginResponse.cs`, `BaseHttpServer.cs`, `LLUDPClient.cs`, `EventQueueGetModule.cs`, `EventQueueGetHandlers.cs`). They were rewritten for the MIT relicense (Q408) and contain no Aurora Viewer code; each header names its sources. The handshake order in `session.rs` and the throttle rates reference Aurora Viewer `crates/aurora-net/src/session.rs` at `48cb76e830a13965ac080128bb874afedda86d69`; no Aurora code is copied, and the maintainer ruled that reference acceptable ([D162](../../docs/DECISIONS.md)). Inventory-offer receipts, packet-loss statistics and a dynamic throttle are not included. The region's own circuit is still ported from Tranquillity, not from this crate.

## Overview

Headless viewer in `tools/bot`: XML-RPC login, one LLUDP circuit, the seed capability, and the live-harness scenarios, each a row of `SCENARIOS` in `tools/bot/src/register.rs`.

Walk, avatars and animations drive both viewer circuits; in `animations` the watcher keeps every `AvatarAnimation` for the walker and requires `STAND` 1, `WALK`, `STAND` one number on, a started animation and its stop. Every observer also keeps every `AvatarAppearance` for its peer, the arrival look and any edit's rebroadcast alike; `set-appearance` posts the viewer-bakes fixture's `AgentSetAppearance` and requires the rebroadcast to carry the fixture's recorded `GetBakesBytes` bytes and the posted visual parameters. Each observer identifies its peer by the full avatar update and uses that local ID for terse movement and departure. When the harness supplies a neighbour, `all` also teleports there and back. That crossing reads the source event queue. The first hop opens the destination with `UseCircuitCode`, and `CompleteAgentMovement` waits for `TeleportFinish`. The return sends `CompleteAgentMovement` on the circuit the source region kept.

`cargo xtask live run all` runs against one Tranquillity region. `cargo xtask live run all grid` runs against GridServer and two regions. The child-view scenario drives a home root and its neighbour child on separate sockets and checks which socket receives each full update. The child-teleport scenario teleports the home root, whose child is already open, onto that neighbour and back; the harness matches every channel — including the `children_seeds` dictionary each hop's `CreateAgent` packs — against the committed C# trace. The perm-deny scenario records what the owner's and the requester's circuits receive while a non-owner is refused a move and a take-copy beside an owner allowed both, and matches the committed C# trace step by step, circuit by circuit, down to the alert's body bytes.

The prim-arrival capture retains the full and terse datagrams on each observer circuit and checks their bytes against the region capture before redaction.

`cargo xtask live gate` checks the Phase 2 manifest: each required obligation names its C# baseline, its Ferroan result, and pass, skip, fail or pending. A pass is tied to the shipped baseline `xtask/src/gate_baselines/<name>.txt` and is the measured value in the C# and Ferroan evidence for that obligation, the values must agree, a missing member fails the command, an archive row compares the restored asset separately from its cache mode, and the command fails while one is absent, skipped, pending, failed, or missing either field.

### Reliability

The bot retains its count-limited retry policy.

Bot readiness requires a fresh arrival on the current circuit alongside handshake and seed completion.

The bot retains at most 4096 exhausted-send notifications for `Circuit::take_dropped`; when a caller does not drain them, the oldest notification is evicted. This notification bound does not change retry accounting or stop new sends.

## What it does

`login` POSTs XML-RPC `login_to_simulator` with `text/xml`. The password on the wire is `$1$` plus the md5 hex. `version` is `Ferroan Bot 0.1.0` and `channel` is `Ferroan Bot`. An `indeterminate` reply is followed to `next_url` on the same scheme, host and port, at most five times. A reply value that is only `faultCode` and `faultString` is read as a fault, because that is how Tranquillity's `xmlrpc.dll` writes one (TB257). Linden Lab grid URIs truncate the password to 16 characters, as the viewer does. Tranquillity does not. `mac` and `id0` are fixed labels for this program, not a hash of the machine.

The circuit binds `127.0.0.1`. Every datagram that is not a resend takes the next sequence number, `PacketAck` included. A reliable packet waits the longer of 4 seconds (libopenmetaverse `RESEND_TIMEOUT`) and five measured round trips (Tranquillity `UpdateRoundTrip`), then goes again with its sequence and the `RESENT` flag, four times by default. Waiting acks ride on the next datagram and otherwise leave in `PacketAck` within 100 ms or once ten wait, because Tranquillity's retransmission timeout can fall to 250 ms. A processed reliable sequence that arrives again is acked again and not processed. `UseCircuitCode` uses the viewer's login policy (3 resends, 5 seconds). After that ack the bot sends `CompleteAgentMovement`, one `AgentThrottle` (6_000 kb/s: 600 resend, 400 land, 80 wind, 80 cloud, 2_050 task, 2_050 texture and 740 asset, the blob `fixtures/throttle/rates.json` replays through the C# `LLUDPClient`) and `AgentHeightWidth` (1080 by 1920). `RegionHandshake` is answered with flags `0x7`: self appearance, send all cacheable objects, and an empty object cache. `StartPingCheck` is answered. `LogoutRequest` waits for `LogoutReply`.

Exhausted sends are reported through `Circuit::take_dropped`, which drains a FIFO of at most 4096 sequence IDs. If it is not drained, a new notification evicts the oldest one. Retry-window entries are still released and new sends continue. The loss regression test expires 32,768 packets over 128 windows using an injected clock and checks both bounds and continued sending.

The seed POST asks for `EventQueueGet`, `GetTexture`, `FetchInventoryDescendents2`, `FetchInventory2` and `NewFileAgentInventory`. While a live-harness scenario runs, each seed POST and event-queue poll that gets a reply is recorded in its HTTP trace, whatever the status.

Readiness requires that seed request to finish, the handshake reply, and a fresh reliable `AgentMovementComplete` matching the current circuit's peer, agent and session. On return to a retained circuit, prior arrival evidence is cleared and buffered old packets are drained within a fixed bound. A new handshake and a later arrival sequence must be received; a reordered arrival is accepted on its reliable resend. The timestamp is not used as a freshness token.

A login reply over 8 MiB (`bot.login-body`), a seed reply over 1 MiB (`bot.seed-body`) or an event-queue reply over 8 MiB (`bot.event-body`) is refused. At most 256 reliable packets stay unacked, and at most 4096 acks wait (`bot.pending-acks`). Event polls are held for up to 90 seconds, past Tranquillity's 58-second hold; 502 and a transport failure are retried, 404 and 410 end the queue.

## Command

```sh
ferroan-bot login --uri http://127.0.0.1:9100/ --user "Test User" --start last --circuit
```

The password is `--password` or `FERROAN_BOT_PASSWORD`. The command prints `login: true`, the agent id and the simulator address. It does not print the password, the session id, the circuit code or the seed URL. `--circuit` is the handshake and a logout.

`cargo xtask live run <scenario>|all` starts the local region, runs one or all of `login`, `walk`, `chat`, `build`, `teleport`, `texture` and `inventory`, and stops the region. The report is one line per scenario. A passing `all` run has logged into the harness region. The standalone `ferroan-bot` executable needs an existing region; the xtask owns server startup and cleanup. The [Linux live workflow](../../.github/workflows/live.yml) runs `all` against standalone and grid C# servers, plus strict Rust-region login, CAPS probes and asset checks.

## Tests

`cargo test -p ferroan-bot` checks the login request against the bytes Tranquillity's handler read and the replies it wrote (`fixtures/login`, from `cargo xtask login generate`; see [tools/login-oracle](../login-oracle/README.md)), the seed and event-queue bodies against the C# grid capture (`fixtures/caps`), the throttle blob against `fixtures/throttle/rates.json`, resends, acks and duplicate suppression against a local socket, and a handshake against a fake region and a fake seed. Those tests do not start Tranquillity.
