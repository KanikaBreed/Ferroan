# Hypergrid V2 plan

Hypergrid V2 is a second, more secure protocol for travel and services between grids. It runs beside the Hypergrid every OpenSim grid speaks today (V1). Two grids that both speak V2 use it with each other; every other grid keeps V1, unchanged. Ferroan builds it as an opt-in extension ([D158](../DECISIONS.md)). The rows are in the Hypergrid V2 section of [TASKS.md](../../TASKS.md).

**Source.** The maintainer's design draft, `Docs/feature/hypergrid-v2/DESIGN-hypergrid-v2.md` on the maintainer's Tranquillity branch `docs/hypergrid-v2` at `b9a59e45bb` (21 November 2026, not yet published), based on a code study of Tranquillity `develop` at `1407e26ffb`. It builds on Trusted Hypergrid, whose ADR, design and recon documents are in the reference at Pin10 under `Docs/feature/trusted-hypergrid/`. A design review against Pin10 on 4 December 2026 found the draft sound in shape and listed the changes below as conditions for release.

**Release condition.** V2 ships after P1.14 shows V1 round-trip parity with Pin10 and stock OpenSimulator. The wire specification, the conformance vectors and the signing library can start earlier, because they depend on nothing in Phase 1.

## What V2 is

Six pieces, each aimed at one way V1 can be abused:

- **Grid descriptor.** Each grid publishes a signed descriptor at a fixed well-known HTTPS path on its gatekeeper: its name, gatekeeper and alias URLs, its V2 service endpoints, its current and next key, and the versions it speaks. A peer trusts a key for an origin only after fetching the descriptor from that origin.
- **Signed requests.** Every V2 call between grids carries an HTTP message signature (RFC 9421) with the sending grid's Ed25519 key over the method, the full target URI, the content type and an RFC 9530 content digest. A request signed for one grid is worthless at another.
- **Travel assertion.** The home grid signs a short, typed statement for one destination: this user, on this visit, with these capabilities, valid for about a minute and usable once. The destination checks it with the home grid's pinned key, with no callback.
- **Identity binding.** A foreign user is recorded as the pair (stable home identity, user UUID). No other grid can present that UUID for rights bound to it.
- **Visit capabilities.** The assertion names what the visited grid may do on the user's behalf (appearance, suitcase, referenced assets, IM, friends status, profile). The home grid checks every call against the open visit and revokes the grant when the visit ends. Session IDs stop being proof of anything between grids.
- **Downgrade protection.** A V2 grid can ask peers that have verified it to refuse V1 calls that claim to come from it, for a bounded time.

Operators choose how much V1 they accept with a V1 profile (`Open`, the default; `Restricted`; `Off`) and how their own users may travel to V1-only grids (`Allow`, `Warn`, `Deny`).

## How it fits a mixed grid

Across grids, Ferroan talks V1 to stock OpenSimulator and to Tranquillity at the pin, unchanged. Within a grid that advertises V2, a Rust federation boundary (gatekeeper, user agent service and the HG service endpoints) faces other grids, and the grid's own C# services and regions sit behind it on their stock connectors. A C# region that calls visitor-supplied URLs, performs its own callback or starts onward travel needs a trusted local adapter or the Rust replacement for that path. A grid that cannot enforce this does not advertise V2. Tranquillity does not need a V2 release for any of this ([D7](../DECISIONS.md)).

There is no C# oracle for V2. Its evidence is a published, versioned wire specification, standards test vectors (RFC 9421, RFC 9530, the token format), vectors from an independent implementation where one exists, and campaigns between two Ferroan grids. V1 and Trusted Hypergrid V1 behavior are still checked against Pin10.

## Changes the draft needs before release

These come from the 4 December review. Each is closed by the row named.

1. **No legacy route may bypass a V2 grant** (HG2c). List every public ingress, including V1 asset and inventory routes, and what each may authorize. A resource deliberately public to V1 clients is documented as public and left out of the per-visit promise. A grid advertises only what its deployed routes enforce.
2. **First arrival does not inherit UUID-based rights** (HG2a). A descriptor proves control of a grid, not ownership of every UUID it asserts. Reserve local and system identities. Match historical estate, parcel, group or object rights only after an explicit verified binding. Uniqueness is enforced atomically.
3. **Identity survives key changes; loss is recoverable** (HG1d). A stable grid identity, a descriptor generation number, activation and retirement times, proof of possession by the next key, and a verifiable key history for peers that were offline. A stolen key or a sold domain freezes privileged bindings until an audited recovery. A new domain owner never inherits the old residents' rights.
4. **Origins are proven one by one** (HG1c). Fetch the descriptor from a fixed path on the intended HTTPS origin. `/helo`, grid info and incoming key ids are hints. Each alias and service origin is verified on its own before it gets routing or downgrade authority. Specify scheme, port, path-prefix hosting, IDNA, IPv6 and two tenants on one host.
5. **One transaction model for admission, hand-off and revocation** (HG2a, HG2b). The assertion is bound to the circuit the gatekeeper accepts. `(issuer, jti)` is consumed once across all replicas. Visits are `pending`, `active`, then `closed`, with a deadline for the viewer to attach and defined behavior when an acknowledgement is lost. On onward travel the previous grid stays recoverable until the next accepts, then loses its authority.
6. **An exact signing profile** (HG1e, HG1f). The required covered components, `created`, `expires`, `nonce` and `keyid` as signature parameters, the digest recomputed over the bounded body before parsing, and signed responses bound to their request. Replay protection is a durable, atomic nonce store with per-peer and global quotas that refuses new work when full rather than evicting. Travel gets a smaller clock tolerance than ordinary requests.
7. **Consistent downgrade rules** (HG2c). States for unknown, verified, temporarily unreachable, expired and administratively reset. Only a verified origin can set its policy. A signature failure or timeout never retries a protected operation over V1. HTTPS is required throughout V2, including the local rig (with a test CA). The viewer's IP is an optional risk signal, not proof.

