# vector-render-oracle

Records what the pinned `VectorRenderModule` does with a draw list and its extra parameters, for `crates/ferroan-modules` (Q602, P5.61). It does not start a region, an HTTP server or the live harness. **It is not part of `cargo xtask check`.**

## What it runs

`Source/OpenSim.Region.CoreModules/Scripting/VectorRender/VectorRenderModule.cs` at the pin `docs/REFERENCES.md` names for `OpenSim-Tranquillity` (Pin10, `7dbaf74dd6`), compiled against `OpenSim.Region.CoreModules.csproj`, which brings SkiaSharp and CoreJ2K with it.

Five things come from the pin's own code and nothing is reproduced for them:

- the clamped size and `IsReuseable`, through the public `ConvertData` (135–138), which is `Draw` (290–489);
- the background colour, through the private static `ParseColor` (190–203) by reflection, which is what `Draw`'s `bgcolor` branch (388–395) resolves to as well;
- the raw integer read, through the private `parseIntParam` (491–506) by reflection, over the spellings the parameter strings reach;
- the colour-name table, by reading the private static `s_namedColors` (213–216) the module builds at run time from `SKColors`;
- the decode of each of the ten files under `fixtures/vector-render/formats`, through `SKImage.FromEncodedData` (1020), which is the call `ImageHttpRequest` (994–1028) makes of the response body.

## What is reproduced, and why

`Draw` builds its `SKBitmap` and `SKCanvas` at 442–453 and disposes them at 485–487, and the only bytes that leave the method are the J2K codestream (469), so **the pre-encode bitmap is not observable from a return value**. The oracle therefore rebuilds 442–454 itself: the bitmap at the size the parse reports, the clear of 439–453 in `SKCanvas`, and the private `GDIDraw` (558–933) by reflection. The pixels are read back as the bitmap's raw rows and hashed; a bitmap up to 4096 pixels is also recorded in full as base64.

The parameter walk (294–429) is transcribed into the oracle as `Harness::Parse`, because `Draw`'s locals are not reachable. One thing keeps that from being a round trip:

- the transcribed width and height are compared with the size the pin's own `ConvertData` returned, and the recording carries `parse_crosscheck` for each case. It is a defect in the recording, not in the port, when that is false.

The **alpha clamp** (363–384) is the one piece with no pin code to call: it has no accessor, no static and no method, and `parseIntParam` returns the raw parse rather than the clamp. It is transcribed line for line and recorded with every case. The transcription is checked against the port's own, twice: the replay's walk test compares its parsed alpha and background colour with the recorded `harness` values for every case it walks, and the bitmap the oracle records — the transcription's own output put through the pin's `SKCanvas.Clear` — is re-derived by the replay from the port's parse, so the SHA-256 agreeing is both that `tiny_skia::Pixmap::fill` reproduces `SKCanvas.Clear` byte for byte for whatever clear colour each side computed, the translucent clears included, and that the two transcriptions of 363–384 agree with each other. What neither check settles is whether a transcription agrees with the pin: the clamp arithmetic being right — both copies matching 363–384 — has no observable in this row. The only pin-side carrier of the alpha is the J2K codestream at 469, and nothing in this row decodes it. `docs/found/Q602.md` carries the same note.

## The font

The pin resolves a font by *family name* — `m_fontName` at 99, read from `[VectorRender] font_name` at 227, then `SKTypeface.FromFamilyName` at 583 — and its default is `Arial`, which is not installed on the build host. The manager's answer of 10 December 2026 is that both sides use **DejaVu Sans**, and that the pin's side is set through that configuration key rather than by writing the field. So every module the oracle builds is constructed by `Initialise` (222–244) over an INI source whose `[VectorRender]` section names the family, which is the read at 227 running. `Initialise` also builds the outbound URL filter at 233 from the same source; with no `[Network]` section that filter takes the shipped default blacklist (`OutboundUrlFilter.cs` 137–139) and looks no host up, because the exception list is empty and its refresh therefore never fires.

The family the module holds afterwards is recorded as `font.module_family` beside `font.family`. **The read-back is what makes the recording carry the proof**: a module that never ran `Initialise`, or an INI whose section or key did not match, still holds `Arial` from 99, and the Rust replay compares the two rather than trusting the fixture.

