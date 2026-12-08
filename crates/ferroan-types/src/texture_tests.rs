// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Expected bytes and getter values were produced by libopenmetaverse
//! a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b (`TextureEntryFace` setters and
//! getters, `TextureEntry.GetBytes` and the byte constructor) on .NET 10
//! (x86-64), not by this module.

use super::*;

const DEFAULT_ID: &str = "00112233-4455-6677-8899-aabbccddeeff";
const OTHER_ID: &str = "11223344-5566-7788-99aa-bbccddeeff00";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn entry() -> TextureEntry {
    TextureEntry::new(DEFAULT_ID.parse().unwrap())
}

fn set() -> TextureFaceSet {
    TextureFaceSet::default()
}

/// C# decodes `bytes` and writes them back unchanged.
fn round_trips(bytes: &str) {
    let decoded = TextureEntry::from_bytes(&unhex(bytes)).unwrap();
    assert_eq!(hex(&decoded.to_bytes()), bytes);
}

#[test]
fn packed_setters_follow_the_csharp_properties() {
    let mut te = entry();
    te.apply_default(&TextureFaceSet {
        bump: Some(3),
        fullbright: Some(true),
        ..set()
    });
    let faces = [
        TextureFaceSet {
            fullbright: Some(false),
            ..set()
        },
        TextureFaceSet {
            bump: Some(3),
            ..set()
        },
        TextureFaceSet {
            shiny: Some(64),
            ..set()
        },
        TextureFaceSet {
            media_flags: Some(true),
            mapping: Some(2),
            ..set()
        },
    ];
    for (index, face) in faces.iter().enumerate() {
        te.apply_face(index, face).unwrap();
    }
    let bytes = "00112233445566778899aabbccddeeff0000000000000000803f000000803f0000000000000000\
                 00002304630103000008030000000000000000000000000000000000000000";
    assert_eq!(hex(&te.to_bytes()), bytes);
    let views: Vec<_> = (0..4).map(|i| te.face_view(i).unwrap()).collect();
    assert_eq!((views[0].bump, views[0].fullbright), (3, false));
    assert_eq!((views[1].bump, views[1].fullbright), (3, true));
    assert_eq!((views[2].shiny, views[2].fullbright), (64, true));
    assert_eq!((views[3].media_flags, views[3].mapping), (true, 2));
    round_trips(bytes);
}

#[test]
fn rotation_uses_the_ieee_remainder_by_two_pi() {
    assert_eq!(TWO_PI.to_bits(), 0x40c9_0fdb);
    let mut te = entry();
    te.apply_default(&TextureFaceSet {
        rotation: Some(std::f32::consts::PI),
        ..set()
    });
    let rotations = [
        std::f32::consts::TAU,
        // The float nearest 3.5 * 2pi (computed in double), just under a tie.
        f32::from_bits(0x41af_eddf),
        f32::INFINITY,
        f32::NAN,
        1e30,
        -std::f32::consts::PI,
    ];
    for (index, rotation) in rotations.into_iter().enumerate() {
        let face = TextureFaceSet {
            rotation: Some(rotation),
            ..set()
        };
        te.apply_face(index, &face).unwrap();
    }
    let bytes = "00112233445566778899aabbccddeeff0000000000000000803f000000803f00000000000000\
                 00402000c01068060d0000000000000000000000000000000000000000000000000000";
    assert_eq!(hex(&te.to_bytes()), bytes);
    let rotation = |i| te.face_view(i).unwrap().rotation.to_bits();
    assert_eq!(te.default_view().unwrap().rotation.to_bits(), 0x4049_0fdb);
    assert_eq!(
        [
            rotation(0),
            rotation(1),
            rotation(2),
            rotation(3),
            rotation(4),
            rotation(5)
        ],
        [0, 0x4049_0fdb, 0, 0, 0x3ea1_01b2, 0xc049_0fdb]
    );
    round_trips(bytes);
}