Scope names are only the start of authorization (HG3a to HG3d): every protected operation resolves the signing peer, visit, subject, operation, target and current home-side policy from authoritative state, bounds bytes, batches and recursion, and rechecks at commit. Revocation stops future reads and writes; it cannot recall bytes already sent.

## Building blocks in Rust

Candidates, to be confirmed by each row's dependency review (resolved features, transitive licences, advisories). Each is compatible with Ferroan's licence now and with a later MIT core.

| Need | Candidate | Licence |
| --- | --- | --- |
| Ed25519 keys and signatures | `ed25519-dalek`, strict verification, checked against Trusted Hypergrid's key files and fingerprints at Pin10 | BSD-3-Clause |
| HTTP message signatures | `httpsig` with `httpsig-hyper`, behind Ferroan's own profile checks | MIT |
| Tokens (descriptor, assertion) | Compact JWS with a distinct protected `typ` per document and the fully specified `alg` `Ed25519` (the draft's `EdDSA` name is deprecated by RFC 9864); `jwt-compact` is a candidate | Apache-2.0 |
| Outbound HTTPS | The existing `reqwest` with rustls ([D16](../DECISIONS.md)): no redirects, no environment proxy, bounded time and bytes, resolve once, check every address, connect only to checked addresses with the original host name for TLS | MIT or Apache-2.0 |

New code goes in `ferroan-services` and `ferroan-robust` (`hypergrid` modules, public and internal routes mounted separately), with a federation client, the signing profile and stable limit ids in `ferroan-http`, `ferroan-config` and `ferroan-diag`. A small shared wire crate is added only if the region and Robust both need it.

## Decisions to record before the rows that need them

D158 settles that V2 is built. Four entries follow, each before the first row that depends on it:

- **Protocol and conformance**, before HG1e: the additive public routes, the versioned wire specification, the negotiation matrix, V1 defaults, and the evidence required for a protocol with no C# oracle. It records each deliberate departure from Trusted Hypergrid's ADRs.
- **Authority and operations**, before HG1c and HG2a: the grid and principal identity model, origin proof, rotation and recovery, replay and visit transactions, scope enforcement, downgrade-state lifetime, and which service decides each question on a mixed grid.
- **Storage and rollout**, before HG1b: separately versioned extension tables on all three databases, migration and rollback (pins and protected identities are kept or their service is explicitly suspended), and which topologies may advertise V2.
- **V1 differences and provenance**, before HG0a: real V1 bugs are reported privately first and fixed in both implementations ([D7](../DECISIONS.md)), then the pin moves ([D21](../DECISIONS.md)); policy choices such as first-seen identity pinning and the `Restricted` profile are recorded as such; new code's licences and authorship are recorded ([D4](../DECISIONS.md), [D13](../DECISIONS.md)).

## Open questions and recommendations

| Question | Recommendation |
| --- | --- |
| Token format | Compact JWS, `alg` `Ed25519`, distinct protected types, published exact-byte vectors. Settle the descriptor's media type. |
| A specification for other implementers | Publish a versioned specification with conformance vectors before any grid advertises V2, and invite OpenSimulator and Tranquillity maintainers to review it. |
| Client IP | Bind travel to the circuit. An operator may compare the address at first attachment. Omit the IP claim when unused. |
| Revocation latency | Check home-side grants on every protected call. Short admission assertions, short renewable visit leases, signed revocation. |
| Region policy | A grid-wide minimum; a region can tighten admission or travel, never relax a pin, grant, revocation or V1 restriction. |
| Content wire format | Bounded, versioned JSON manifests inside the signed profile; asset bytes transferred separately (AS13). |
| V1 object hashing | Per-grid hashes of the bytes stored; a shared object hash only for negotiated V2 content ([ASSET_SYSTEM.md](../ASSET_SYSTEM.md)). |
| Trusted status and export | Keep [D28](../DECISIONS.md)'s stricter-of-creator-and-grid rule: trust can satisfy a grid condition, never override a creator's refusal. |
