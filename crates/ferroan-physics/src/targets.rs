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
// Cite HalcyonBasicForces.cs 1-33 and BasicForcesStepProvider.cs 1-39.
// The full Halcyon terms are also in licenses/Halcyon.txt.
//
// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/HalcyonBasicForces.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.Targets.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/BasicForcesStepProvider.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work. The Halcyon laws remain BSD-3-Clause.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! Move-to-target, hover and ground repel for one collision step.
//!
//! `HalcyonBasicForces.MoveToVelocity` (`HalcyonBasicForces.cs` 115–119),
//! `HeightAbove` (183–192) and `Hover` (201–235) take the pose at the start
//! of the step and return the velocity for that step. A cancelled repel
//! leaves the velocity it was given. Settling at the hover height turns
//! gravity off. The ground height is an argument, so an off-grid sample is
//! not read from terrain. This is not vehicle hover. The Second Life spring
//! that reads a live body is the other behaviour mode.

/// Halcyon's physics step, 15 ms (`StepSeconds`).
pub const STEP_SECONDS: f32 = 0.015;

/// The hover counts as at its height inside this band, times the damping.
pub const AT_HOVER_HEIGHT_TOLERANCE: f32 = 0.05;

/// A vertical speed under this, times the damping, is taken away outright.
pub const MIN_HOVER_DAMPING_VELOCITY: f32 = 0.01;

/// Hover damping's rate per second at a damping of 1.
pub const HOVER_DAMPING_MULTIPLIER: f32 = 2.0;

/// The damping a script hover hands the actor.
pub const SCRIPT_HOVER_DAMPING: f32 = 1.0;

/// What the hover measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverMeasure {
    /// Above the terrain.
    Ground,
    /// Above the higher of terrain and water.
    GroundAndWater,
    /// Above the water.
    Water,
    /// The region's Z, or a negative offset under the terrain.
    Absolute,
}

/// One hover step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoverStep {
    /// Vertical velocity for the step.
    pub vertical_velocity: f32,
    /// Gravity stays off while the controller acts, including while it settles.
    pub gravity_off: bool,
    /// The controller changed the velocity. A repel above its height does not.
    pub acts: bool,
}

/// `MoveToVelocity`. A zero distance is a cancelled target and returns zero.
pub fn move_to_velocity(distance: [f32; 3], tau: f32, step: f32) -> [f32; 3] {
    let keep = (1.0 - f64::from(STEP_SECONDS) / f64::from(tau))
        .powf(f64::from(step) / f64::from(STEP_SECONDS));
    let scale = ((1.0 - keep) / f64::from(step)) as f32;
    [
        distance[0] * scale,
        distance[1] * scale,
        distance[2] * scale,
    ]
}

/// `HeightAbove`. `ground` is the supplied height, not a terrain sample.
pub fn height_above(measure: HoverMeasure, z: f32, ground: f32, water: f32) -> f32 {
    match measure {
        HoverMeasure::GroundAndWater => z - ground.max(water),
        HoverMeasure::Water => z - water,
        HoverMeasure::Ground => z - ground,
        HoverMeasure::Absolute => {
            if z < ground {
                z - ground
            } else {
                z
            }
        }
    }
}

/// `Hover`, including ground repel (`repel`).
pub fn hover(
    height_above: f32,
    height: f32,
    tau: f32,
    repel: bool,
    vz: f32,
    step: f32,
) -> HoverStep {
    let damping = SCRIPT_HOVER_DAMPING;
    let (alpha, beta) = second_order(1.0 / tau, HOVER_DAMPING_MULTIPLIER * damping, step);
    if (height_above - height).abs() < AT_HOVER_HEIGHT_TOLERANCE * damping {
        return HoverStep {
            vertical_velocity: vz + hover_damping(vz, damping, beta),
            gravity_off: true,
            acts: true,
        };
    }
    let diff = height - height_above;
    if repel {
        if height_above > height + AT_HOVER_HEIGHT_TOLERANCE {
            return HoverStep {
                vertical_velocity: vz,
                gravity_off: false,
                acts: false,
            };
        }
        let mut dv = 0.0;
        if vz < 0.0 {
            dv -= vz;
        }
        dv += force_change(alpha, diff, tau, vz, 1.0);
        dv += hover_damping(vz, 1.0, beta);
        HoverStep {
            vertical_velocity: vz + dv,
            gravity_off: true,
            acts: true,
        }
    } else {
        let mut dv = 0.0;
        if math_sign(vz) != math_sign(diff) && damping > 0.75 {
            dv -= vz;
        }
        dv += force_change(alpha, diff, tau, vz, damping);
        dv += hover_damping(vz, damping, beta);
        HoverStep {
            vertical_velocity: vz + dv,
            gravity_off: true,
            acts: true,
        }
    }
}

/// `SecondOrder`. The eigenvalues of Halcyon's 15 ms map, raised to the step ratio.
fn second_order(kappa: f32, drag: f32, step: f32) -> (f32, f32) {
    let h0 = f64::from(STEP_SECONDS);
    let k = f64::from(kappa);
    let cc = f64::from(drag);
    let h = f64::from(step);
    let det0 = 1.0 - cc * h0;
    let (trace, beta) = if det0 > 0.0 {
        let ratio = h / h0;
        let tr0 = 2.0 - h0 * h0 * k - cc * h0;
        let disc = tr0 * tr0 - 4.0 * det0;
        let trace = if disc >= 0.0 && tr0 > 0.0 {
            let root = disc.sqrt();
            ((tr0 + root) / 2.0).powf(ratio) + ((tr0 - root) / 2.0).powf(ratio)
        } else {
            let angle = ((-disc).max(0.0).sqrt() / 2.0).atan2(tr0 / 2.0);
            2.0 * det0.powf(ratio / 2.0) * (ratio * angle).cos()
        };
        (trace, det0.powf(ratio))
    } else {
        let disc = cc * cc - 4.0 * k;
        let trace = if disc >= 0.0 {
            let root = disc.sqrt();
            ((-cc + root) / 2.0 * h).exp() + ((-cc - root) / 2.0 * h).exp()
        } else {
            2.0 * (-cc * h / 2.0).exp() * ((-disc).sqrt() / 2.0 * h).cos()
        };
        (trace, (-cc * h).exp())
    };
    ((((trace - 1.0 - beta) / h) as f32), (beta as f32))
}