#[test]
fn offsets_glow_and_nan_values() {
    let other: Uuid = OTHER_ID.parse().unwrap();
    let mut te = entry();
    let faces = [
        (
            0,
            TextureFaceSet {
                offset_u: Some(f32::NAN),
                offset_v: Some(-2.0),
                glow: Some(1.5),
                ..set()
            },
        ),
        (
            1,
            TextureFaceSet {
                glow: Some(-0.5),
                offset_u: Some(0.5),
                ..set()
            },
        ),
        (
            7,
            TextureFaceSet {
                repeat_u: Some(2.0),
                texture_id: Some(other),
                ..set()
            },
        ),
        (
            5,
            TextureFaceSet {
                repeat_u: Some(2.0),
                texture_id: Some(other),
                ..set()
            },
        ),
        (
            3,
            TextureFaceSet {
                repeat_u: Some(f32::NAN),
                ..set()
            },
        ),
        (
            2,
            TextureFaceSet {
                repeat_u: Some(f32::NAN),
                ..set()
            },
        ),
    ];
    for (index, face) in &faces {
        te.apply_face(*index, face).unwrap();
    }
    // Faces 5 and 7 share one group; the two NaN repeats do not.
    let bytes = "00112233445566778899aabbccddeeff8120112233445566778899aabbccddeeff00000000\
                 0000000000803f812000000040080000c07f040000c07f000000803f00000002004001ff7f00\
                 00000101800000000000000000000281017e000000000000000000000000000000000000";
    assert_eq!(hex(&te.to_bytes()), bytes);
    let first = te.face_view(0).unwrap();
    assert_eq!(first.offset_u.to_bits(), 0x3f80_0000);
    assert_eq!(first.offset_v.to_bits(), 0xbf80_0000);
    assert_eq!(first.glow.to_bits(), 0x3efc_fcfe);
    let second = te.face_view(1).unwrap();
    assert_eq!(second.glow.to_bits(), 0x3f01_8182);
    assert_eq!(second.offset_u.to_bits(), 0x3f00_0100);
    assert!(!te.has_face(4) && te.face_view(4).is_none());
    round_trips(bytes);
}

#[test]
fn max_faces_leaves_out_higher_faces() {
    let other: Uuid = OTHER_ID.parse().unwrap();
    let mut te = entry();
    for index in [0, 3] {
        let face = TextureFaceSet {
            texture_id: Some(other),
            ..set()
        };
        te.apply_face(index, &face).unwrap();
    }
    let black = TextureFaceSet {
        rgba: Some(Color4::from_floats(0.0, 0.0, 0.0, 1.0)),
        ..set()
    };
    te.apply_face(1, &black).unwrap();
    assert_eq!(
        hex(&te.to_bytes_max(2)),
        "00112233445566778899aabbccddeeff01112233445566778899aabbccddeeff0000000000\
         0002ffffff00000000803f000000803f0000000000000000000000000000000000000000000000\
         00000000000000000000"
    );
}

#[test]
fn faces_past_45_are_refused() {
    let mut te = entry();
    assert!(matches!(
        te.apply_face(MAX_FACES, &set()),
        Err(WireError::Limit { .. })
    ));
    // C# throws in `CreateFace` for a repeat-V bitfield naming face 45; the
    // same bitfield on repeat-U is clamped to 45 faces and changes nothing.
    let repeat_v = "00112233445566778899aabbccddeeff0000000000000000803f000000803f8880808080800000\
                    00004000000000000000000000000000000000";
    assert!(matches!(
        TextureEntry::from_bytes(&unhex(repeat_v)),
        Err(WireError::Limit { .. })
    ));
}

#[test]
fn a_ninth_bitfield_group_is_refused() {
    // C# accepts it; Ferroan caps the bitfield at eight groups.
    let data = "00112233445566778899aabbccddeeff80808080808080800111223344556677889900aabbcc\
                ddeeff0000000000000000803f000000803f00000000000000000000000000000000";
    assert!(matches!(
        TextureEntry::from_bytes(&unhex(data)),
        Err(WireError::Limit { .. })
    ));
}

#[test]
fn short_data_has_no_default_face() {
    let mut te = TextureEntry::from_bytes(&[0; 15]).unwrap();
    assert!(te.default_view().is_none());
    assert!(te.to_bytes().is_empty());
    te.apply_default(&TextureFaceSet {
        glow: Some(0.5),
        ..set()
    });
    assert!(te.default_view().is_none());
    // Sixteen bytes is a default face whose colour is missing.
    assert!(matches!(
        TextureEntry::from_bytes(&[0; 16]),
        Err(WireError::Short { .. })
    ));
}

#[test]
fn bitfields_use_seven_bits_per_byte() {
    let mut out = Vec::new();
    write_bitfield(&mut out, 1 << 44);
    assert_eq!(hex(&out), "84808080808000");
    out.clear();
    write_bitfield(&mut out, 0x7f);
    write_bitfield(&mut out, 0x80);
    write_bitfield(&mut out, 0);
    assert_eq!(hex(&out), "7f8100");
}
