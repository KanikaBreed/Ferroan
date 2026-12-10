# Architecture

Ferroan is a Cargo workspace. Crates move from Planned to Implemented when their code lands.

This file keeps one line per crate. Each crate's README holds its detail: what it ports, from which C# files, its limits, its fixtures and what is still missing. Update the crate's README with each change, and its line here only when a crate is added, removed or changes purpose.

## Implemented

| Crate | Purpose | Phase | Status |
| --- | --- | --- | --- |
| [`ferroan-types`](crates/ferroan-types/README.md) | Packet-order value types: UUIDs, vectors, quaternions, colours, texture entries, extra parameters, prim shapes, permission masks | 0 | Done |
| [`ferroan-db`](crates/ferroan-db/README.md) | sqlx pools for SQLite, MySQL and PostgreSQL, the migration-version check, and a pool close that waits until every connection is closed | 0 | Done |
| [`ferroan-config`](crates/ferroan-config/README.md) | Tranquillity INI loading | 0 | Done |
| [`ferroan-diag`](crates/ferroan-diag/README.md) | Limit readouts, recent events and diagnostic dumps | 0 | In use by the region and Robust |
| [`ferroan-log`](crates/ferroan-log/README.md) | Logging: stdout, `LOGDIR`, JSON, OTLP and the remote console | 0 | In use by the region and Robust |
| [`ferroan-llsd`](crates/ferroan-llsd/README.md) | LLSD in XML, binary and notation | 0 | Done |
| [`ferroan-http`](crates/ferroan-http/README.md) | Robust forms, XML replies, LLSD over HTTP, and the `ControlPlaneAccess` trusted-host policy shared by the region and the grid services | 0 | Done |
| [`ferroan-protocol`](crates/ferroan-protocol/README.md) | LLUDP messages from the message template, framing and reliability | 0 | Done |
| [`ferroan-capture`](crates/ferroan-capture/README.md) | Capture files, the HTTP logging proxy and redaction | 0 | Done |
| [`ferroan-bot`](tools/bot/README.md) | Headless viewer for the live harness (`tools/bot`) | 0 | Done; scenarios grow with each phase |
| [`xtask`](xtask/README.md) | Repository tasks: checks, oracles, fixtures and the live harness | 0 | In use |
| [`ferroan-testkit`](crates/ferroan-testkit/README.md) | Dev-only test helpers: temp dirs that leave nothing behind on drop and a panic-catching test body for database teardown | 0 | In use by the crates whose tests write scratch space |
| [`ferroan-services`](crates/ferroan-services/README.md) | Grid services behind Robust's routes | 1 | In progress: several services implemented (see the guide), including estates and Experiences (off unless listed, as in the shipped grid ini) and the inventory service reads (gated on the connector list the same way, and SQLite only); the inventory service writes, grid and login planned |
| [`ferroan-robust`](crates/ferroan-robust/README.md) | The grid-services process | 1 | Serves the implemented services beside C# Robust |
| [`ferroan-client`](crates/ferroan-client/README.md) | Region side of one LLUDP circuit, the seed capability and the event queue | 2 | In progress |
| [`ferroan-region`](crates/ferroan-region/README.md) | The region process, registered with C# Robust, with the rez worker that reads a rezzed item and its asset for the frame's plan (Q73) | 2 | In progress; gate pending |
| [`ferroan-scene`](crates/ferroan-scene/README.md) | The frame thread, terrain, stored prims, parcels, estates, OAR loads, the routing that hands shape-only prim changes to the worker's in-place re-cook, and the inventory-rez plan the region's rez worker drives, recorded by `tools/rez-oracle` and checked by `cargo xtask rez verify` (Q73) | 2 | In progress; gate pending |
| [`ferroan-physics`](crates/ferroan-physics/README.md) | Jolt physics for one region (the only crate that links Jolt) | 3 | In progress |
| [`ferroan-scripting`](crates/ferroan-scripting/README.md) | The script thread, the C interface to SLua, YEngine state and the engine routing that refuses a script only YEngine can compile (the only crate that links SLua) | 4 | In progress; the `ossl` and `iw` tables route every declared name and the region frame installs the `[OSSL]` master switch (Q418), and the `ll`, `os`, `iw` and `bot` function bodies remain |
| [`ferroan-regex`](crates/ferroan-regex/README.md) | The .NET regular-expression engine | 4 | Parse, match, replace and timeouts done |
| [`ferroan-format`](crates/ferroan-format/README.md) | Composite format items from .NET `string.Format` | 4 | Numeric formats done; dates later |
| [`ferroan-script-link`](tools/script-link/README.md) | Downstream binary that links the script engine (`tools/script-link`) | 4 | Done |

Other tools are not crates: the [live harness guide](tools/live/README.md), the [Tranquillity capture patch](tools/capture/README.md), and the C# oracles under `tools/*-oracle`, each with its own README.

