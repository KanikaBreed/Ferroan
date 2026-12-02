// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite HalcyonPhysicalLimits.cs 1-28. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/HalcyonPhysicalLimits.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Halcyon's size of a physical object.
//!
//! `Check` (`HalcyonPhysicalLimits.cs` 63–79) refuses two sides under 0.009 m,
//! one side over 256 m, or two sides over 128 m. `Include` (91–101) grows the
//! world-axis box by the eight rotated corners. `JoltPrim.CheckPhysicalSize`
//! (338–363) applies that only while basic forces are InWorldz, and only when
//! the complexity check did not refuse.

/// A side under this counts toward `TooSmall`. `MinSizeForDynamic`.
pub const MIN_SIZE_FOR_DYNAMIC: f32 = 0.009;

/// One side over twice this, or two sides over this, is `TooLarge`.
pub const MAX_PHYSICAL_DIMENSION: f32 = 128.0;

/// What `HalcyonPhysicalLimits.Check` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalVerdict {
    /// The object may be simulated.
    Ok,
    /// Two or more sides are under [`MIN_SIZE_FOR_DYNAMIC`].
    TooSmall,
    /// A side is over 256 m, or two sides are over 128 m.
    TooLarge,
}

/// Halcyon's two checks, minimum first.
#[must_use]
pub fn check_extent(x: f32, y: f32, z: f32) -> PhysicalVerdict {
    let mut too_small = 0;
    if x < MIN_SIZE_FOR_DYNAMIC {
        too_small += 1;
    }
    if y < MIN_SIZE_FOR_DYNAMIC {
        too_small += 1;
    }
    if z < MIN_SIZE_FOR_DYNAMIC {
        too_small += 1;
    }
    if too_small >= 2 {
        return PhysicalVerdict::TooSmall;
    }
    let twice = MAX_PHYSICAL_DIMENSION * 2.0;
    if x > twice || y > twice || z > twice {
        return PhysicalVerdict::TooLarge;
    }
    let mut too_large = 0;
    if x > MAX_PHYSICAL_DIMENSION {
        too_large += 1;
    }
    if y > MAX_PHYSICAL_DIMENSION {
        too_large += 1;
    }
    if z > MAX_PHYSICAL_DIMENSION {
        too_large += 1;
    }
    if too_large >= 2 {
        PhysicalVerdict::TooLarge
    } else {
        PhysicalVerdict::Ok
    }
}

