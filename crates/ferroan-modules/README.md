# ferroan-modules

Map tiles and dynamic textures. This is the crate [section 5 item 9](../../docs/plans/PHASE5-REGION-FEATURES.md) of the Phase 5 region plan puts the map and the dynamic textures in; the other Phase 5 modules stay in the region and scene crates that already hold presence, archives and status.

## Overview

The vector draw list a script hands to `osSetDynamicTextureData`, the bitmap it draws onto, and the encoders that store the result. The port follows Tranquillity's `Source/OpenSim.Region.CoreModules/Scripting/VectorRender/VectorRenderModule.cs` at the pin in [docs/REFERENCES.md](../../docs/REFERENCES.md).

C# draws with SkiaSharp, which [D8](../../docs/DECISIONS.md) does not allow here, so the drawing is rebuilt on the three crates [section 5 item 1](../../docs/plans/PHASE5-REGION-FEATURES.md) accepted: `tiny-skia` for the rasterizer, a font crate for the glyphs, and the J2K crate for the codestream. The accepted tolerances are that plan's: the comparison is the pre-encode bitmap from a compiled C# call, flat fills match channel for channel, other non-text pixels pass within 2 per channel and fail above 2, and text pixels use the font tolerance decided on 27 November 2026. Both sides name one font file, and that file's path and SHA-256 are recorded in the fixture.

## Status

A skeleton. Q602 (P5.61, draw-command parameters) is the first row to add code here. The codestream parameters and the font setting are P5.61a (Q603), the asset on the face is P5.60 (Q604), the blend is P5.60b (Q606), reuse and expiry are P5.62 (Q607), and the map tiles are P5.57 to P5.59 (Q672 to Q675).