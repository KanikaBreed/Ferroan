// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! A colour as `SKColor` holds it.

/// `SKColor`: 0xAARRGGBB with straight, not premultiplied, components.
///
/// That is the form `new SKColor((uint)hex)` builds at
/// `VectorRenderModule.cs` 390 and 910, the form `ParseColor` (190–203) and the
/// `s_namedColors` table (213–216) answer in, and the form the clear at 451
/// rebuilds from the background's three colour components and the parameter's
/// alpha. The premultiplied form the rasterizer wants is
/// [`SkColor::to_premul`], and only the canvas reaches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SkColor(pub u32);

impl SkColor {
    /// `SKColors.White` (297), the default background and the default
    /// `ParseColor` fallback for a `bgcolor`.
    pub const WHITE: Self = Self(0xFFFF_FFFF);

    /// `SKColors.Black` (566), the default pen colour and the `ParseColor`
    /// fallback for a `PenColour` (914).
    pub const BLACK: Self = Self(0xFF00_0000);

    /// The colour from its four straight components, in `SKColor`'s order.
    pub const fn from_rgba(a: u8, r: u8, g: u8, b: u8) -> Self {
        Self(((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
    }

    pub const fn alpha(self) -> u8 {
        (self.0 >> 24) as u8
    }

    pub const fn red(self) -> u8 {
        (self.0 >> 16) as u8
    }

    pub const fn green(self) -> u8 {
        (self.0 >> 8) as u8
    }

    pub const fn blue(self) -> u8 {
        self.0 as u8
    }

    /// `new SKColor(bgColor.Red, bgColor.Green, bgColor.Blue, (byte)alpha)`
    /// (451): the background's three colour components under a different alpha.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self((self.0 & 0x00FF_FFFF) | ((a as u32) << 24))
    }

    /// The same four components as a `tiny_skia::Color`.
    ///
    /// tiny-skia's `Color` holds straight components too and premultiplies when
    /// it paints (`Pixmap::fill` at `pixmap.rs` 220 calls `premultiply`), so
    /// this is a component copy and not a conversion. The premultiplication the
    /// pin's `SKCanvas.Clear` (447, 452) does is left to the rasterizer.
    #[must_use]
    pub fn to_tiny_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.red(), self.green(), self.blue(), self.alpha())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_components_read_back_what_the_constructor_wrote() {
        let color = SkColor::from_rgba(0x80, 0xFF, 0x00, 0x0A);
        assert_eq!(color.0, 0x80FF000A);
        assert_eq!(color.alpha(), 0x80);
        assert_eq!(color.red(), 0xFF);
        assert_eq!(color.green(), 0x00);
        assert_eq!(color.blue(), 0x0A);
        assert_eq!(color.with_alpha(255), SkColor(0xFFFF000A));
        assert_eq!(SkColor(0x80FF0000).with_alpha(255).alpha(), 255);
    }
}
