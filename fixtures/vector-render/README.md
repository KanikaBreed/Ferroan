# vector-render

`draw.json` is the output of [the vector-render oracle](../../tools/vector-render-oracle/README.md) at pin `7dbaf74dd6d4c520d31875b7e37a31fade29323a` (Pin10). It is what the pinned `VectorRenderModule` does with a draw list and its extra parameters, recorded so that `crates/ferroan-modules` can be compared with the C# rather than with itself.

The file has a header and six sections.

The header names the pin, the two `Source/OpenSim.Region.CoreModules/Scripting` files the recording came from, and the culture `Draw`'s lowercase (304) ran under, which the oracle forces to the invariant one on every host. **The test checks `pin` against the revision `docs/REFERENCES.md` records, and `sources` against the two files, before it reads any of the rest, because the oracle task is not part of `cargo xtask check`.**

- `font` — the family both sides name, the family the typeface the oracle builds from the committed file reports, the family the module holds after `Initialise` read `[VectorRender] font_name` at 227 (`module_family`, which is `Arial` if that read did not answer), and the committed file `fonts/DejaVuSans.ttf` beside this README with its SHA-256 and size. The pin's default is `Arial`, which is not installed on the build host; the manager's answer of 10 December 2026 is that both sides use DejaVu Sans, which is the maintainer's decision of 27 November 2026 applied: both sides name one font file. The file is committed under its Bitstream Vera licence ([licenses/DejaVuSans-Bitstream-Vera.txt](../../licenses/DejaVuSans-Bitstream-Vera.txt)) so the recording names a file the repository carries and not one the host's fontconfig happens to resolve; `crates/ferroan-modules/src/draw/recordings.rs` opens it and hashes it.
- `formats` — what the pin's own `SKImage.FromEncodedData` (1020) answered for each of the ten files under `formats/`: the size, the `SKColorType` and `SKAlphaType` Skia held, the row length and the rows as base64, or `null` for a file the decoder refused. `crates/ferroan-modules/src/draw/image.rs`'s `every_format_agrees_with_the_pins_skia_decode` compares its own decode against this and not against a literal, because the six inputs are written by the crate under test.
- `int_params` — `parseIntParam` (491–506), reached by reflection, over the spellings the parameter strings reach: the decimal forms, the signs, the whitespace and NUL edges .NET 10 allows, the separators and the `0x` prefix it refuses, the empty string, and the two overflows. The pin answers `-1` for every read it refuses, and `-1` is also what `"-1"` parses to, so the sentinel and the refusal are one value.
- `named_colors` — the `s_namedColors` dictionary (213–216) read out of the compiled assembly: every public static `SKColor` field of `SKColors`, keyed by name. `crates/ferroan-modules/src/draw/named_colours.rs` holds the same table and `recordings::named_colours_are_the_pins_dictionary` compares the two.
- `colour_cases` — `ParseColor` (190–203), reached by reflection, over hex in both widths, the high-bit forms that wrap, a ninth digit, a sign, named colours, an unknown name, the empty string, the whitespace around one and a trailing NUL, each against both defaults the module passes: `SKColors.White` at 394 and `SKColors.Black` at 914.
- `cases` — one draw case each: the draw list, the extra parameters, the size and `IsReuseable` the pin's public `ConvertData` returned, the oracle's own transcription of the parameter walk with `parse_crosscheck` against that size, and the pre-encode bitmap.

## The format inputs

`formats/` holds ten files, 1460 bytes between them. Six are one 2x2 opaque
pixel, RGBA 10, 20, 30, 255, in each of the six formats
[D187](../../docs/DECISIONS.md) enables: `png.bin` 86 bytes, `jpeg.bin` 629,
`webp.bin` 158, `gif.bin` 49, `bmp.bin` 138 and `ico.bin` 108, written by
`image` 0.25.10's own encoders at the versions `Cargo.lock` locks. Four are
controls a decoder has to answer no for: `corrupt-png.bin` 86, the PNG cut in
half with its header intact so the dimensions still answer; `text.bin` 37;
`tiff.bin` 164, a hand-built baseline TIFF that `image` has no feature enabled
for and the pin's Skia has no codec for; and `wbmp.bin` 5, a hand-built 2x2
monochrome WBMP whose codec the native asset does carry and whose body the
pin's call refuses like the other three.

