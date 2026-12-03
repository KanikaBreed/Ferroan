// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A caller outside this crate can build hover settings and arm them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_physics::{
    FlagBody, GroundMapError, GroundSpan, HoverMeasure, Physics, PlacedBody, TargetCommand,
    TargetSettings,
};

fn flat_settings() -> TargetSettings {
    TargetSettings {
        ground: 21.0,
        span: GroundSpan::flat(),
        water: 20.0,
        script_gravity: 1.0,
        max_linear_speed: 250.0,
        linear_damping: 0.0,
        measure: HoverMeasure::Ground,
        volume_detect: false,
    }
}

#[test]
fn an_outside_caller_can_arm_flat_or_region_ground() {
    let physics = Physics::for_frame(1.0 / 45.0).expect("physics");
    let stored = physics
        .create_placed(PlacedBody {
            flags: FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [128.0, 128.0, 40.0],
            half: [0.5, 0.5, 0.5],
        })
        .expect("placed");
    assert!(stored.changed);
    assert!(physics.arm_target(0, flat_settings()).expect("arm"));
    assert!(
        physics
            .command_target(0, TargetCommand::SecondLife)
            .expect("mode")
    );
    assert!(
        physics
            .command_target(
                0,
                TargetCommand::Hover {
                    height: 2.0,
                    tau: 0.5,
                    repel: false,
                    water: None,
                },
            )
            .expect("hover")
    );
    physics.heartbeat(1.0 / 45.0).expect("step");
    assert!(physics.target_flags(0).expect("flags").hover);

    assert_eq!(
        GroundSpan::from_heightmap(2, 2, &[0.0, 1.0, f32::NAN, 3.0]),
        Err(GroundMapError::NonFiniteHeight)
    );
    assert_eq!(
        GroundSpan::from_heightmap(4_097, 1, &[]),
        Err(GroundMapError::InvalidField)
    );
    assert_eq!(
        GroundSpan::from_heightmap(2, 2, &[0.0; 3]),
        Err(GroundMapError::InvalidField)
    );

    let span = GroundSpan::from_heightmap(2, 2, &[21.0, 22.0, 24.0, 28.0]).expect("region");
    let mut settings = flat_settings();
    settings.span = span;
    settings.water = f32::NAN;
    assert!(
        !physics
            .arm_target(0, settings.clone())
            .expect("invalid settings")
    );
    assert!(physics.target_flags(0).expect("flags").hover);
    settings.water = 20.0;
    assert!(physics.arm_target(0, settings).expect("region controller"));
}
