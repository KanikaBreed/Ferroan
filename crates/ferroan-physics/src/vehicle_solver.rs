// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleMotorSolver.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Vehicles/VehicleSpring.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! A vehicle motor and friction on one axis, and a damped spring, each as the
//! exact solution over the step the engine takes.
//!
//! `VehicleMotorSolver` solves, on one axis of the vehicle frame,
//!
//! ```text
//! dv/dt = g(s) * (M - v) / Tm  -  v / Tf  +  a          g(s) = e^(-s / Td)
//! ```
//!
//! with v the velocity, M the motor direction, Tm the motor timescale, Td the
//! motor decay timescale, s the time since the motor was set, Tf the friction
//! timescale and a a constant acceleration (the vehicle's gravity along the
//! axis, zero for the angular motor). The integral is taken on panels no longer
//! than half the shortest timescale, each with a four-point Gauss-Legendre
//! rule; with the grip full the velocity settles at (M / Tm + a) / (1 / Tm + 1
//! / Tf).
//!
//! `VehicleSpring` solves hover and the vertical attractor's documented law,
//! e'' = -w^2 e - 2 z w e' with w = 1 / T and z the efficiency, exactly over a
//! step, so a span of time gives the same motion however it is cut into steps.

use ferroan_diag::{Kind, PHYSICS_VEHICLE_SOLVER_PANELS, drop_bound};

use crate::vehicle_laws::MAX_TIMESTEP_SCALE;

/// A friction timescale at or above this is no friction on that axis: the
/// documented way to turn friction off is a large timescale, and this is the
/// largest a script can set.
pub const FRICTION_OFF_TIMESTEP_SCALE: f64 = MAX_TIMESTEP_SCALE as f64;

/// The shortest timescale the solver takes: the lowest a region may set the
/// shortest script timescale to. A timescale below it (only an unset preset has
/// one) is taken as this.
pub const MIN_TIMESTEP_SCALE: f64 = 0.001;

const PANEL_SHARE_OF_TIMESTEP_SCALE: f64 = 0.5;

/// The most Gauss-Legendre panels one motor step takes, as the pin caps them
/// (`VehicleMotorSolver.cs` 47). The count comes from the host's step length and
/// the script-held timescales, so a step past the cap integrates on this many
/// wider panels and reports the drop (`physics.vehicle-solver-panels`) instead of
/// running an unbounded loop; the pin caps silently, Ferroan leaves a readout.
const MAX_PANELS: i32 = 256;

// Four-point Gauss-Legendre nodes and weights on [-1, 1].
const GAUSS_NODES: [f64; 4] = [
    -0.8611363115940526,
    -0.3399810435848563,
    0.3399810435848563,
    0.8611363115940526,
];
const GAUSS_WEIGHTS: [f64; 4] = [
    0.3478548451374538,
    0.6521451548625461,
    0.6521451548625461,
    0.3478548451374538,
];

/// The motor's grip s seconds after it was set: e^(-s / Td). Zero for a motor
/// never set or released (s infinite).
#[must_use]
pub fn grip(age: f64, decay_timescale: f64) -> f64 {
    if age.is_infinite() && age.is_sign_positive() {
        0.0
    } else {
        (-age.max(0.0) / decay_timescale).exp()
    }
}

/// The friction rate 1 / Tf on an axis, or 0 when its timescale is the "off"
/// value.
#[must_use]
pub fn friction_rate(friction_timescale: f64) -> f64 {
    if friction_timescale >= FRICTION_OFF_TIMESTEP_SCALE {
        0.0
    } else {
        1.0 / friction_timescale
    }
}

