# Wind oracle

Runs the pinned wind stack — `OpenSimTerrainCompressor.CreateLayerDataPacketStandardSize` for the wind
`LayerData` bytes, `WindVolumeStore`, `WindVolumeConsole`, `WindValues.ReadFinite` (internal, by
reflection), `SimpleRandomWind` (internal, by reflection) and Nini 0.9.2.16's `IniConfigSource` getters
— and records every verdict in `fixtures/wind/round.json`. It does not run Ferroan and does not start a
region. Ordinary `cargo xtask check` does not run it.

```sh
cargo xtask wind generate   # write fixtures/wind/round.json from the pin
cargo xtask wind verify     # rebuild and require the same bytes
```

The task resolves the pin through `FERROAN_REF` (Pin10) and builds under
`.scratch/wind-oracle/artifacts`, so the reference tree stays untouched. No runtime is demanded: the
verdicts depend on the pinned sources and packages (nini-core 0.9.2.16, UtopiaSkye.OpenMetaverse 1.2.9),
not on the .NET patch level.

What the fixture records:

- `windHeader` — the header of the `LayerDataPacket` the pin's own construction path produces:
  `Header.Reliable`, `Zerocoded`, `Resent` and `AppendedAcks`, the packet `ID` and `Frequency`, the flag
  byte `ToBytes()[0]` after `SendWindData`'s one `Header.Zerocoded = true` line, and the four
  `Helpers.MSG_*` constants. It is measured on the assembly the pin ships
  (UtopiaSkye.OpenMetaverse 1.2.9, libopenmetaverse `a3596616`), so the wind packet's reliability comes
  from the pinned code and not from a reading of `SendWindData` alone.
- `packets` — for nine fixed 16x16 X/Y matrices (zeros, flat, gradient, spike, negatives, precision,
  wide, ramp, huge_range), the exact `LayerDataPacket.LayerData.Data` bytes the pinned compressor produces with
  `TerrainPatch.LayerType.Wind`: the group header, the per-patch quantized encoding, the end marker and
  its `BytePos + 1` trailing byte. Each matrix value's bit pattern is recorded beside it, so the Rust
  `BitPack` output can be compared value by value, not just in length.
- `store` — `WindVolumeStore` verdicts under a fixed clock: every validation rule with its error code,
  the rule-before-cap ordering, the object and region caps (a nil creator skips the object cap), handle
  counting across `Clear`, expiry (`Count`, `Sample` and `List` ignore expired volumes; `PruneExpired`
  frees them), falloff sample values including the speed clamp, the cylinder's vertical falloff band and
  custom limits.
- `console` — `WindVolumeConsole.List` and `Clear` text: the header with the region cap, one line per
  volume with the `0.##` floats and the integer seconds left, and the whole clear-argument matrix
  (no args, `all`, `ALL`, a handle, `object` with a UUID, the usage errors, weather off). The
  `rounding` scenario carries three volumes, each with its recorded create handle: the format's exact
  binary midpoints (1.125, 0.125, 2.625, 0.625, 3.625, -0.625), which pin the rounding mode — half away
  from zero, negatives included — and not only the digit count; the values whose exact binary form sits
  below the midpoint their seven-significant-digit spelling reaches (1.135, 2.675, 0.615, which the pin
  prints 1.14, 2.68 and 0.62); and centres past seven significant digits (100000.13, 1234567.9, -1.135,
  which print 100000.1, 1234568 and -1.14). A custom pattern rounds that spelling and not the exact
  value, so the last two groups are what tell the two rules apart.
- `values` — `WindValues.ReadFinite` verdicts and the exact warning text, including the non-finite
  spellings (`NaN`, `Infinity`) and the throws Nini propagates (`inf`, `abc`), with the default value
  substituted in the warning.
- `nini` — `IniConfigSource.GetBoolean`, `GetInt` and `GetFloat` verdicts for the key set the wind
  module reads, one line per key carrying all three getters; a throw records its exception type name. The table carries 42 keys, four integer and two float of them written with `_` digit separators (`1_0`, `1_000`, `_7`, `7_`, `1_0.5`, `1_0e1`): every one throws here and is refused by Rust's `parse`, which takes `_` only in a literal.
- `param` — `WindModule.WindParamSet` over a reflected plugin registry: the stored strength after a finite set, after each of NaN, +Infinity and -Infinity (refused, with the pin's warning line and the value unmoved), after a second finite set, the unknown-plugin throw with its message, and the three `SetUpdateRate` console lines for `1_000`, `7` and `0`. The module's static logger is captured through `LoggerProvider.LoggerFactory`, which `DeferredLogger` rebinds on, and restored afterwards. The section's second scenario, `console_grammar`, measures the two conditions the console gate is reached through — the single-argument `float.TryParse` and `float.IsFinite` (`WindModule.cs` 379–383) — over 25 texts under the fixed invariant culture, recording `set <bits>`, `not_finite` or `refused` for each. The section's third scenario, `initialise_rate`, records `WindModule.Initialise`'s rate gate (`WindModule.cs` 79–88) over five ini cases — `wind_update_rate` 0, -5, 1, absent, and no `[Wind]` section at all — as the module's `m_enabled` and `m_frameUpdateRate` beside the warnings written, so the below-1 line a region start produces is compared against the pin's own text and not only against the console's different `SetUpdateRate` answer (353).
- `weather` — `WindModule.CreateWindVolumes` over a `[Weather]` section: `Enabled` and the six resolved limits, with the warning text of every key the invariant integer and float styles refuse. Three of the seven values are underscore-separated, so the section records the pin's default-and-warn path for the same text Nini's getters throw on. Its second scenario, `limits_non_finite`, puts `NaN`, `Infinity`, `-Infinity` and `nan` in the four float keys, which `ReadNumber`'s `float.IsFinite` half refuses (477) with the same warning and the key's default, so the finite check is recorded and not assumed.
- `plugin` — `SimpleRandomWind`'s identity strings, `WindParams`, the 256-cell contract, the band and
  the cell-lookup invariants, parameter get/set including the unknown-parameter throw message, and the
  `WindConfig` strength reads. The plugin's random cells are asserted structurally only: `Random.Shared`
  values are not comparable across the two implementations.

What consumes the fixture:

- `crates/ferroan-scene/src/wind_oracle_tests.rs` — replays every scenario through the Rust port and
  requires the same rendered lines; the packet cases compare the Rust compressor's bytes against the
  recorded hex.

Divergences are recorded in `docs/found/Q570.md`: Nini's thousands-separated `"1,0"` (the pin reads it
as 10, Ferroan refuses it), the console parameter's group separator (the pin's culture reads `1,024` as
one number, Ferroan refuses it, and `console_grammar` measures both sides over 25 texts), and the
console text for floats whose shortest .NET rendering and Rust `Display` disagree.

## Regenerating the fixture

1. Point `FERROAN_REF` at the Pin10 checkout.
2. `cargo xtask wind generate` — overwrites `fixtures/wind/round.json`.
3. `cargo xtask wind verify` — must pass against the same tree.

The output is deterministic on Linux: no timestamps, no paths, no random ids, and the culture is fixed
to invariant so the warning text does not move with the machine.