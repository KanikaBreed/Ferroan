# Sky and water frames

`frames.json` is the output of [the sky and water oracle](../../tools/skywater-oracle/README.md) at pin `7dbaf74dd6d4c520d31875b7e37a31fade29323a` (Pin10). It has two halves and a header. The header names the pin, the four `Source/OpenSim.Framework` files the recording came from, and `asset_type_texture`, which is `(sbyte)AssetType.Texture` read from the NuGet package. `frames` holds six entries, `sky_default`, `sky_fixed`, `sky_degenerate` and `sky_scaled` beside `water_default` and `water_fixed`; each is the pin's own dump of the frame's fields, the notation its `ToOSD` and `ToWLOSD` wrote, and the `[id, type]` pairs its `GatherAssets` gathered, sorted on the id's text. `sky` and `water` hold 38 reads.

Each read is the frame it started from (`start`), the name the call was given (`frame_name`), the form (`form`, `asset` or `windlight`), the body's notation (`input`), the fields the frame held after it (`fields`), the notation the frame wrote back in that form (`again`), and the exception the call threw (`error`, `"<Type>: <message>"` or null). `fields` is the subset the read was written to show, so a round trip carries all 46 sky fields and the fourteen water ones while `absorption-two-distinct` carries only `abscoef_a` and `abscoef_b`. A read that threw carries null for `fields` and `again`, because the pin's exception is the observation and what the frame held at that point is not.

`crates/ferroan-scene/tests/sky_water_frames.rs` compares both halves. It rebuilds each frame from the recorded fields and requires the notation, the gathered ids and the field dump to be the pin's; it replays each read into a fresh frame and requires the same fields, the same notation written back, and the same refusal — a `NullReferenceException` against `FrameError::NotAMap` and a `FormatException` against `FrameError::InvalidVector` naming the same cast. It also requires the port's own `Default` to be the pin's field initialisers for both default frames.

Two of the recorded answers are reference behaviour the test asserts rather than hides. `absorption_config`'s second element is read into `abscoef_a` again at `ViewerSky.cs` 335, so `abscoef_b` keeps what the frame held (TB280), and `uuid-forms` shows the pin's string-to-`UUID` cast refusing a braced upper-case id and one character short of 36 where `Llsd::as_uuid` would take both; `sky.rs` `osd_uuid` routes that form through `omv_uuid`. One difference the test tolerates and only that: `ferroan_llsd`'s shortest real text breaks an exact tie the other way from .NET's, so five of the 38 reads carry a real whose last digit differs while the `f64` is the same. Every other byte has to match, and `docs/found/Q569a.md` records the value, the count and why the fix is not in this item.

Regenerate from a clean pin checkout:

```sh
cargo xtask skywater generate
cargo xtask skywater verify
```