/// The velocity on one axis after a step of h seconds of the motor-and-friction
/// equation, starting from v0 with the motor set age seconds before the step
/// (infinite: no motor).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn step(
    v0: f64,
    motor: f64,
    motor_timescale: f64,
    decay_timescale: f64,
    age: f64,
    friction_timescale: f64,
    h: f64,
    accel: f64,
) -> f64 {
    let motor_timescale = motor_timescale.max(MIN_TIMESTEP_SCALE);
    let decay_timescale = decay_timescale.max(MIN_TIMESTEP_SCALE);
    let friction_timescale = friction_timescale.max(MIN_TIMESTEP_SCALE);
    let kf = friction_rate(friction_timescale);
    let grip0 = grip(age, decay_timescale);
    if h <= 0.0 {
        return v0;
    }

    // No motor: friction and gravity, v = v0 e^(-h / Tf) + a Tf (1 - e^(-h /
    // Tf)); with no friction, v0 + a h.
    if grip0 <= 0.0 {
        return friction_step(v0, friction_timescale, h, accel);
    }

    // The motor's pull integrated over the step: A(t) = integral of g / Tm =
    // g0 (Td / Tm) (1 - e^(-t / Td)).
    let pull = grip0 * decay_timescale / motor_timescale;
    let a_of = |t: f64| pull * (1.0 - (-t / decay_timescale).exp());
    let ah = a_of(h);

    // No friction and no gravity: v = M + (v0 - M) e^(-A(h)).
    if kf == 0.0 && accel == 0.0 {
        return motor + (v0 - motor) * (-ah).exp();
    }

    // Otherwise: v(h) = v0 e^(-A(h) - h / Tf) + the integral of (m(t) M + a)
    // e^(-(A(h) - A(t)) - (h - t) / Tf) dt, with m(t) = g0 e^(-t / Td) / Tm,
    // the motor's rate at time t into the step.
    let shortest = motor_timescale.min(decay_timescale).min(if kf > 0.0 {
        friction_timescale
    } else {
        f64::MAX
    });
    let raw_panels = (h / (shortest * PANEL_SHARE_OF_TIMESTEP_SCALE))
        .ceil()
        .max(1.0);
    let panels = raw_panels.min(MAX_PANELS as f64) as i32;
    if raw_panels > MAX_PANELS as f64 {
        drop_bound(
            PHYSICS_VEHICLE_SOLVER_PANELS,
            Kind::Hard,
            u64::try_from(MAX_PANELS).unwrap_or(u64::MAX),
            raw_panels as u64,
            "vehicle-solver",
        );
    }
    let width = h / panels as f64;
    let mut integral = 0.0;
    for p in 0..panels {
        let mid = (p as f64 + 0.5) * width;
        for k in 0..GAUSS_NODES.len() {
            let t = mid + 0.5 * width * GAUSS_NODES[k];
            let rate = grip0 * (-t / decay_timescale).exp() / motor_timescale;
            integral += GAUSS_WEIGHTS[k]
                * 0.5
                * width
                * (rate * motor + accel)
                * (-(ah - a_of(t)) - kf * (h - t)).exp();
        }
    }
    v0 * (-ah - kf * h).exp() + integral
}

/// The velocity on one axis after h seconds of the motor at its whole grip (no
/// decay yet), friction and a constant acceleration a: the solution is v_inf +
/// (v0 - v_inf) e^(-(1 / Tm + 1 / Tf) h) with v_inf = (M / Tm + a) / (1 / Tm + 1
/// / Tf). For the span before a motor's decay starts.
#[must_use]
pub fn step_full_grip(
    v0: f64,
    motor: f64,
    motor_timescale: f64,
    friction_timescale: f64,
    h: f64,
    accel: f64,
) -> f64 {
    if h <= 0.0 {
        return v0;
    }
    let motor_timescale = motor_timescale.max(MIN_TIMESTEP_SCALE);
    let rate = 1.0 / motor_timescale + friction_rate(friction_timescale.max(MIN_TIMESTEP_SCALE));
    let steady = (motor / motor_timescale + accel) / rate;
    steady + (v0 - steady) * (-rate * h).exp()
}

