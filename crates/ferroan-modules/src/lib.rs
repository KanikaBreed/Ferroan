// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Map tiles and dynamic textures.
//!
//! This is the crate [section 5 item 9](../../../docs/plans/PHASE5-REGION-FEATURES.md)
//! of the Phase 5 region plan names for the map and the dynamic textures: the
//! terrain and parcel map tiles, and the vector draw list a script hands to
//! `osSetDynamicTextureData`. The other Phase 5 modules stay in the region and
//! scene crates that already hold presence, archives and status, and this row
//! adds no crate beyond it.
//!
//! The port it carries follows Tranquillity's
//! `Source/OpenSim.Region.CoreModules/Scripting/VectorRender/VectorRenderModule.cs`
//! at the pin in [docs/REFERENCES.md](../../../docs/REFERENCES.md). The C#
//! draws with SkiaSharp, which [D8](../../../docs/DECISIONS.md) does not allow
//! here, so the drawing is rebuilt on the crates
//! [section 5 item 1](../../../docs/plans/PHASE5-REGION-FEATURES.md) accepted:
//! `tiny-skia` for the rasterizer, a font crate for the glyphs, and the J2K
//! crate for the codestream. The accepted tolerances are the ones that plan
//! records: the pre-encode bitmap from a compiled C# call, flat fills channel
//! for channel, other non-text pixels within 2 per channel, and the font
//! tolerance decided on 27 November 2026.
//!
//! The crate is a skeleton on this row. Q602 (P5.61) adds the draw-command
//! parameters here; the encoders, the map tiles and the asset on the face are
//! later rows (P5.61a, P5.57 to P5.59, P5.60).