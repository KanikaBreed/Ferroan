# ferroan-modules

Map tiles and dynamic textures. This is the crate [section 5 item 9](../../docs/plans/PHASE5-REGION-FEATURES.md) of the Phase 5 region plan puts the map and the dynamic textures in; the other Phase 5 modules stay in the region and scene crates that already hold presence, archives and status.

## Overview

The vector draw list a script hands to `osSetDynamicTextureData`, the bitmap it draws onto, and the encoders that store the result. The port follows Tranquillity's `Source/OpenSim.Region.CoreModules/Scripting/VectorRender/VectorRenderModule.cs` at the pin in [docs/REFERENCES.md](../../docs/REFERENCES.md).

C# draws with SkiaSharp, which [D8](../../docs/DECISIONS.md) does not allow here, so the drawing is rebuilt on the three crates [section 5 item 1](../../docs/plans/PHASE5-REGION-FEATURES.md) accepted: `tiny-skia` for the rasterizer, a font crate for the glyphs, and the J2K crate for the codestream. The accepted tolerances are that plan's: the comparison is the pre-encode bitmap from a compiled C# call, flat fills match channel for channel, other non-text pixels pass within 2 per channel and fail above 2, and text pixels use the font tolerance decided on 27 November 2026. Both sides name one font file, and that file's path and SHA-256 are recorded in the fixture.

## The draw module

`draw::parse` is the extra-parameters walk of `Draw` (294–429): the width and the height, clamped to 1..2048 from a 256 default, the alpha, clamped to 0..255 or set to the no-component sentinel 256 by `alpha:false`, the background colour by hex or by name, and the draw-list delimiter. Four shapes in it are not what a reader expects and the recording holds the pin's answer for each. `parseIntParam` answers `-1` both for text .NET refuses and for text that parses to `-1`, and every caller tests `temp != -1`, so `width:-1` leaves the width alone. A pair with more than one colon has no value, so `width:16:8` parses an empty string. The `default` arm parses the *name*, so a bare integer sets both edges and is clamped to 128..1024 rather than to 1..2048. And `alpha:false` yields to a non-opaque background at 439–440.

`draw::Bitmap` is the `SKBitmap` `Draw` allocates at 442 and the clear at 445–453: RGBA, premultiplied, and `clear` replaces every pixel. The drawing itself — the transform stack, the shapes, the text and the image blit `GDIDraw` (558–933) reaches for — is not here yet.

`draw::dotnet` holds the four .NET text rules the walk reaches: `string.Trim`'s whitespace set, which is Unicode's White_Space property and not the wider reading this crate first gave it; `Convert.ToInt32`'s edges, which the integer parsers allow and which are the ones `crates/ferroan-services/src/dotnet.rs` probed on the runtime the pin ships; `Int32.TryParse` with `NumberStyles.HexNumber`; and `string.ToLower`. **The first two are different sets and the difference is load-bearing.** `Convert.ToInt32` allows U+0009–U+000D and U+0020 as whitespace and refuses every other White_Space character — U+0085, U+00A0, U+2000–U+200A, U+2028, U+2029, U+202F, U+205F and U+3000, all of which `string.Trim` does remove — so a value the walk's trim leaves stripped can still be one the integer parser refuses, and the two predicates are separate functions rather than one. U+FEFF and U+200B are in **neither** set: `Char.IsWhiteSpace` does not count them, which the pin's own `ConvertData` and `ParseColor` answers settle, so a pair spelled with a U+FEFF on either edge answers the 256 default rather than the width it appears to carry. The integer rules are restated here rather than shared, because this crate does not depend on `ferroan-services`; both copies are compared with the pin's own `parseIntParam` through the recording, and a leaf crate for the two is worth opening when a third caller appears.

`draw::named_colours` is the `s_namedColors` dictionary (213–216), the 141 names `SKColors` carries, read out of the compiled assembly by the oracle rather than written down twice.

One bound is Ferroan's: `modules.draw-params-bytes`, 64 KiB, checked before the string is trimmed, lowercased or split. The pin caps nothing. [docs/LIMITS.md](../../docs/LIMITS.md) carries it.

## Fixtures

[fixtures/vector-render](../../fixtures/vector-render/README.md) holds the recording `cargo xtask vector-render generate` makes from the compiled `VectorRenderModule`, and [tools/vector-render-oracle](../../tools/vector-render-oracle/README.md) the program that makes it. `src/draw/recordings.rs` replays it: every recorded parameter string, every pre-encode bitmap, every integer read, every colour read and the whole colour-name table. The recording's header is checked against `docs/REFERENCES.md` before any of it is believed, because the oracle task is not part of `cargo xtask check`.

The font is DejaVu Sans on both sides. The pin resolves a font by family name and defaults to `Arial`, which is not installed on the build host, so the oracle sets `m_fontName` to the family the manager named on 10 December 2026 and records the file fontconfig resolves for it with its SHA-256. That is the maintainer's decision of 27 November 2026 applied: both sides name one font file.

## Status

Q602 (P5.61) lands the draw-command parameters, the bitmap they size and clear, and the oracle that records both. The codestream parameters and the font setting are P5.61a (Q603), the asset on the face is P5.60 (Q604), the blend is P5.60b (Q606), reuse and expiry are P5.62 (Q607), and the map tiles are P5.57 to P5.59 (Q672 to Q675).