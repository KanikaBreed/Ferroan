// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Expected bytes and floats were produced by libopenmetaverse
//! a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b `Primitive.Pack*` / `Unpack*` on
//! .NET 10 (x86-64), not by this module.

use super::*;

fn bits(value: u32) -> f32 {
    f32::from_bits(value)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn shape(curves: (u8, u8), floats: [u32; 16]) -> ShapeParams {
    let f = floats.map(bits);
    ShapeParams {
        path_curve: curves.0,
        profile_curve: curves.1,
        path_begin: f[0],
        path_end: f[1],
        path_scale_x: f[2],
        path_scale_y: f[3],
        path_shear_x: f[4],
        path_shear_y: f[5],
        path_twist: f[6],
        path_twist_begin: f[7],
        path_radius_offset: f[8],
        path_taper_x: f[9],
        path_taper_y: f[10],
        path_revolutions: f[11],
        path_skew: f[12],
        profile_begin: f[13],
        profile_end: f[14],
        profile_hollow: f[15],
    }
}

#[test]
fn packs_midpoints_wraps_and_saturates_as_dotnet() {
    // Midpoints to even (0.125 * 100 = 12.5 -> 12), (byte)260 -> 4,
    // (ushort)100000 wraps, 1e10 saturates to int.MaxValue, NaN is 0.
    let first = shape(
        (16, 1),
        [
            0x3e00_0000,
            0x4000_0000,
            0x4026_6666,
            0xbf19_999a,
            0x3e00_0000,
            0xbe00_0000,
            0x3ec0_0000,
            0x5015_02f9,
            0x7fc0_0000,
            0xd015_02f9,
            0x3fa3_d70a,
            0x3fc0_0000,
            0x0000_0000,
            0x3727_c5ac,
            0xbf00_0000,
            0x3fa7_c505,
        ],
    );
    assert_eq!(
        hex(&first.to_bytes()),
        "10016a18b03cc4040cf426ff00008021000000f824ffff"
    );
    let second = shape(
        (32, 53),
        [
            0x3f00_0000,
            0x3f00_0000,
            0x7fc0_0000,
            0xff80_0000,
            0x7f80_0000,
            0x3ba3_d70a,
            0xbba3_d70a,
            0x3c75_c28f,
            0xbfa3_d70a,
            0x3fa3_3333,
            0x4074_cccd,
            0x409a_e148,
            0x3f99_999a,
            0x3fa7_c5ac,
            0x3f7f_ff58,
            0x3f33_3333,
        ],
    );
    assert_eq!(
        hex(&second.to_bytes()),
        "2035a861a861c8c8ff00000280807e007800000000b888"
    );
}

#[test]
fn unpacks_words_outside_the_packed_range() {
    let all_ones = [0xffu8, 0x35]
        .into_iter()
        .chain([0xff; 21])
        .collect::<Vec<_>>();
    let got = ShapeParams::from_bytes(&all_ones).unwrap();
    assert_eq!(got.path_curve, 255);
    assert_eq!(got.profile_curve, 53);
    assert_eq!(got.path_begin.to_bits(), 0x3fa7_c504);
    assert_eq!(got.path_end.to_bits(), 0xbe9f_1412);
    assert_eq!(got.path_scale_x.to_bits(), 0xbf0c_cccd);
    assert_eq!(got.path_shear_y.to_bits(), 0xbc23_d70a);
    assert_eq!(got.path_revolutions.to_bits(), 0x409a_6666);
    assert_eq!(got.profile_hollow.to_bits(), 0x3fa7_c504);

    let mut zero = [0u8; SHAPE_LEN];
    zero[22] = 0xff;
    let got = ShapeParams::from_bytes(&zero).unwrap();
    assert_eq!(got.path_end.to_bits(), 0x3f80_0000);
    assert_eq!(got.path_scale_y.to_bits(), 0x4000_0000);
    assert_eq!(got.path_revolutions.to_bits(), 0x3f80_0000);
    assert_eq!(got.profile_hollow.to_bits(), 0x3fa7_1de6);
}

#[test]
fn a_short_block_is_refused() {
    assert_eq!(
        ShapeParams::from_bytes(&[0; SHAPE_LEN - 1]),
        Err(WireError::Short {
            need: SHAPE_LEN,
            got: SHAPE_LEN - 1
        })
    );
}

#[test]
fn profile_setters_keep_the_other_nibble_and_do_not_mask() {
    assert_eq!(set_profile_curve(0x35, 0x02), 0x32);
    assert_eq!(set_profile_curve(0x35, 0x12), 0x32);
    assert_eq!(set_profile_hole(0x35, 0x20), 0x25);
    assert_eq!(set_profile_hole(0x35, 0x21), 0x25);
    assert_eq!(profile_curve(0x35), 0x05);
    assert_eq!(profile_hole(0x35), 0x30);
    assert_eq!(swap_nibbles(0x2a), 0xa2);
}
