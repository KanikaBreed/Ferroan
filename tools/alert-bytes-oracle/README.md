# Alert bytes oracle

Runs `OpenMetaverse.Utils.StringToBytes` from the `UtopiaSkye.OpenMetaverse` 1.2.9 package (assembly version 1.2.0.0) — the assembly the pin's `Directory.Build.props` 34–35 references and `Util.StringToBytes256` (one line: `Utils.StringToBytes(str, 255)`, `Util.cs` 2865–2868 at Pin9, 2880–2882 at Pin10) hands the alert text to — over the boundary inputs behind `SendAgentAlertMessage`'s text field (`LLClientView.cs` 3232–3243, identical at both pins), and records every case's exact bytes in `fixtures/alert-bytes/str2bytes.txt`. It does not run Ferroan, builds no Tranquillity source and needs no pin checkout: the package version is the whole stack. Ordinary `cargo xtask check` does not run it.

```sh
dotnet run --project tools/alert-bytes-oracle -c Release -- fixtures/alert-bytes
```

The version check refuses any assembly other than 1.2.0.0. The recording is runtime-independent — the function is the package's own code, not a runtime table — so the fixture carries no runtime line and regenerates identically on any machine; the output is plain ASCII hex, deterministic, with no timestamps or paths.

What consumes the fixture:

- `crates/ferroan-client/src/entity_feed.rs` — `the_agent_alert_byte_rule_holds_at_every_edge_of_the_recording` compares `agent_alert`'s field bytes against the `empty`, `slash`, `embedded-nul-short`, `slash-embedded-nul-short`, `mb-straddle` and `emoji-straddle` cases, and `the_agent_alert_applies_the_slash_rule_the_agent_id_and_the_bound` against `row-alert`, `slash-mb-long` and `slash-a-long`; each comparison also checks the case's recorded input is the exact text the test feeds, so a case cannot be matched to the wrong input. The port's bound had been transcribed from the wrapper's doc comments before this recording existed, and all three of their claims are wrong — see [fixtures/alert-bytes/README.md](../../fixtures/alert-bytes/README.md).

## Regenerating the fixture

1. Move nothing: the package version is pinned above and in `AlertBytesOracle.csproj`, and the oracle refuses any other assembly.
2. Run the command above; it overwrites `fixtures/alert-bytes/str2bytes.txt`.
3. Run `cargo test -p ferroan-client`. A changed verdict fails a test where the port and the assembly now disagree; investigate before touching any expectation. The case list lives in `Program.cs`; adding a case is an edit there, in the fixture README's list, and in the case count `the_agent_alert_matches_the_recording_at_every_case_it_carries` pins in `crates/ferroan-client/src/entity_feed.rs`, which is what notices when a regenerated fixture changes shape.