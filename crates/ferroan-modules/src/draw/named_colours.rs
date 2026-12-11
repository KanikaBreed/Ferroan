// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The colour names a draw list may use.
//!
//! `VectorRenderModule.s_namedColors` (213-216 at Pin10) is built at run time
//! from `typeof(SKColors).GetFields(Public | Static)` filtered to
//! `SKColor` fields, keyed by name and compared with
//! `StringComparer.OrdinalIgnoreCase`. The comment at 205-212 records what that
//! set is: the 141 web colours under the same names `System.Drawing` had, minus
//! `RebeccaPurple`, which .NET 8 added to `System.Drawing` and Skia does not
//! carry, and minus the Windows system colours, which name a desktop theme
//! rather than a colour.
//!
//! This table is that dictionary, read out of the compiled assembly by
//! `tools/vector-render-oracle` and recorded in
//! [fixtures/vector-render/draw.json](../../../../fixtures/vector-render/draw.json)
//! under `named_colors`. `recordings::named_colours_are_the_pins_dictionary`
//! compares it with the fixture, so a stale table fails `cargo test`.
//!
//! The values are `SKColor`'s 0xAARRGGBB with straight components, as
//! [`SkColor`](super::colour::SkColor) holds them.

use super::colour::SkColor;

/// Every name the pin's dictionary holds, as `0xAARRGGBB`.
pub const NAMED_COLOURS: &[(&str, u32)] = &[
    ("AliceBlue", 0xFFF0F8FF),
    ("AntiqueWhite", 0xFFFAEBD7),
    ("Aqua", 0xFF00FFFF),
    ("Aquamarine", 0xFF7FFFD4),
    ("Azure", 0xFFF0FFFF),
    ("Beige", 0xFFF5F5DC),
    ("Bisque", 0xFFFFE4C4),
    ("Black", 0xFF000000),
    ("BlanchedAlmond", 0xFFFFEBCD),
    ("Blue", 0xFF0000FF),
    ("BlueViolet", 0xFF8A2BE2),
    ("Brown", 0xFFA52A2A),
    ("BurlyWood", 0xFFDEB887),
    ("CadetBlue", 0xFF5F9EA0),
    ("Chartreuse", 0xFF7FFF00),
    ("Chocolate", 0xFFD2691E),
    ("Coral", 0xFFFF7F50),
    ("CornflowerBlue", 0xFF6495ED),
    ("Cornsilk", 0xFFFFF8DC),
    ("Crimson", 0xFFDC143C),
    ("Cyan", 0xFF00FFFF),
    ("DarkBlue", 0xFF00008B),
    ("DarkCyan", 0xFF008B8B),
    ("DarkGoldenrod", 0xFFB8860B),
    ("DarkGray", 0xFFA9A9A9),
    ("DarkGreen", 0xFF006400),
    ("DarkKhaki", 0xFFBDB76B),
    ("DarkMagenta", 0xFF8B008B),
    ("DarkOliveGreen", 0xFF556B2F),
    ("DarkOrange", 0xFFFF8C00),
    ("DarkOrchid", 0xFF9932CC),
    ("DarkRed", 0xFF8B0000),
    ("DarkSalmon", 0xFFE9967A),
    ("DarkSeaGreen", 0xFF8FBC8B),
    ("DarkSlateBlue", 0xFF483D8B),
    ("DarkSlateGray", 0xFF2F4F4F),
    ("DarkTurquoise", 0xFF00CED1),
    ("DarkViolet", 0xFF9400D3),
    ("DeepPink", 0xFFFF1493),
    ("DeepSkyBlue", 0xFF00BFFF),
    ("DimGray", 0xFF696969),
    ("DodgerBlue", 0xFF1E90FF),
    ("Firebrick", 0xFFB22222),
    ("FloralWhite", 0xFFFFFAF0),
    ("ForestGreen", 0xFF228B22),
    ("Fuchsia", 0xFFFF00FF),
    ("Gainsboro", 0xFFDCDCDC),
    ("GhostWhite", 0xFFF8F8FF),
    ("Gold", 0xFFFFD700),
    ("Goldenrod", 0xFFDAA520),
    ("Gray", 0xFF808080),
    ("Green", 0xFF008000),
    ("GreenYellow", 0xFFADFF2F),
    ("Honeydew", 0xFFF0FFF0),
    ("HotPink", 0xFFFF69B4),
    ("IndianRed", 0xFFCD5C5C),
    ("Indigo", 0xFF4B0082),
    ("Ivory", 0xFFFFFFF0),
    ("Khaki", 0xFFF0E68C),
    ("Lavender", 0xFFE6E6FA),
    ("LavenderBlush", 0xFFFFF0F5),
    ("LawnGreen", 0xFF7CFC00),
    ("LemonChiffon", 0xFFFFFACD),
    ("LightBlue", 0xFFADD8E6),
    ("LightCoral", 0xFFF08080),
    ("LightCyan", 0xFFE0FFFF),
    ("LightGoldenrodYellow", 0xFFFAFAD2),
    ("LightGray", 0xFFD3D3D3),
    ("LightGreen", 0xFF90EE90),
    ("LightPink", 0xFFFFB6C1),
    ("LightSalmon", 0xFFFFA07A),
    ("LightSeaGreen", 0xFF20B2AA),
    ("LightSkyBlue", 0xFF87CEFA),
    ("LightSlateGray", 0xFF778899),
    ("LightSteelBlue", 0xFFB0C4DE),
    ("LightYellow", 0xFFFFFFE0),
    ("Lime", 0xFF00FF00),
    ("LimeGreen", 0xFF32CD32),
    ("Linen", 0xFFFAF0E6),
    ("Magenta", 0xFFFF00FF),
    ("Maroon", 0xFF800000),
    ("MediumAquamarine", 0xFF66CDAA),
    ("MediumBlue", 0xFF0000CD),
    ("MediumOrchid", 0xFFBA55D3),
    ("MediumPurple", 0xFF9370DB),
    ("MediumSeaGreen", 0xFF3CB371),
    ("MediumSlateBlue", 0xFF7B68EE),
    ("MediumSpringGreen", 0xFF00FA9A),
    ("MediumTurquoise", 0xFF48D1CC),
    ("MediumVioletRed", 0xFFC71585),
    ("MidnightBlue", 0xFF191970),
    ("MintCream", 0xFFF5FFFA),
    ("MistyRose", 0xFFFFE4E1),
    ("Moccasin", 0xFFFFE4B5),
    ("NavajoWhite", 0xFFFFDEAD),
    ("Navy", 0xFF000080),
    ("OldLace", 0xFFFDF5E6),
    ("Olive", 0xFF808000),
    ("OliveDrab", 0xFF6B8E23),
    ("Orange", 0xFFFFA500),
    ("OrangeRed", 0xFFFF4500),
    ("Orchid", 0xFFDA70D6),
    ("PaleGoldenrod", 0xFFEEE8AA),
    ("PaleGreen", 0xFF98FB98),
    ("PaleTurquoise", 0xFFAFEEEE),
    ("PaleVioletRed", 0xFFDB7093),
    ("PapayaWhip", 0xFFFFEFD5),
    ("PeachPuff", 0xFFFFDAB9),
    ("Peru", 0xFFCD853F),
    ("Pink", 0xFFFFC0CB),
    ("Plum", 0xFFDDA0DD),
    ("PowderBlue", 0xFFB0E0E6),
    ("Purple", 0xFF800080),
    ("Red", 0xFFFF0000),
    ("RosyBrown", 0xFFBC8F8F),
    ("RoyalBlue", 0xFF4169E1),
    ("SaddleBrown", 0xFF8B4513),
    ("Salmon", 0xFFFA8072),
    ("SandyBrown", 0xFFF4A460),
    ("SeaGreen", 0xFF2E8B57),
    ("SeaShell", 0xFFFFF5EE),
    ("Sienna", 0xFFA0522D),
    ("Silver", 0xFFC0C0C0),
    ("SkyBlue", 0xFF87CEEB),
    ("SlateBlue", 0xFF6A5ACD),
    ("SlateGray", 0xFF708090),
    ("Snow", 0xFFFFFAFA),
    ("SpringGreen", 0xFF00FF7F),
    ("SteelBlue", 0xFF4682B4),
    ("Tan", 0xFFD2B48C),
    ("Teal", 0xFF008080),
    ("Thistle", 0xFFD8BFD8),
    ("Tomato", 0xFFFF6347),
    ("Transparent", 0x00FFFFFF),
    ("Turquoise", 0xFF40E0D0),
    ("Violet", 0xFFEE82EE),
    ("Wheat", 0xFFF5DEB3),
    ("White", 0xFFFFFFFF),
    ("WhiteSmoke", 0xFFF5F5F5),
    ("Yellow", 0xFFFFFF00),
    ("YellowGreen", 0xFF9ACD32),
];