/// The velocity on one axis after a step of friction and a constant
/// acceleration a, no motor: v0 e^(-h / Tf) + a Tf (1 - e^(-h / Tf)), or v0 + a
/// h with no friction on the axis.
#[must_use]
pub fn friction_step(v0: f64, friction_timescale: f64, h: f64, accel: f64) -> f64 {
    let kf = friction_rate(friction_timescale.max(MIN_TIMESTEP_SCALE));
    if kf == 0.0 {
        return v0 + accel * h;
    }
    let decay = (-kf * h).exp();
    v0 * decay + accel * (1.0 - decay) / kf
}

/// A damped spring, as Second Life documents hover and the vertical attractor:
/// a timescale and an efficiency that slides from 0 (bouncy) to 1 (critically
/// damped). For an error e from the rest, e'' = -w^2 e - 2 z w e' with w = 1 /
/// T and z the efficiency. [`step`] is the exact solution over a step.
///
/// The error and its rate of change after h seconds, from e0 and v0.
#[must_use]
pub fn spring_step(e0: f64, v0: f64, timescale: f64, efficiency: f64, h: f64) -> (f64, f64) {
    let w = 1.0 / timescale;
    spring_step_general(e0, v0, w * w, efficiency.clamp(0.0, 1.0) * w, h)
}

/// The general form, e'' = -k e - 2 b e': the error and its rate after h
/// seconds. k = w^2 is the stiffness (0 for no spring, damping alone), b = z w
/// the damping; b above w is over-damped.
#[must_use]
pub fn spring_step_general(e0: f64, v0: f64, k: f64, b: f64, h: f64) -> (f64, f64) {
    let decay = (-b * h).exp();
    let d = b * b - k;

    // Critically damped (d = 0): e = e^(-b t) (e0 + (v0 + b e0) t).
    if d.abs() < 1e-12 * k.max(1e-12) {
        let c = v0 + b * e0;
        return (decay * (e0 + c * h), decay * (v0 - b * c * h));
    }

    if d < 0.0 {
        // Under-damped: e = e^(-b t) (e0 cos(wd t) + (v0 + b e0) / wd sin(wd
        // t)), wd = sqrt(k - b^2).
        let wd = (-d).sqrt();
        let cos = (wd * h).cos();
        let sin = (wd * h).sin();
        (
            decay * (e0 * cos + (v0 + b * e0) / wd * sin),
            decay * (v0 * cos - (k * e0 + b * v0) / wd * sin),
        )
    } else {
        // Over-damped: e = e^(-b t) (e0 cosh(s t) + (v0 + b e0) / s sinh(s t)),
        // s = sqrt(b^2 - k).
        let sd = d.sqrt();
        let cosh = (sd * h).cosh();
        let sinh = (sd * h).sinh();
        (
            decay * (e0 * cosh + (v0 + b * e0) / sd * sinh),
            decay * (v0 * cosh - (k * e0 + b * v0) / sd * sinh),
        )
    }
}

/// The step for a body that moves at the velocity it is given over a step (the
/// engine's x += v h): the velocity to give it so that it ends the step where
/// the spring would, and what the spring's own velocity will be there minus
/// that (to add back to the velocity read at the next step, so the spring
/// carries on from its true state).
#[must_use]
pub fn move_over(e0: f64, v0: f64, timescale: f64, efficiency: f64, h: f64) -> (f64, f64) {
    let w = 1.0 / timescale;
    move_over_general(e0, v0, w * w, efficiency.clamp(0.0, 1.0) * w, h)
}

