# ferroan-bot

A headless viewer for the live harness. It speaks the viewer's side of login and the region circuit. It does not start a region and it does not draw anything.

The code is adapted from Aurora Viewer `crates/aurora-net` at `48cb76e830a13965ac080128bb874afedda86d69`: `xmlrpc.rs`, `login.rs`, `circuit.rs`, the throttle group's channel shares, and the seed POST. The handshake order follows that tree's `session.rs`. Inventory-offer receipts, packet-loss statistics and the dynamic throttle are not included. The region's own circuit is still ported from Tranquillity, not from this crate.

## Overview

Headless viewer in `tools/bot`: XML-RPC login, one LLUDP circuit, the seed capability, and the live-harness scenarios, each a row of `SCENARIOS` in `tools/bot/src/register.rs`.

Walk, avatars and animations drive both viewer circuits; in `animations` the watcher keeps every `AvatarAnimation` for the walker and requires `STAND` 1, `WALK`, `STAND` one number on, a started animation and its stop. Each observer identifies its peer by the full avatar update and uses that local ID for terse movement and departure. When the harness supplies a neighbour, `all` also teleports there and back. That crossing reads the source event queue. The first hop opens the destination with `UseCircuitCode`, and `CompleteAgentMovement` waits for `TeleportFinish`. The return sends `CompleteAgentMovement` on the circuit the source region kept.

`cargo xtask live run all` runs against one Tranquillity region. `cargo xtask live run all grid` runs against GridServer and two regions. The child-view scenario drives a home root and its neighbour child on separate sockets and checks which socket receives each full update.

The prim-arrival capture retains the full and terse datagrams on each observer circuit and checks their bytes against the region capture before redaction.

`cargo xtask live gate` checks the Phase 2 manifest: each required obligation names its C# baseline, its Ferroan result, and pass, skip, fail or pending. A pass is tied to the shipped baseline `xtask/src/gate_baselines/<name>.txt` and is the measured value in the C# and Ferroan evidence for that obligation, the values must agree, a missing member fails the command, an archive row compares the restored asset separately from its cache mode, and the command fails while one is absent, skipped, pending, failed, or missing either field.

### Reliability

The bot retains its count-limited retry policy.

Bot readiness requires a fresh arrival on the current circuit alongside handshake and seed completion.

The bot retains at most 4096 exhausted-send notifications for `Circuit::take_dropped`; when a caller does not drain them, the oldest notification is evicted. This notification bound does not change retry accounting or stop new sends.

## What it does

`login` POSTs XML-RPC `login_to_simulator`. The password on the wire is `$1$` plus the md5 hex. Linden Lab grid URIs truncate the password to 16 characters, as the viewer does. Tranquillity does not. `mac` and `id0` are fixed labels for this program, not a hash of the machine.

The circuit binds `127.0.0.1`. Reliable packets are resent until they are acked. `UseCircuitCode` uses the viewer's login policy (3 resends, 5 seconds). After that ack the bot sends `CompleteAgentMovement`, one `AgentThrottle` (the 6_000 kb/s group, which is 1.5 times Aurora's 4_000 kb/s setting) and `AgentHeightWidth` (1080 by 1920). `RegionHandshake` is answered with flags `0x7`: self appearance, send all cacheable objects, and an empty object cache. `StartPingCheck` is answered. `LogoutRequest` waits for `LogoutReply`.

Exhausted sends are reported through `Circuit::take_dropped`, which drains a FIFO of at most 4096 sequence IDs. If it is not drained, a new notification evicts the oldest one. Retry-window entries are still released and new sends continue. The loss regression test expires 32,768 packets over 128 windows using an injected clock and checks both bounds and continued sending.

The seed POST asks for `EventQueueGet`, `GetTexture`, `FetchInventoryDescendents2`, `FetchInventory2` and `NewFileAgentInventory`.

Readiness requires that seed request to finish, the handshake reply, and a fresh reliable `AgentMovementComplete` matching the current circuit's peer, agent and session. On return to a retained circuit, prior arrival evidence is cleared and buffered old packets are drained within a fixed bound. A new handshake and a later arrival sequence must be received; a reordered arrival is accepted on its reliable resend. The timestamp is not used as a freshness token.

A login reply over 8 MiB, or a seed reply over 1 MiB, is refused. At most 256 reliable packets stay unacked.

## Command

```sh
ferroan-bot login --uri http://127.0.0.1:9100/ --user "Test User" --start last --circuit
```

The password is `--password` or `FERROAN_BOT_PASSWORD`. The command prints `login: true`, the agent id and the simulator address. It does not print the password, the session id, the circuit code or the seed URL. `--circuit` is the handshake and a logout.

`cargo xtask live run <scenario>|all` starts the local region, runs one or all of `login`, `walk`, `chat`, `build`, `teleport`, `texture` and `inventory`, and stops the region. The report is one line per scenario. A passing `all` run has logged into the harness region. The standalone `ferroan-bot` executable needs an existing region; the xtask owns server startup and cleanup. The [Linux live workflow](../../.github/workflows/live.yml) runs `all` against standalone and grid C# servers, plus strict Rust-region login, CAPS probes and asset checks.

## Tests

`cargo test -p ferroan-bot` checks the password hash, the XML-RPC codec, resend and duplicate suppression, and a handshake against a fake region and a fake seed. Those tests do not start Tranquillity.