/// `s_namedColors.TryGetValue(value.Trim(), out named)` (199), whose comparer
/// is `StringComparer.OrdinalIgnoreCase`.
///
/// The comparison is the ordinal one .NET makes. Every one of the 141 keys is
/// pure ASCII, so for an ASCII name `eq_ignore_ascii_case` answers what the pin's
/// comparer answers, in either case.
///
/// For a name carrying a non-ASCII letter the two also agree, and that was
/// measured rather than read. `StringComparer.OrdinalIgnoreCase` does not fold
/// every non-ASCII character onto an ASCII one: on .NET 10.0.114, a
/// `Dictionary<string, uint>` over that comparer and seeded with the 141
/// recorded names resolves none of 79,580,160 in-place substitutions of a
/// non-ASCII BMP code point into any position of any name, with two controls
/// that do resolve — a name, its invariant upper and its lower, 423 of 423, and
/// a position replaced by its own character in the opposite case, 1256 of 1256.
/// U+0131 does not become `I` under that comparer and U+017F does not become
/// `S`, so a `bgcolor:` name carrying one answers the caller's default here as
/// it answers there. An earlier version of this paragraph claimed the opposite,
/// from a reading of the invariant uppercase mapping rather than from a run; the
/// scan withdrew it and [docs/found/Q602.md](../../../../docs/found/Q602.md)
/// carries the measurement and the controls that certify it.
#[must_use]
pub fn lookup(name: &str) -> Option<SkColor> {
    for (key, value) in NAMED_COLOURS {
        if key.eq_ignore_ascii_case(name) {
            return Some(SkColor(*value));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lookup_folds_case_and_misses_what_is_not_there() {
        assert_eq!(lookup("Red"), Some(SkColor(0xFFFF0000)));
        assert_eq!(lookup("red"), Some(SkColor(0xFFFF0000)));
        assert_eq!(lookup("RED"), Some(SkColor(0xFFFF0000)));
        assert_eq!(lookup("rEd"), Some(SkColor(0xFFFF0000)));
        assert_eq!(lookup("RebeccaPurple"), None);
        assert_eq!(lookup("NotAColour"), None);
        assert_eq!(lookup(""), None);
        assert_eq!(NAMED_COLOURS.len(), 141);
        // The two queries the self-review named, and the agreement they check is
        // measured rather than assumed: no non-ASCII BMP code point substituted
        // into any position of any of the 141 recorded names resolves in a
        // `Dictionary<string, uint>` over `StringComparer.OrdinalIgnoreCase`,
        // 79,580,160 of them, with two controls that do resolve. Both are
        // `None` here, and the recording now holds the pin's `None` for both:
        // `colour_cases` carries these two names and
        // `the_colour_reads_match_the_pins_parse_color` compares
        // `params::parse_color` against it, so the comparison is the
        // observation and the two assertions below are the wrong
        // implementation's failure rather than the only evidence.
        //
        // What these two assert is that the port keeps answering `None`. A fold
        // through `char::to_uppercase` is the obvious fix for a reader who takes
        // the invariant uppercase mapping to be the comparer's fold, and that
        // fold would start matching both: Rust's `to_uppercase` sends U+0131 to
        // U+0049 and U+017F to U+0053, checked with `char::from_u32` rather than
        // assumed, and folding the first query through it yields `INDIGO`. The
        // pin answers `None` for it. These two assertions are the wrong
        // implementation's failure.
        assert_eq!(lookup("\u{0131}ndigo"), None);
        assert_eq!(lookup("\u{017F}now"), None);
    }
}