The file is the one committed beside the fixture, `fixtures/vector-render/fonts/DejaVuSans.ttf` (copyright Bitstream Inc. and Tavmjong Bah, DejaVu changes in the public domain, [licenses/DejaVuSans-Bitstream-Vera.txt](../../licenses/DejaVuSans-Bitstream-Vera.txt)), and `font.path` names it relative to the fixture directory with its SHA-256 and size. The oracle builds the typeface from that file and refuses to record a file whose family is not `DejaVu Sans`. **What the host's fontconfig resolves for a family is a fact about the host and not about the pin**: a recording that carried it named an absolute host path no other host's font directory can match, so nothing in the recording is read from the host's fonts any more, and `the_font_is_the_one_file_both_sides_name` in `crates/ferroan-modules/src/draw/recordings.rs` opens the committed file and hashes it rather than checking the shape of a path. The crate that rasterises the glyphs is named — `ab_glyph` ([D187](../../docs/DECISIONS.md)) — but `ferroan-modules` has no font dependency, `Cargo.lock` holds no font crate, and the row the plan names for the rasterizer is Q603 (P5.61a), where the Rust side comes to name the same committed file. This applies the maintainer's decision of 27 November 2026, which requires that both sides name one font file: Q602 settles the family, the pin's side and the file, and Q603 settles this side's rasterising.

The culture is forced to the invariant one at the top of `Main` for the same reason. `Draw`'s lowercase at 304 and `parseIntParam`'s parse at 495 run under `CultureInfo.CurrentCulture`, and [D184](../../docs/DECISIONS.md) measures the answers parting there: under en-US `WİDTH:16` folds to `width:16` and is honoured, and under the invariant culture U+0130 is left alone and the case answers the 256 default the fixture records and the port reproduces. Forcing the culture makes the recording the same under an en-US shell, a POSIX shell and the CI runner alike, instead of recording whatever locale the host had. The invariant culture's `TextInfo.ToLower` is also a per-code-unit simple mapping that applies no context, and two recorded delimiter cases keep the port's lowercase honest about it: `altdatadelim:İ`, whose delimiter the pin stores as U+0130 itself, and `altdatadelim:Σ`, whose delimiter stays `σ` and not the final sigma a contextual full-casing rule would give. [D184](../../docs/DECISIONS.md) carries the measurement, the fix of 11 December 2026 and the Unicode-version skew the port does not reproduce.

## The format inputs

`fixtures/vector-render/formats` holds ten small files and the oracle decodes
every one of them through the pin's own `SKImage.FromEncodedData`, recording the
size, `SKColorType`, `SKAlphaType`, the row length and the rows as base64, or
`null`. Six are a 2x2 opaque pixel in the six formats [D187](../../docs/DECISIONS.md)
enables, written by `image` 0.25.10's own encoders; four are controls, a PNG cut
in half, a text file, a hand-built baseline TIFF and a hand-built WBMP body.

This section is what keeps the Rust side's format test from being a round trip.
The six inputs are the crate under test's own encoder's output, so a test over
them alone compares `image` with `image`; the recording is the comparison. It
also records the two things a raw byte comparison would have to assume: Skia
holds `Bgra8888`, and it reports `Opaque` for GIF and JPEG, whose decoders carry
no alpha channel, and `Premul` for the other four. Every alpha in the recording
is 255, so premultiplied equals straight and the Rust side converts the order
channel by channel against an exact comparison.

## Regenerate

```sh
cargo xtask vector-render generate
cargo xtask vector-render verify
```

`cargo xtask vector-render verify` rebuilds the oracle and requires the same bytes in `fixtures/vector-render/draw.json`.

The build uses `.scratch/oracle-sources` and `.scratch/vector-render-oracle/artifacts`; the reference checkout is not modified. `FerroanRef` has to name a checkout whose history Nerdbank.GitVersioning can walk for the version height: the shared `~/Git/reference` is depth-1, so a task clone made from it fails the `OpenSim.Framework` build with "Shallow clone lacks the objects required to calculate version height". [The inventory oracle's README](../inventory-oracle/README.md) names the two steps that fix it, and this tool needs the same two.

The revision is bound to the sources rather than passed through: `Program.cs`'s `ReferenceMismatch` requires the `--revision` argument, the pin `docs/REFERENCES.md` records and the `HEAD` of the checkout the assembly was compiled against to be one and the same revision, and the root to be absolute.