/// [`move_over`] for the general form ([`spring_step_general`]).
#[must_use]
pub fn move_over_general(e0: f64, v0: f64, k: f64, b: f64, h: f64) -> (f64, f64) {
    let (e, v) = spring_step_general(e0, v0, k, b, h);
    let move_ = (e - e0) / h;
    (move_, v - move_)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A panel count past the cap reports the drop, as the Halcyon clock's does.
    /// Record the report before any other report of this id: the ring keeps the
    /// first hit of an id in full for a minute.
    #[test]
    fn a_panel_count_past_the_cap_is_reported() {
        static GUARD: Mutex<Option<String>> = Mutex::new(None);
        let report = {
            let mut slot = GUARD.lock().unwrap_or_else(|poison| poison.into_inner());
            if slot.is_none() {
                // 1 s over the shortest timescale the solver takes: 2000 panels
                // would fall due. The capped integration still returns a finite
                // velocity.
                let v = step(0.0, 10.0, 0.001, 0.001, 0.0, 1.0, 1.0, 0.0);
                assert!(v.is_finite());
                *slot = Some(ferroan_diag::render());
            }
            slot.clone().expect("the panel report")
        };
        assert!(
            report.contains(
                "limit physics.vehicle-solver-panels hard drop configured=256 observed=2000"
            ),
            "{report}"
        );
        let metrics = ferroan_diag::metrics();
        assert!(
            metrics.contains(
                "ferroan_limit_hits_total{limit=\"physics.vehicle-solver-panels\",action=\"drop\"}"
            ),
            "{metrics}"
        );
    }

    #[test]
    fn grip_is_whole_at_zero_and_gone_at_infinity() {
        assert_eq!(grip(0.0, 2.0), 1.0);
        assert_eq!(grip(f64::INFINITY, 2.0), 0.0);
        // Grip(2, 2) = e^(-2/2): the bits the pinned C# solver gives.
        assert!((grip(2.0, 2.0) - (-1.0f64).exp()).abs() < 1e-15);
        // A negative age reads as zero.
        assert_eq!(grip(-1.0, 2.0), 1.0);
    }

    #[test]
    fn friction_step_decays_and_adds_gravity() {
        // No friction: v0 + a h.
        assert_eq!(
            friction_step(1.0, FRICTION_OFF_TIMESTEP_SCALE, 2.0, 3.0),
            7.0
        );
        // With friction: v0 e^(-h/Tf) + a Tf (1 - e^(-h/Tf)).
        let v = friction_step(0.0, 1.0, 1.0, -9.8);
        let expected = -9.8 * (1.0 - (-1.0f64).exp());
        assert!((v - expected).abs() < 1e-12);
    }

    #[test]
    fn motor_step_tracks_the_grip_decay_to_the_steady_speed() {
        // A long decay over a ten second step: the grip falls to e^(-h / Td)
        // across the step, so the velocity settles just under the full grip
        // steady speed (M / Tm + a) / (1 / Tm + 1 / Tf) = 5. The bits are what
        // the pinned C# solver gives for the step (VehicleMotorSolver.Step at
        // 41f18f98, probed on linux-x64); the closed form the controller uses
        // for the span before a motor's decay starts settles at that steady
        // speed to within e^(-20).
        let v = step(0.0, 10.0, 1.0, 1000.0, 0.0, 1.0, 10.0, 0.0);
        assert_eq!(v.to_bits(), 0x4013_E7AF_AE02_DFC1);
        let full = step_full_grip(0.0, 10.0, 1.0, 1.0, 10.0, 0.0);
        assert_eq!(full.to_bits(), 0x4013_FFFF_FF4E_F2C1);
        // No motor at all: friction alone.
        let v = step(5.0, 0.0, 1.0, 1.0, f64::INFINITY, 2.0, 1.0, 0.0);
        assert!((v - 5.0 * (-0.5f64).exp()).abs() < 1e-12);
    }

    #[test]
    fn spring_step_is_the_exact_damped_solution() {
        // Critically damped (efficiency 1): e = e^(-t/T) (e0 + (v0 + e0/T) t).
        let t = 2.0;
        let (e1, v1) = spring_step(1.0, 0.0, t, 1.0, 1.0);
        let expected = (-1.0 / t).exp() * (1.0 + (1.0 / t) * 1.0);
        assert!((e1 - expected).abs() < 1e-12);
        // Move over a step: the move is the spring's own, and the carry is what
        // the spring's velocity ended at minus that move.
        let (move_, carry) = move_over(1.0, 0.0, t, 1.0, 1.0);
        assert!((move_ - (e1 - 1.0)).abs() < 1e-12);
        assert!((carry - (v1 - move_)).abs() < 1e-12);
    }
}