**The six are inputs, not recordings, and on their own they prove nothing**: an
encoder and a decoder from the same crate agree with each other whatever the
pin does, which is what AGENTS.md section 6 refuses as evidence. What they are
compared against is the `formats` section above, the compiled
`VectorRenderModule`'s own decode of the same bytes. `image.rs` reads all ten
with `include_bytes!`, and the recording carries each file's length and
SHA-256 so an observation cannot drift from the file it describes.

The pin answers `Bgra8888` for all six and `Opaque` for the two whose decoder
carries no alpha channel, GIF and JPEG, and `Premul` for the other four. Every
alpha in the recording is 255, which is what makes the pin's premultiplied row
equal the straight-alpha RGBA `image` decodes to, so the comparison is exact
rather than within a tolerance and the channel order is stated rather than
assumed. The format list itself is measured against the pin's native asset
rather than against these files, three times: the codec class names in the
asset, the decode probe over the committed inputs, and a sweep of 6,198
hand-built WBMP bodies that found no header the asset's decode path accepts.
All three are in `docs/found/Q602.md`.

## The pre-encode bitmap, and what is reproduced

`Draw` builds its `SKBitmap` and `SKCanvas` at 442–453 and disposes them at 485–487, and the only bytes that leave the method are the J2K codestream (469), so the pre-encode bitmap is not observable from a return value. The oracle rebuilds 442–454 itself and calls the private `GDIDraw` (558–933) by reflection. Each case's `bitmap` holds the width, the height, the row length, `SKBitmap.RowBytes` checked against the width times four, the SHA-256 of the raw rows, and — up to 4096 pixels — the rows themselves as base64.

The parameter walk (294–429) is transcribed in the oracle as `Harness::Parse`, because `Draw`'s locals are not reachable. One thing keeps that from being a round trip: the transcribed width and height are compared with the size the pin's own `ConvertData` returned. **The alpha clamp (363–384) is the one piece with no pin code to call** — no accessor, no static, no method, and `parseIntParam` returns the raw parse rather than the clamp — so it is transcribed line for line and recorded with every case. The transcription is checked against the port's own twice — the walk test compares the port's parsed alpha and background colour with the recorded `harness` values for every case it walks, and the `bitmap` block, which is the transcription's alpha put through the pin's own `SKCanvas.Clear`, is re-derived by the replay from the port's parse — so its digests agreeing is both that the pin's `SKCanvas.Clear` reproduces `tiny_skia`'s fill for whatever colour each side computed and that the two transcriptions agree. The only pin-side carrier of the alpha is the J2K codestream at 469, and nothing in this row decodes it. `docs/found/Q602.md` carries the same note.

`parse_crosscheck` is `false` for a case whose `ConvertData` threw, and for no other reason: a `false` there means the recording is wrong and must be regenerated, not that the port is.

## Regenerate from a clean pin checkout

```sh
cargo xtask vector-render generate
cargo xtask vector-render verify
```

`cargo xtask vector-render verify` rebuilds the oracle and requires the same bytes. Neither command starts a region. Neither reads the host's locale or fonts: the oracle forces the invariant culture and records the committed font file, so the same bytes come out on every host.

`crates/ferroan-modules/src/draw/recordings.rs` replays the file: `every_recorded_parameter_string_walks_what_the_pin_walked`, `every_recorded_bitmap_is_the_one_the_pin_drew`, `the_integer_reads_match_the_pins_parse_int_param`, `the_colour_reads_match_the_pins_parse_color` and `named_colours_are_the_pins_dictionary`.

The colour-name table in `named_colours.rs` is written from this file's `named_colors` section and checked against it by the test, so a stale table fails `cargo test` rather than passing quietly.