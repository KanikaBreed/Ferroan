// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The public surface a downstream crate sees: the extra-parameters walk, the
//! colour it resolves and the bitmap it sizes and clears.
//!
//! `src/draw/recordings.rs` holds the comparison with the pin, case by case.
//! This file is the other half: that the crate can be used from outside it at
//! all, that the two refusals are refusals and not panics, and that the bitmap
//! a caller gets is the store the recording hashes.
//!
//! Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_modules::draw::{Bitmap, DrawParams, ParamError, SkColor, parse};

#[test]
fn a_caller_can_walk_the_parameters_and_build_the_bitmap_they_size() {
    let params: DrawParams = parse("width:8,height:6,alpha:128,bgcolor:FF0000")
        .expect("a well-formed parameter string walks");
    assert_eq!((params.width, params.height, params.alpha), (8, 6, 128));
    assert_eq!(params.bg_color, SkColor(0x00FF0000));
    assert_eq!(params.alt_data_delim, ';');

    let mut bitmap = Bitmap::new(params.width, params.height).expect("8x6 allocates");
    assert_eq!(bitmap.row_bytes(), 32);
    assert_eq!(bitmap.data().len(), 8 * 6 * 4);
    bitmap.clear(params.clear_color());
    // The clear is the background's colour components under the parameter's
    // alpha (451), premultiplied on the way into the store: red 255 under an
    // alpha of 128 is 128 in the red channel and 128 in the alpha.
    assert_eq!(bitmap.pixel(0, 0), Some([0x80, 0x00, 0x00, 0x80]));
    assert_eq!(bitmap.pixel(7, 5), Some([0x80, 0x00, 0x00, 0x80]));
}

#[test]
fn the_two_refusals_are_errors_and_not_panics() {
    assert!(matches!(
        parse("altdatadelim:"),
        Err(ParamError::EmptyAltDataDelim)
    ));
    let long = "width:16,".repeat(9_000);
    assert!(long.len() > 64 * 1024);
    assert!(matches!(parse(&long), Err(ParamError::TooLong { .. })));
    // A string just under the bound walks, so the bound is the length and not
    // the content: 7,281 nine-byte pairs, seven bytes short of 64 KiB.
    let at_bound = "width:16,".repeat(64 * 1024 / 9);
    assert_eq!(at_bound.len(), 64 * 1024 - 7);
    assert!(parse(&at_bound).is_ok());
}

#[test]
fn a_bitmap_the_size_the_clamps_allow_is_the_one_the_recording_hashes() {
    // The largest edge the clamp lets through, and the default.
    for (width, height) in [(1_u32, 1_u32), (256, 256), (2048, 2048)] {
        let mut bitmap = Bitmap::new(width, height).expect("the clamp keeps the size allocatable");
        assert_eq!(
            bitmap.data().len() as u64,
            u64::from(width) * u64::from(height) * 4
        );
        bitmap.clear(SkColor::WHITE);
        assert!(
            bitmap
                .data()
                .chunks(4)
                .all(|pixel| pixel == [0xFF, 0xFF, 0xFF, 0xFF])
        );
    }
}
