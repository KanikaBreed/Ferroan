// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Expected bytes and values were produced by libopenmetaverse
//! a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b `GetExtraParamsBytes` and
//! `SetExtraParamsFromBytes` on .NET 10 (x86-64), not by this module.

use super::*;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

#[test]
fn encodes_out_of_range_values_as_dotnet_casts_them() {
    let params = ExtraParams {
        flexible: Some(FlexibleData {
            softness: 3,
            tension: -10.0,
            drag: 12.8,
            gravity: 20.0,
            wind: f32::NAN,
            force: Vec3::new(1.0, -2.0, 0.5),
        }),
        light: Some(LightData {
            color: Color4::from_floats(1.5, -0.5, f32::NAN, 0.25),
            intensity: 0.5,
            radius: 5.0,
            cutoff: 1.25,
            falloff: 0.25,
        }),
        light_image: None,
        sculpt: Some(SculptData {
            texture: "11223344-5566-7788-99aa-bbccddeeff00".parse().unwrap(),
            type_byte: 197,
        }),
    };
    assert_eq!(
        hex(&params.to_bytes()),
        "031000100000009c802c000000803f000000c00000003f200010000000ff00007f0000a040\
         0000a03f0000803e600011000000112233445566778899aabbccddeeff00c5"
    );
    let saturated = ExtraParams {
        flexible: Some(FlexibleData {
            softness: -1,
            tension: f(0x5015_02f9),
            drag: f(0xd015_02f9),
            gravity: -10.0,
            wind: f(0x41cc_cccd),
            force: Vec3::ZERO,
        }),
        ..ExtraParams::default()
    };
    assert_eq!(
        hex(&saturated.to_bytes()),
        "01100010000000ff800000000000000000000000000000"
    );
    assert_eq!(hex(&ExtraParams::default().to_bytes()), "00");
}

#[test]
fn a_negative_length_moves_the_cursor_back() {
    // Length -7 puts the second block at offset 0, read as type 0x7002.
    let got = ExtraParams::from_bytes(&unhex("027000f9ffffff")).unwrap();
    assert_eq!(got, ExtraParams::default());
}

#[test]
fn a_cut_off_length_reads_as_zero_and_short_blocks_are_zero() {
    let light = ExtraParams::from_bytes(&unhex("0120001000"))
        .unwrap()
        .light
        .unwrap();
    assert_eq!(light.color, Color4::from_floats(0.0, 0.0, 0.0, 1.0));
    assert_eq!((light.intensity, light.radius), (0.0, 0.0));

    let sculpt = ExtraParams::from_bytes(&unhex("0130000000000000")).unwrap();
    assert_eq!(
        sculpt.sculpt,
        Some(SculptData {
            texture: Uuid::nil(),
            type_byte: 0
        })
    );
    assert_eq!(
        hex(&sculpt.to_bytes()),
        "013000110000000000000000000000000000000000000000"
    );

    let image = ExtraParams::from_bytes(&unhex("01400010000000aabbcc")).unwrap();
    assert_eq!(
        image.light_image,
        Some(LightImage {
            texture: Uuid::nil(),
            params: Vec3::ZERO
        })
    );
}

#[test]
fn a_later_block_of_the_same_type_wins() {
    let data = unhex(
        "022000100000000000ff80000000a040000080400000c0400220001000000001020304\
         000000000000000000000000",
    );
    let light = ExtraParams::from_bytes(&data).unwrap().light.unwrap();
    assert_eq!(light.color.r.to_bits(), 0x0000_0000);
    assert_eq!(light.color.b.to_bits(), 0x3f80_0000);
    assert_eq!(light.intensity.to_bits(), 0x3f00_8081);
    assert_eq!(light.radius.to_bits(), 0xa000_0000);
    assert_eq!(light.cutoff.to_bits(), 0x8000_0040);
    assert_eq!(light.falloff.to_bits(), 0xc000_0040);
}

#[test]
fn a_block_past_the_end_is_short_and_a_large_blob_is_refused() {
    // C# reads past the array here (`FlexibleData` checks only the whole
    // buffer's length).
    assert!(matches!(
        ExtraParams::from_bytes(&unhex("011000100000000102")),
        Err(WireError::Short { .. })
    ));
    assert!(matches!(
        ExtraParams::from_bytes(&vec![0; MAX_EXTRA_BYTES + 1]),
        Err(WireError::Limit { .. })
    ));
    assert_eq!(ExtraParams::from_bytes(&[]), Ok(ExtraParams::default()));
}