fn force_change(alpha: f32, diff: f32, tau: f32, vz: f32, damping: f32) -> f32 {
    if vz.abs() <= MIN_HOVER_DAMPING_VELOCITY * damping {
        diff * STEP_SECONDS / tau
    } else {
        -alpha * diff
    }
}

fn hover_damping(vz: f32, damping: f32, beta: f32) -> f32 {
    if vz == 0.0 {
        0.0
    } else if vz.abs() <= MIN_HOVER_DAMPING_VELOCITY * damping {
        -vz * damping
    } else {
        (beta - 1.0) * vz
    }
}

/// `MathF.Sign`: zero stays zero, including a negative zero.
fn math_sign(value: f32) -> i32 {
    if value < 0.0 {
        -1
    } else if value > 0.0 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::{HoverMeasure, height_above, hover, move_to_velocity};

    fn bits(value: f32) -> String {
        format!("{value:08X}", value = value.to_bits())
    }

    fn word<'a>(line: &'a str, name: &str) -> &'a str {
        line.strip_prefix(name)
            .unwrap_or_else(|| panic!("missing {name} in {line}"))
            .trim()
    }

    #[test]
    fn target_steps_match_the_pinned_laws() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/jolt-file/targets/step.txt"
        );
        let text = std::fs::read_to_string(path).expect("targets fixture");
        let digest_at = text.rfind("digest ").expect("digest");
        let body = &text[..digest_at];
        let recorded = text[digest_at..]
            .trim_end()
            .strip_prefix("digest ")
            .unwrap();
        assert_eq!(sha256(body.as_bytes()), recorded);
        assert!(text.contains("native not_called\n"));
        assert!(text.contains("terrain not_sampled\n"));
        assert!(text.contains("vehicle not_used\n"));
        assert!(text.contains("cases 9\n"));

        let lines: Vec<&str> = text.lines().collect();
        let mut index = 0;
        let mut seen = 0u32;
        while index < lines.len() {
            if !lines[index].starts_with("case ") {
                index += 1;
                continue;
            }
            let start = index + 1;
            let mut end = start;
            while end < lines.len()
                && !lines[end].starts_with("case ")
                && !lines[end].starts_with("digest ")
            {
                end += 1;
            }
            let block = &lines[start..end];
            index = end;
            seen += 1;
            let kind = word(block[0], "kind ");
            match kind {
                "move" => {
                    let distance = words(word(block[1], "distance "));
                    let tau = f32::from_bits(hex(word(block[2], "tau ")));
                    let step = f32::from_bits(hex(word(block[3], "step ")));
                    let got = move_to_velocity(
                        [
                            f32::from_bits(hex(&distance[0])),
                            f32::from_bits(hex(&distance[1])),
                            f32::from_bits(hex(&distance[2])),
                        ],
                        tau,
                        step,
                    );
                    let want = words(word(block[4], "velocity "));
                    assert_eq!(bits(got[0]), want[0]);
                    assert_eq!(bits(got[1]), want[1]);
                    assert_eq!(bits(got[2]), want[2]);
                }
                "hover" => {
                    let above = f32::from_bits(hex(word(block[1], "height_above ")));
                    let height = f32::from_bits(hex(word(block[2], "height ")));
                    let tau = f32::from_bits(hex(word(block[3], "tau ")));
                    let repel = word(block[4], "repel ") == "true";
                    let vz = f32::from_bits(hex(word(block[5], "vz ")));
                    let step = f32::from_bits(hex(word(block[6], "step ")));
                    let got = hover(above, height, tau, repel, vz, step);
                    assert_eq!(bits(got.vertical_velocity), word(block[7], "velocity "));
                    assert_eq!(
                        if got.gravity_off { "true" } else { "false" },
                        word(block[8], "gravity_off ")
                    );
                    assert_eq!(
                        if got.acts { "true" } else { "false" },
                        word(block[9], "acts ")
                    );
                }
                "height" => {
                    let measure = match word(block[1], "hover_type ") {
                        "Ground" => HoverMeasure::Ground,
                        "GroundAndWater" => HoverMeasure::GroundAndWater,
                        "Water" => HoverMeasure::Water,
                        "Absolute" => HoverMeasure::Absolute,
                        other => panic!("hover type {other}"),
                    };
                    let z = f32::from_bits(hex(word(block[2], "z ")));
                    let ground = f32::from_bits(hex(word(block[3], "ground ")));
                    let water = f32::from_bits(hex(word(block[4], "water ")));
                    let got = height_above(measure, z, ground, water);
                    assert_eq!(bits(got), word(block[5], "height_above "));
                }
                other => panic!("kind {other}"),
            }
        }
        assert_eq!(seen, 9);
    }

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    fn hex(text: &str) -> u32 {
        u32::from_str_radix(text, 16).expect("hex")
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .fold(String::new(), |mut out, byte| {
                out.push_str(&format!("{byte:02X}"));
                out
            })
    }
}