The circuit answers `AgentWearablesRequest` after four seconds with the seated wearables, and `AgentCachedTexture` with `HandleAgentTextureCached`. Arrival seats the login appearance; the constructor outfit is used only when that login carries no appearance. The cached reply is zerocoded when that form is not larger. A reply past one datagram is refused and the circuit stays up. `UploadBakedTexture` on the seed is the two-stage local uploader when the cap is `localhost`, an external URL when the setting is any other non-blank string, and absent when the setting is missing or whitespace. An empty second POST is refused with status 400 and the uploader stays registered. A non-empty body is stored as a temporary local asset under a random id. That id is not sent to the asset service. Every bake reply carries `text/html;charset=UTF-8`, the type C# sends because neither handler sets one, and another method on either stage is 404. A POST to an uploader already used reaches the caps listener's no-handler branch, which follows `BaseHttpServer`: by the whole `Content-Type` header, none, `text/html` or an LLSD type is 404 with no body, and any other type is 200 with no body. That branch is only for a path with no handler: a request to `/` is 404 with no body and closes, as `BaseHttpServer` dispatches the root first, except `application/json-rpc`, whose body is read under `region.cap-body-bytes` and classified by a port of LitJson's lexer and parse automaton (`crates/ferroan-client/src/json_rpc_root.rs`): an object, or a body LitJson refuses, is 200 with no body as `HandleJsonRpcRequests` answers, and an empty body or a top-level array or number, whose cast to `OSDMap` throws, is 500, as is a body whose reading reaches a number only `ulong` holds, which `JsonMapper.ReadValue` fails to unbox as `long`, and a registered cap that refuses a method answers its own 404 with `text/html;charset=UTF-8` (`FetchInventory2` and `FetchLib2` are `SimpleOSDMapHandler("POST")`). `GetTexture`, `GetMesh`, `GetMesh2` and `ViewerAsset` read the local bakes before the asset service, as `RegionAssetConnector.Get` reads its cache first, so a bake fetch never leaves the region. `ValidateBakedTextureCache` is compared as a pure function. Arrival does not run it. The `bakes` live scenario compares one account's wearables, cached-texture reply and upload with a C# capture.

## Planned

### Programs

| Program | Replaces | Phase |
| --- | --- | --- |
| `ferroan-robust` | The rest of Robust: inventory, grid, login, hypergrid, money. Several services already run (see the [crate guide](crates/ferroan-robust/README.md)) | 1 |
| `ferroan-region` | The rest of the region simulator beyond grid login and one circuit | 2 |
| `ferroan-tools` | OAR and IAR tools, migration helpers, admin utilities | 5 to 7 |

### Server crates

| Crate | Purpose | Phase |
| --- | --- | --- |
| `ferroan-assets` | The new asset backend: catalog, storage plugins (SeaweedFS, S3, local files), checks, integrity, import and sync ([ASSET_SYSTEM.md](docs/ASSET_SYSTEM.md)) | 1 |
| `ferroan-modules` | Land, estates, groups, inventory transfer, map, dynamic textures | 5 |

## Where code comes from

Ferroan is MIT ([D162](docs/DECISIONS.md)); Aurora Viewer is a reference only and no Aurora code is copied (D11 withdrawn). `ferroan-llsd` began as an adaptation of `aurora-llsd` and was rewritten from libopenmetaverse's LLSD sources and the C# oracle fixtures for the MIT relicense (Q405); it holds no Aurora code. The .NET calls those readers depend on (`DateTime.TryParse`, `new Uri`, `XmlTextReader`'s encoding detection) are ported from dotnet/runtime v10.0.14 (MIT) into `date_parse.rs`, `dotnet_uri.rs` and `xml_encoding.rs`. `ferroan-protocol` began as an adaptation of `aurora-msg` and was rewritten for the MIT relicense (Q406) from libopenmetaverse's `ProtocolManager.cs`, `_Packets_.cs`, `Helpers.cs` and `Quaternion.cs`, Tranquillity's `LLUDPServer.cs` send path and the C# oracle fixtures; it holds no Aurora code. The `ferroan-bot` login, XML-RPC, circuit, throttle and capability code began as adaptations of Aurora's `aurora-net` and was rewritten for the MIT relicense (Q408) from libopenmetaverse's `Login.cs`, `Simulator.cs`, `AgentThrottle.cs`, `Caps.cs` and `EventQueueClient.cs`, Tranquillity's login handler, `LLUDPClient.cs` and event queue, and the C# oracle fixtures; the bot's `session.rs` handshake order names Aurora's `session.rs` as a reference, which the maintainer ruled acceptable (D162). Physics triangles follow PrimMesher and Meshmerizer ([D109](docs/DECISIONS.md)). The message template Ferroan generates from is libopenmetaverse's, with one block added: the `EstateBlock` Tranquillity's `SendInstantMessage` writes at the end of `ImprovedInstantMessage`. It takes nothing from the Second Life viewer template (Q409). Decoding records absent trailing blocks so capture re-encoding keeps their omission. Texture entries, extra parameters and shape quantizers follow libopenmetaverse; those `ferroan-types` files were rewritten for the MIT relicense (Q407) from the C# sources and oracle fixtures and hold no Aurora code. Permission folding is ported from Tranquillity. Packet quaternions use OpenMetaverse `Quaternion.ToBytes`. Other C# code Aurora lacks is ported from libopenmetaverse and Tranquillity ([D12](docs/DECISIONS.md)). Revisions are pinned in [REFERENCES.md](docs/REFERENCES.md). The template differences are listed in [docs/PROTOCOL.md](docs/PROTOCOL.md).