/// Grow `min` and `max` by one part. `rotation` is xyzw, the same order as
/// `System.Numerics.Quaternion`.
pub fn include_part(
    position: [f32; 3],
    rotation: [f32; 4],
    size: [f32; 3],
    min: &mut [f32; 3],
    max: &mut [f32; 3],
) {
    let half = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
    for i in 0..8 {
        let corner = [
            if i & 1 == 0 { -half[0] } else { half[0] },
            if i & 2 == 0 { -half[1] } else { half[1] },
            if i & 4 == 0 { -half[2] } else { half[2] },
        ];
        let p = add(position, transform(corner, rotation));
        for axis in 0..3 {
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
}

/// `.NET 10` `Vector3.Transform` by a quaternion.
///
/// `Vector4.Transform` builds `(x, y, z, 1)`, conjugates the rotation, and
/// concatenates. `Concatenate(a, b)` is `b * a`, and `operator *` is the
/// DirectX multiply (`Quaternion.cs`).
pub(crate) fn transform(value: [f32; 3], rotation: [f32; 4]) -> [f32; 3] {
    let point = [value[0], value[1], value[2], 1.0];
    let conjugate = [-rotation[0], -rotation[1], -rotation[2], rotation[3]];
    let temp = quaternion_mul(point, conjugate);
    let result = quaternion_mul(rotation, temp);
    [result[0], result[1], result[2]]
}

/// `Quaternion.operator *`, value2 multiplied on the left of value1.
pub(crate) fn quaternion_mul(left: [f32; 4], right: [f32; 4]) -> [f32; 4] {
    let mut result = [
        right[0] * left[3],
        right[1] * left[3],
        right[2] * left[3],
        right[3] * left[3],
    ];
    let steps = [
        ([3, 2, 1, 0], [1.0_f32, -1.0, 1.0, -1.0], left[0]),
        ([2, 3, 0, 1], [1.0, 1.0, -1.0, -1.0], left[1]),
        ([1, 0, 3, 2], [-1.0, 1.0, 1.0, -1.0], left[2]),
    ];
    for (index, sign, element) in steps {
        for lane in 0..4 {
            let term = right[index[lane]] * element;
            result[lane] = term.mul_add(sign[lane], result[lane]);
        }
    }
    result
}

fn add(left: [f32; 3], right: [f32; 3]) -> [f32; 3] {
    [left[0] + right[0], left[1] + right[1], left[2] + right[2]]
}

/// `SceneObjectPart.PhysicsCost` when the actor's cost is a shape count
/// (`SceneObjectPart.cs` 1882–1903). `NONE` returns 0 before the actor is asked.
#[must_use]
pub fn reported_shape_cost(shape_none: bool, actor_cost: f32) -> f32 {
    if shape_none { 0.0 } else { actor_cost }
}

#[cfg(test)]
mod tests {
    use crate::analytic::{AnalyticShape, analytic_mass, free_flight};

    use std::path::PathBuf;

    use super::{PhysicalVerdict, check_extent, include_part};

    const POSITION_M: f32 = 0.001;
    const VELOCITY_MPS: f32 = 0.01;

    #[test]
    fn the_size_rules_match_the_boundaries() {
        assert_eq!(check_extent(1.0, 1.0, 1.0), PhysicalVerdict::Ok);
        assert_eq!(check_extent(0.008, 0.008, 1.0), PhysicalVerdict::TooSmall);
        assert_eq!(check_extent(0.009, 0.008, 1.0), PhysicalVerdict::Ok);
        assert_eq!(check_extent(257.0, 1.0, 1.0), PhysicalVerdict::TooLarge);
        assert_eq!(check_extent(129.0, 129.0, 1.0), PhysicalVerdict::TooLarge);
        assert_eq!(check_extent(128.0, 128.0, 1.0), PhysicalVerdict::Ok);
        assert_eq!(check_extent(100.0, 100.0, 100.0), PhysicalVerdict::Ok);
    }

    #[test]
    fn the_resize_matches_the_recording() {
        let text = std::fs::read_to_string(fixture()).unwrap();
        let gravity_z = hex_line(&text, "gravity_z ");
        let damping = hex_line(&text, "linear_damping ");
        let heartbeat = hex_line(&text, "heartbeat ");
        let steps: u32 = text
            .lines()
            .find(|line| line.starts_with("collision_steps "))
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(gravity_z.to_bits(), (-9.80665f32).to_bits());
        assert_eq!(steps, 6);
        for line in text.lines().filter(|line| line.starts_with("check ")) {
            let verdict = word(line, "verdict ");
            let got = check_extent(field(line, "x "), field(line, "y "), field(line, "z "));
            assert_eq!(verdict_name(got), verdict, "{line}");
        }
        let include = text
            .lines()
            .find(|line| line.starts_with("include "))
            .unwrap();
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        include_part(
            [
                field(include, "px "),
                field(include, "py "),
                field(include, "pz "),
            ],
            [
                field(include, "qx "),
                field(include, "qy "),
                field(include, "qz "),
                field(include, "qw "),
            ],
            [
                field(include, "sx "),
                field(include, "sy "),
                field(include, "sz "),
            ],
            &mut min,
            &mut max,
        );
        let extent = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
        assert_eq!(extent[0].to_bits(), field(include, "ex ").to_bits());
        assert_eq!(extent[1].to_bits(), field(include, "ey ").to_bits());
        assert_eq!(extent[2].to_bits(), field(include, "ez ").to_bits());
        assert_eq!(
            verdict_name(check_extent(extent[0], extent[1], extent[2])),
            word(include, "verdict ")
        );
        assert_eq!(word(include, "verdict "), "TooLarge");
        let box1 = mass_bits(&text, "box1");
        let box2 = mass_bits(&text, "box2");
        let sphere = mass_bits(&text, "sphere");
        assert_eq!(
            box1,
            analytic_mass(AnalyticShape::Box { half: [0.5; 3] }).to_bits()
        );
        assert_eq!(
            box2,
            analytic_mass(AnalyticShape::Box { half: [1.0; 3] }).to_bits()
        );
        // GetBodyMass for this sphere is one ULP under volume times density.
        assert_eq!(sphere, 0x4227_8D36);
        assert_eq!(
            analytic_mass(AnalyticShape::Sphere { radius: 1.0 }).to_bits(),
            sphere + 1
        );
        let nan = text.lines().find(|line| line.starts_with("nan ")).unwrap();
        assert_eq!(field(nan, "sx ").to_bits(), 2.0f32.to_bits());
        assert_eq!(field(nan, "sy ").to_bits(), 2.0f32.to_bits());
        assert_eq!(field(nan, "sz ").to_bits(), 2.0f32.to_bits());
        let small0 = actor(&text, "small", 0);
        let small1 = actor(&text, "small", 1);
        let small2 = actor(&text, "small", 2);
        let small3 = actor(&text, "small", 3);
        assert_eq!(
            check_extent(small0.size[0], small0.size[1], small0.size[2]),
            PhysicalVerdict::TooSmall
        );
        assert_eq!(small0.held, 1);
        assert_eq!(small0.physical, 1);
        assert_eq!(small0.motion, "Kinematic");
        assert_eq!(small1.held, 1);
        assert_eq!(small0.position[2].to_bits(), small1.position[2].to_bits());
        assert_eq!(small2.held, 0);
        assert_eq!(small2.physical, 1);
        assert_eq!(small2.motion, "Dynamic");
        let wide = actor(&text, "wide", 0);
        assert_eq!(
            check_extent(wide.size[0], wide.size[1], wide.size[2]),
            PhysicalVerdict::TooLarge
        );
        assert_eq!(wide.held, 1);
        assert_eq!(wide.physical, 1);
        assert_eq!(wide.motion, "Kinematic");
        let turned = actor(&text, "turned", 0);
        assert_eq!(turned.held, 1);
        assert_eq!(turned.physical, 1);
        let flight = free_flight(
            small2.position,
            small2.velocity,
            [0.0, 0.0, gravity_z],
            damping,
            heartbeat,
            steps,
            1,
        );
        assert!(within(small3.position, flight.position, POSITION_M));
        assert!(within(small3.velocity, flight.velocity, VELOCITY_MPS));
        assert!(small3.position[2] < small2.position[2]);
    }

    #[test]
    fn the_worker_resize_matches_the_recording() {
        use crate::{BodyEdit, BodyMotion, Physics};

        let text = std::fs::read_to_string(fixture()).unwrap();
        let heartbeat = hex_line(&text, "heartbeat ");
        let gravity_z = hex_line(&text, "gravity_z ");
        let damping = hex_line(&text, "linear_damping ");
        let steps: u32 = text
            .lines()
            .find(|line| line.starts_with("collision_steps "))
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .expect("resize ini");

        let mass_owner = Physics::start(&config, heartbeat).expect("mass worker");
        mass_owner
            .create_placed(physical_at([40.0, 40.0, 40.0], [0.5; 3]))
            .expect("mass body");
        let box1 = mass_owner
            .edit_body(0, BodyEdit::Size([1.0; 3]))
            .expect("box1");
        assert!(box1.applied);
        assert_eq!(box1.mass.to_bits(), mass_bits(&text, "box1"));
        let box2 = mass_owner
            .edit_body(0, BodyEdit::Size([2.0; 3]))
            .expect("box2");
        assert_eq!(box2.id, box1.id);
        assert_eq!(box2.mass.to_bits(), mass_bits(&text, "box2"));
        let sphere = mass_owner.edit_body(0, BodyEdit::Sphere).expect("sphere");
        assert_eq!(sphere.id, box1.id);
        assert_eq!(sphere.mass.to_bits(), mass_bits(&text, "sphere"));
        let refused = mass_owner
            .edit_body(0, BodyEdit::Size([f32::NAN, 1.0, 1.0]))
            .expect("nan");
        assert!(!refused.applied);
        assert_eq!(refused.id, box1.id);
        assert_eq!(refused.size[0].to_bits(), 2.0f32.to_bits());
        assert_eq!(refused.size[1].to_bits(), 2.0f32.to_bits());
        assert_eq!(refused.size[2].to_bits(), 2.0f32.to_bits());
        let count = mass_owner.shape_count(0).expect("cost").expect("prim");
        let actor_cost = field(line_starting(&text, "cost actor "), "actor ");
        assert_eq!(count.to_bits(), actor_cost.to_bits());
        let ellipsoid = mass_owner
            .edit_body(0, BodyEdit::Size([2., 1., 1.]))
            .unwrap();
        assert!(ellipsoid.applied);
        assert_eq!(ellipsoid.mass.to_bits(), mass_bits(&text, "ellipsoid"));
        assert_eq!(
            mass_owner.shape_count(0).unwrap().unwrap().to_bits(),
            field(line_starting(&text, "cost ellipsoid "), "ellipsoid ").to_bits()
        );
        drop(mass_owner);

        let small = Physics::start(&config, heartbeat).expect("small worker");
        let small0 = actor(&text, "small", 0);
        small
            .create_placed(physical_at(small0.position, [0.5; 3]))
            .expect("small body");
        let held = small
            .edit_body(0, BodyEdit::Size(small0.size))
            .expect("hold");
        assert!(held.applied);
        assert!(held.held);
        assert!(held.physical);
        assert_eq!(held.motion, BodyMotion::Kinematic);
        assert_eq!(held.position[2].to_bits(), small0.position[2].to_bits());
        small.heartbeat(f64::from(heartbeat)).expect("held step");
        let stayed = small
            .edit_body(0, BodyEdit::Size(small0.size))
            .expect("stayed");
        let small1 = actor(&text, "small", 1);
        assert!(stayed.held);
        assert_eq!(stayed.id, held.id);
        assert_eq!(stayed.position[2].to_bits(), small1.position[2].to_bits());
        let small2 = actor(&text, "small", 2);
        let released = small
            .edit_body(0, BodyEdit::Size(small2.size))
            .expect("release");
        assert!(!released.held);
        assert!(released.physical);
        assert_eq!(released.motion, BodyMotion::Dynamic);
        assert_eq!(released.id, held.id);
        assert_eq!(released.position[2].to_bits(), small2.position[2].to_bits());
        small.heartbeat(f64::from(heartbeat)).expect("fall");
        let fallen = small
            .edit_body(0, BodyEdit::Size(small2.size))
            .expect("fallen");
        let small3 = actor(&text, "small", 3);
        assert_eq!(fallen.id, held.id);
        assert!(within(fallen.position, small3.position, POSITION_M));
        assert!(within(fallen.velocity, small3.velocity, VELOCITY_MPS));
        let flight = free_flight(
            released.position,
            released.velocity,
            [0.0, 0.0, gravity_z],
            damping,
            heartbeat,
            steps,
            1,
        );
        assert!(within(fallen.position, flight.position, POSITION_M));
        drop(small);

        let wide_snap = actor(&text, "wide", 0);
        let wide = Physics::start(&config, heartbeat).expect("wide worker");
        wide.create_placed(physical_at(wide_snap.position, [0.5; 3]))
            .expect("wide body");
        let wide_held = wide
            .edit_body(0, BodyEdit::Size(wide_snap.size))
            .expect("wide hold");
        assert!(wide_held.held);
        assert!(wide_held.physical);
        assert_eq!(wide_held.motion, BodyMotion::Kinematic);
        drop(wide);

        let turned_snap = actor(&text, "turned", 0);
        let include = text
            .lines()
            .find(|line| line.starts_with("include "))
            .unwrap();
        let turned = Physics::start(&config, heartbeat).expect("turned worker");
        turned
            .create_placed(physical_at(turned_snap.position, [0.5; 3]))
            .expect("turned body");
        turned
            .edit_body(
                0,
                BodyEdit::Rotation([
                    field(include, "qx "),
                    field(include, "qy "),
                    field(include, "qz "),
                    field(include, "qw "),
                ]),
            )
            .expect("yaw");
        turned.heartbeat(f64::from(heartbeat)).unwrap();
        let turned_held = turned
            .edit_body(0, BodyEdit::Size(turned_snap.size))
            .expect("turned hold");
        assert!(turned_held.held);
        assert!(turned_held.physical);
        assert_eq!(turned_held.motion, BodyMotion::Kinematic);
        assert_eq!(
            turned_held.motion.name(),
            word(line_starting(&text, "turned afterStep "), "afterStep ")
        );
        drop(turned);

        assert_eq!(
            word(line_starting(&text, "link alone root "), "root "),
            "Ok"
        );
        assert_eq!(
            word(line_starting(&text, "link alone child "), "child "),
            "Ok"
        );
        assert_eq!(
            word(line_starting(&text, "link combined "), "combined "),
            "TooLarge"
        );
        let link0 = link_root(&text, 0);
        let child = line_starting(&text, "link child ");
        let link = Physics::start(&config, heartbeat).expect("link worker");
        link.create_placed(physical_at(
            link0.position,
            [
                link0.size[0] * 0.5,
                link0.size[1] * 0.5,
                link0.size[2] * 0.5,
            ],
        ))
        .expect("link root");
        let linked = link
            .edit_body(
                0,
                BodyEdit::Link {
                    position: link0.position,
                    rotation: [
                        field(child, "qx "),
                        field(child, "qy "),
                        field(child, "qz "),
                        field(child, "qw "),
                    ],
                    size: [
                        field(child, "sx "),
                        field(child, "sy "),
                        field(child, "sz "),
                    ],
                },
            )
            .expect("link");
        assert!(linked.held);
        assert!(linked.physical);
        assert_eq!(linked.motion, BodyMotion::Kinematic);
        let link2 = link_root(&text, 2);
        let released_link = link
            .edit_body(
                0,
                BodyEdit::LinkedSize {
                    part: 0,
                    size: [10.0, 10.0, 10.0],
                },
            )
            .expect("unlink hold");
        assert!(!released_link.held);
        assert!(released_link.physical);
        assert_eq!(released_link.motion, BodyMotion::Dynamic);
        assert_eq!(released_link.id, linked.id);
        assert_eq!(
            released_link.position[2].to_bits(),
            link2.position[2].to_bits()
        );
        link.heartbeat(f64::from(heartbeat)).expect("link fall");
        let fallen_link = link
            .edit_body(
                0,
                BodyEdit::LinkedSize {
                    part: 0,
                    size: [10.0, 10.0, 10.0],
                },
            )
            .expect("link fallen");
        let link3 = link_root(&text, 3);
        assert_eq!(fallen_link.id, linked.id);
        assert!(fallen_link.position[2] < released_link.position[2]);
        assert!(within(fallen_link.position, link3.position, POSITION_M));
        assert!(within(fallen_link.velocity, link3.velocity, VELOCITY_MPS));
        drop(link);

        for (selected, expected) in [(true, "selected fitting "), (false, "independent fitting ")] {
            let worker = Physics::start(&config, heartbeat).unwrap();
            let mut body = physical_at([0., 0., 100.], [0.5; 3]);
            body.flags.selected = selected;
            worker.create_placed(body).unwrap();
            if !selected {
                worker.edit_body(0, BodyEdit::HoldStill(true)).unwrap();
            }
            assert!(
                worker
                    .edit_body(0, BodyEdit::Size([257., 1., 1.]))
                    .unwrap()
                    .held
            );
            let fits = worker.edit_body(0, BodyEdit::Size([1.; 3])).unwrap();
            assert!(!fits.held);
            assert_eq!(
                fits.motion.name(),
                word(line_starting(&text, expected), "fitting ")
            );
            if !selected {
                assert_eq!(
                    worker
                        .edit_body(0, BodyEdit::HoldStill(false))
                        .unwrap()
                        .motion,
                    BodyMotion::Dynamic
                );
            }
        }
        let worker = Physics::start(&config, heartbeat).unwrap();
        let at = [40., 140., 1000.];
        worker.create_placed(physical_at(at, [0.5; 3])).unwrap();
        let identity = [0., 0., 0., 1.];
        worker
            .edit_body(
                0,
                BodyEdit::Link {
                    position: at,
                    rotation: identity,
                    size: [1.; 3],
                },
            )
            .unwrap();
        for _ in 0..120 {
            worker.heartbeat(f64::from(heartbeat)).unwrap();
        }
        let resized = worker
            .edit_body(
                0,
                BodyEdit::LinkedSize {
                    part: 0,
                    size: [2.; 3],
                },
            )
            .unwrap();
        assert!(at[2] - resized.position[2] > 256.);
        assert_eq!(
            resized.motion.name(),
            word(line_starting(&text, "fallingLink resized "), "resized ")
        );
        assert!(!resized.held);
    }

    fn physical_at(position: [f32; 3], half: [f32; 3]) -> crate::PlacedBody {
        crate::PlacedBody {
            flags: crate::FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position,
            half,
        }
    }

    fn link_root(text: &str, step: u32) -> ActorSnap {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("link actor root step {step} ")))
            .unwrap_or_else(|| panic!("link {step}"));
        ActorSnap {
            held: word(line, "held ").parse().unwrap(),
            physical: word(line, "physical ").parse().unwrap(),
            motion: word(line, "motion ").to_string(),
            size: [field(line, "sx "), field(line, "sy "), field(line, "sz ")],
            position: [field(line, "px "), field(line, "py "), field(line, "pz ")],
            velocity: [field(line, "vx "), field(line, "vy "), field(line, "vz ")],
        }
    }

    struct ActorSnap {
        held: u32,
        physical: u32,
        motion: String,
        size: [f32; 3],
        position: [f32; 3],
        velocity: [f32; 3],
    }

    fn actor(text: &str, name: &str, step: u32) -> ActorSnap {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("actor {name} step {step} ")))
            .unwrap_or_else(|| panic!("{name} {step}"));
        ActorSnap {
            held: word(line, "held ").parse().unwrap(),
            physical: word(line, "physical ").parse().unwrap(),
            motion: word(line, "motion ").to_string(),
            size: [field(line, "sx "), field(line, "sy "), field(line, "sz ")],
            position: [field(line, "px "), field(line, "py "), field(line, "pz ")],
            velocity: [field(line, "vx "), field(line, "vy "), field(line, "vz ")],
        }
    }

    fn mass_bits(text: &str, name: &str) -> u32 {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("mass {name} ")))
            .unwrap();
        field(line, &format!("{name} ")).to_bits()
    }

    fn line_starting<'a>(text: &'a str, prefix: &str) -> &'a str {
        text.lines().find(|line| line.starts_with(prefix)).unwrap()
    }

    fn verdict_name(verdict: PhysicalVerdict) -> &'static str {
        match verdict {
            PhysicalVerdict::Ok => "Ok",
            PhysicalVerdict::TooSmall => "TooSmall",
            PhysicalVerdict::TooLarge => "TooLarge",
        }
    }

    fn within(left: [f32; 3], right: [f32; 3], limit: f32) -> bool {
        left.iter()
            .zip(right)
            .all(|(a, b)| a.is_finite() && b.is_finite() && (a - b).abs() <= limit)
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-record/resize.txt")
    }

    fn hex_line(text: &str, key: &str) -> f32 {
        let line = text.lines().find(|line| line.starts_with(key)).unwrap();
        from_hex(&line[key.len()..])
    }

    fn field(line: &str, key: &str) -> f32 {
        from_hex(word(line, key))
    }

    fn word<'a>(line: &'a str, key: &str) -> &'a str {
        let at = line.find(key).unwrap_or_else(|| panic!("missing {key}"));
        let rest = &line[at + key.len()..];
        rest.split(' ').next().unwrap()
    }

    fn from_hex(token: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(token.trim(), 16).unwrap())
    }
}
