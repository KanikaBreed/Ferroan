# OSSL gate oracle

The pinned `OsslGate.cs` verdicts the OSSL gate row compares against (P4.16). It compiles the pin's `Source/Phlox.ScriptEngine/OsslGate.cs` and `Source/InWorldz.Phlox/VM/VMException.cs` from the task-owned checkout named by `FerroanRef` (`FERROAN_REF`, default `~/Git/reference`) — the files are compiled from the checkout, not copied into this repository — and runs them over a matrix of `[OSSL]` configurations and scene facts. `OsslGate.cs` is BSD-3-Clause (OpenSimulator) adapted 2026 by Legion Builds; `VMException.cs` is Apache-2.0 (HalcyonGrid/phlox).

The gate's decision code is the pin's. The scene graph it reads — `Scene`, `SceneObjectPart`, `TaskInventoryItem`, `ILandObject`, `EstateSettings`, `ScenePermissions`, `ScenePresence`, `PermissionMask`, `ThreatLevel` and `LoggerProvider` — is the stub set in `Stubs.cs`, in the pin's own namespaces and with the pin's expressions, so the gate runs unmodified against fact-driven worlds. Those stubs are world doubles, not a reimplementation of the decision. Nini 0.9.2.16 and OpenMetaverse 1.2.9 are the packages Tranquillity ships (`Directory.Build.props`), so `UUID.TryParse`, `Vector3` and the config parser are the pinned ones.

```sh
cargo xtask ossl-gate-oracle generate
cargo xtask ossl-gate-oracle verify
```

The task checks the `OpenSim-Tranquillity` pin of [REFERENCES.md](../../docs/REFERENCES.md) out under `.scratch/oracle-sources` (the shared reference checkout is only read) and builds into `.scratch/ossl-gate-oracle/artifacts`. `generate` writes [fixtures/ossl-gate](../../fixtures/ossl-gate/README.md); `verify` runs again and fails if any file differs. It reads at most one byte more than the generated file, so an oversized file is a mismatch and is not read whole. It is not part of `cargo xtask check`, and it does not start a region. The Rust fixture test that consumes these files runs under `cargo test` without this tool.

It records two files:

- **`cases.txt`.** 60 synthetic `[OSSL]` configurations. Each block carries the `ini` text, the host owner and position, the item and land facts, the estate, grid-god, administrator and presence facts the decision reads, the master switch and threat maximum the pin resolved, one `master`/`test`/`check` line per call with its answer (the reason or thrown text, verbatim), and the parse warnings the pin logged. A configuration the pin's constructor rejects (a value that is neither `true` nor `false`) is marked `construct-error`. The matrix covers the section pick, the threat words (including the pin's missing `Nuisance` case, [TB255](../../docs/TRANQUILLITY_BUGS.md)), `true`/`false` lines, owner and creator UUID grants, every role token under an empty scene, under a matching fact, and under a matching fact with an item owned by someone else (the grant and refusal directions of the `ownerId` choice, `OsslGate.cs` 216), the zero parcel group and the item-versus-host owner choice, the two prim-owner refusals and the no-modify grant beside them, the `(OWNER)` prefix, and the OpenMetaverse `UUID.TryParse` boundaries.
- **`shipped.txt`.** The shipped `config-include/osslDefaultEnable.ini`, embedded at build time from the pin, expanded with the pin's Nini (`ExpandKeyValues` then `ReplaceKeyValues`) and read by the pinned gate under an empty scene — the row's `NoWorld` stub, which grants no role token. It records the gate's master switch and threat maximum, the master-switch answer, and nine `test` calls spanning the shipped `Allow_` shapes.

`digest.txt` is SHA-256 of `cases.txt` and `shipped.txt` joined, hex and a newline.