The current compatibility target is [KanikaBreed/OpenSim-Tranquillity](https://github.com/KanikaBreed/OpenSim-Tranquillity) `dev-build` at `41f18f983bb2bfc82e033fed410d361ba57d5aa4` (Pin9, [D21](docs/DECISIONS.md), [D144](docs/DECISIONS.md)): Pin8 `c401bceecd` (OpenSim-NGC `develop` `923a4cd70b` plus the maintainer's 29 open PRs #499 and #503 to #530) plus the 13 Jolt commits of OpenSim-NGC PR #550, named in [REFERENCES.md](docs/REFERENCES.md). Pin9 changes only the Jolt module, its tests and its harness: JoltPhysicsSharp 2.22.0 and, on linux-x64, a deterministic joltc `886e0886` (Jolt `e77f1755`) whose harness baseline is `det-886e0886-linux-x64`. The region follows the fixed trusted-host parsing and refresh, watches pending viewer connections, clears stranded GridUser state at startup, and continues cleanup after an individual service notification fails. Packet layouts are unchanged. `RegionStore` is SQLite 48, MySQL 71 and PostgreSQL 62 since Pin8 (two indexes, #507); SQLite 47 added `prims.LinkNumber`. Pin5's SQLite `UserAccount` version 5 and `os_groups_Store` version 2 stay. Pin6 raises PostgreSQL `MuteListStore` to version 2; Pin7 changes no schema. Groups V2, server-side baking and the script-engine choice are in the pin and are not ported here. [Pin3's source review](docs/PIN3_REVIEW.md) accounts for the commits Pin3 carried and maps terrain, parcel, crossing and service changes to their later tasks.

## Vectors and quaternions

`ferroan-types` stores vectors and quaternions as `glam` values and writes each field on its own, little-endian, as OpenMetaverse does; the [crate README](crates/ferroan-types/README.md) has the wire forms.

## Rules that shape the code

- **Wire compatibility.** Every crate that talks to the outside speaks exactly what the C# server speaks, so Rust and C# pieces can share a grid ([D2](docs/DECISIONS.md)).
- **Unsafe code in two places.** The workspace forbids unsafe code. `ferroan-physics` allows it only in the `native` module, wrapping Jolt. `ferroan-scripting` allows it only in the `executor` module, wrapping Linden's SLua engine through the C interface ([D123](docs/DECISIONS.md)). The build compiles the pinned engine from a patched copy in `OUT_DIR` ([D167](docs/DECISIONS.md)): the LSL compiler routes `os*` calls to the `ossl` table and `iw*` calls to `iw` under their full names, and picks an overloaded builtin's form by argument types. A second fingerprint covers that patch. Every unsafe block in those crates needs a `SAFETY` comment covering ownership, lifetime, threading and bounds.
- **Threads.** tokio runs networking and services. The region frame loop, Jolt and the SLua engine each get their own thread ([D6](docs/DECISIONS.md)). Linden's engine requires that each VM environment be used by one thread at a time.
- **No plug-in loading.** Region modules are compiled in. Third-party C# modules cannot load into Ferroan.
- **One file per script oracle recording (Q432).** Each recording set of `tools/script-oracle` is its own file under `tools/script-oracle/Sets/`, found by reflection, and writes its recording, its inputs and its own `<set>.sha256`; no row edits a joined digest or a set listing, so open rows do not collide on the oracle's files. The recipe is in [tools/script-oracle/README.md](tools/script-oracle/README.md).
- **One file per host binding (Q432b).** Every pure script function binding of `ferroan-scripting` is its own file under `crates/ferroan-scripting/src/bindings/`, holding the C++ trampoline and one machine-readable marker per function id; `build.rs` scans the directory and generates the C++ enum, the registration table and the Rust constants and dispatch from the one scan, so the ids cannot drift between the shim and Rust. A function row adds its binding file and edits no shared file on that side; its Rust body goes in `src/functions/` and the generated dispatch names it as `crate::functions::<rust>`, so the row also re-exports it from `src/functions/mod.rs`, the one shared file a row still edits. The recipe is in [docs/plans/PHASE4-SCRIPTING.md](docs/plans/PHASE4-SCRIPTING.md).
