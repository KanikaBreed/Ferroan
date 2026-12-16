// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright
//     notice, this list of conditions and the following disclaimer in the
//     documentation and/or other materials provided with the distribution.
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
// Cite LSLSystemAPI.cs 1-7 and 9-37. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// The full OpenSimulator terms are in licenses/OpenSimulator-BSD-3-Clause.txt.
//
// /*
//  * Copyright (c) 2006-2016, openmetaverse.co
//  * Copyright (c) Contributors, http://opensimulator.org/
//  * See CONTRIBUTORS.TXT for a full list of copyright holders.
//  * All rights reserved.
//  *
//  * - Redistribution and use in source and binary forms, with or without
//  *   modification, are permitted provided that the following conditions are met:
//  *
//  * - Redistributions of source code must retain the above copyright notice, this
//  *   list of conditions and the following disclaimer.
//  * - Neither the name of the openmetaverse.co nor the names
//  *   of its contributors may be used to endorse or promote products derived from
//  *   this software without specific prior written permission.
//  *
//  * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
//  * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//  * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
//  * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
//  * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
//  * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
//  * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
//  * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
//  * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
//  * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
//  * POSSIBILITY OF SUCH DAMAGE.
//  */
//
// The full openmetaverse.co terms are in licenses/OpenMetaverse-BSD-3-Clause.txt.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 11204-11208 (llTargetOmega),
//     11218-11226 (PrimTargetOmega), 11266-11300 (llLookAt)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs 634-637
//     (GroupRotation), 931-934 (AbsolutePosition)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs 1076-1121
//     (UpdateAngularVelocity, ApplyAngularVelocity, AngularVelocity),
//     5188-5199 (UpdateRotation)
//   OpenMetaverse.Types/Quaternion.cs 264-299 (Normalize), 901-943
//     (CreateFromRotationMatrix)
//   OpenMetaverse.Types/Vector3.cs 208-223 (LengthSquared), 708-715 (Cross),
//     816-845 (Normalize), 1557-1582 (operator*(Vector3, Quaternion))
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The look-at and spin arithmetic of P4.G8.4 (Q467).
//!
//! [`levelled_rotation`] is the pin's `llLookAt` body (`LSLSystemAPI.cs`
//! 11266-11300 at Pin10): the levelling rotation that points the object's up
//! axis at a target while keeping its left axis level, with the kept-left
//! branch for a target straight above or below. [`target_omega`] is the spin
//! `PrimTargetOmega` (11218-11226) hands to `UpdateAngularVelocity`, and
//! [`is_nan_or_infinity`] is the `Util.IsNanOrInfinity` guard the
//! `AngularVelocity` setter (`SceneObjectPart.cs` 1108-1120) runs before it
//! stores.
//!
//! Every formula here is the pin's library arithmetic to the bit, and the
//! library's own paths differ by host: on an SSE4.1 host `Vector3.Normalize`
//! and `Quaternion.Normalize` take the SIMD path (a dot product, then a
//! divide per component; a vector below the guard normalizes to zero and a
//! quaternion to the identity), while a scalar host multiplies by a
//! reciprocal instead, which rounds differently. The recordings this row
//! generates come from the pin's harness on an SSE4.1 host, so the port
//! writes the SSE shapes explicitly — the pairwise dot-product sum, the
//! divide, the guards — and computes the same bits on every host. The dot
//! sums are not interchangeable: the quaternion's four squares pair up,
//! `((x*x + y*y) + (z*z + w*w))`, while the vector's three add
//! left-to-right; a probe run against the library (`UtopiaSkye.OpenMetaverse.
//! Types` 1.2.9, the package build of `libopenmetaverse` at the revision
//! above) fixed both shapes bit for bit — the pairwise sum against ten
//! random quaternions the left-to-right sum misses by an ulp, and the
//! divide against twenty random vectors the reciprocal misses by an ulp.
//! The probe is committed as `tools/lookat-oracle`: it runs the library's own
//! `Vector3.Normalize`, `Quaternion.Normalize` and the `llLookAt` chain over
//! the case list below and prints the bits, and a pin move re-derives every
//! constant with `dotnet run --project tools/lookat-oracle` (its README names
//! the regeneration discipline). The unit tests below carry the probe's bit
//! patterns.
//!
//! The physical-actor omega branch (`PrimTargetOmega` 11222: `axis *
//! (spinrate * gain)` when the part's actor is physical) has no Ferroan
//! counterpart this turn: no scene-prim rotational-velocity seam exists
//! yet, and the harness the recording comes from can never reach the branch
//! (its physics actors answer `IsPhysical` false). [docs/found/Q467.md]
//! records the gap.

/// The pin's `Vector3.Normalize` (`Vector3.cs` 816-845), SSE4.1 path: the
/// three squares summed left-to-right — the hardware dot product's pairwise
/// sum over three products, which is the same order — guarded above `1e-6`,
/// then each component divided by the square root. A vector at or below the
/// guard answers the zero vector, as both paths do.
pub(crate) fn normalize_vec3(v: [f32; 3]) -> [f32; 3] {
    let d = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if d > 1e-6 {
        let s = d.sqrt();
        [v[0] / s, v[1] / s, v[2] / s]
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// The pin's `Quaternion.Normalize` instance method (`Quaternion.cs`
/// 264-299), SSE4.1 path: the four squares in the hardware dot product's
/// pairwise order, guarded above `1e-6`, then each component divided by the
/// square root. A quaternion at or below the guard answers the identity, as
/// both paths do.
pub(crate) fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let d = (q[0] * q[0] + q[1] * q[1]) + (q[2] * q[2] + q[3] * q[3]);
    if d > 1e-6 {
        let s = d.sqrt();
        [q[0] / s, q[1] / s, q[2] / s, q[3] / s]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// `Vector3.Cross` (`Vector3.cs` 708-715), in the source's term order.
fn cross_v3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - b[1] * a[2],
        a[2] * b[0] - b[2] * a[0],
        a[0] * b[1] - b[0] * a[1],
    ]
}

/// `Vector3.LengthSquared` (`Vector3.cs` 208-223) as the pin's comparisons
/// read it: the three squares summed left-to-right. Only the comparisons
/// (`< 0.0001f` at 11276, `< 1e-8f` at 11282 and 11287) read it, and every
/// probed value agrees with the library's bit for bit.
fn len2(v: [f32; 3]) -> f32 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

/// `Quaternion.CreateFromRotationMatrix` (`Quaternion.cs` 901-943) for the
/// rotation matrix the pin builds at 11292-11296: the rows are the forward,
/// left and up axes, and the fourth row and column are the identity's. The
/// trace test, the square-root arguments' association and the two scalings
/// (`0.5f / num` and `num * 0.5f`) are the source's own.
fn quad_from_rows(fwd: [f32; 3], left: [f32; 3], up: [f32; 3]) -> [f32; 4] {
    let m11 = fwd[0];
    let m12 = fwd[1];
    let m13 = fwd[2];
    let m21 = left[0];
    let m22 = left[1];
    let m23 = left[2];
    let m31 = up[0];
    let m32 = up[1];
    let m33 = up[2];
    let trace = m11 + m22 + m33;
    if trace >= 0.0 {
        let s = (1.0 + trace).sqrt();
        let n2 = 0.5 / s;
        [
            (m23 - m32) * n2,
            (m31 - m13) * n2,
            (m12 - m21) * n2,
            s * 0.5,
        ]
    } else if m11 >= m22 && m11 >= m33 {
        let s = (1.0 + m11 - m22 - m33).sqrt();
        let n2 = 0.5 / s;
        [
            0.5 * s,
            (m12 + m21) * n2,
            (m13 + m31) * n2,
            (m23 - m32) * n2,
        ]
    } else if m22 > m33 {
        let s = (1.0 - m11 + m22 - m33).sqrt();
        let n2 = 0.5 / s;
        [
            (m21 + m12) * n2,
            0.5 * s,
            (m32 + m23) * n2,
            (m31 - m13) * n2,
        ]
    } else {
        let s = (1.0 - m11 - m22 + m33).sqrt();
        let n2 = 0.5 / s;
        [
            (m31 + m13) * n2,
            (m32 + m23) * n2,
            0.5 * s,
            (m12 - m21) * n2,
        ]
    }
}

/// The pin's `llLookAt` body (`LSLSystemAPI.cs` 11266-11300): `from` is the
/// group's absolute position (the root's `GroupPosition`, `SceneObjectGroup.cs`
/// 931-934) and `current` the group rotation the `GroupRotation` getter
/// answers (634-637, the root part's stored rotation), `target` the script's
/// point. `None` is the zero-distance refusal (11276-11277): a target whose
/// squared distance from `from` is below `0.0001` leaves the prim alone.
/// `Some` is the quaternion `llLookAt` hands to `llRotLookAt` — normalized
/// once here (11297), and normalized again by the rotation write's setter
/// (`SceneObjectPart.cs` 1014-1015), which is why the probed east cases land
/// an ulp above the raw matrix quaternion.
pub(crate) fn levelled_rotation(
    from: [f32; 3],
    current: [f32; 4],
    target: [f32; 3],
) -> Option<[f32; 4]> {
    let to_target = [
        target[0] - from[0],
        target[1] - from[1],
        target[2] - from[2],
    ];
    if len2(to_target) < 0.0001 {
        return None;
    }
    let up = normalize_vec3(to_target);
    let mut left = cross_v3([0.0, 0.0, 1.0], up);
    if len2(left) < 1e-8 {
        // Straight above or below: the cross degenerates, and the pin keeps
        // the current left axis made horizontal (11282-11289), flipping it
        // when the target is below so the kept left axis still points the
        // way the object's left does.
        let kept = crate::object_change::vec_mul_quat([0.0, 1.0, 0.0], current);
        left = [kept[0], kept[1], 0.0];
        if len2(left) < 1e-8 {
            left = [0.0, 1.0, 0.0];
        }
        if up[2] < 0.0 {
            left = [-left[0], -left[1], -left[2]];
        }
    }
    let left = normalize_vec3(left);
    let fwd = cross_v3(left, up);
    let raw = quad_from_rows(fwd, left, up);
    Some(normalize_quat(raw))
}

/// The spin `PrimTargetOmega` (`LSLSystemAPI.cs` 11218-11226) computes for
/// the non-physical actor — the branch every harness recording takes, and
/// the only one Ferroan reaches this turn: a gain of zero stops the spin
/// (`gain == 0f` answers for a negative zero too, as in C#), and otherwise
/// the omega is the axis times the spin rate, the axis not normalized (the
/// pin's own doc at 11210-11217 says so, quoting the SL wiki). The physical
/// branch (`axis * (spinrate * gain)`) waits for the physics seam
/// [docs/found/Q467.md] records.
pub(crate) fn target_omega(axis: [f32; 3], spinrate: f32, gain: f32) -> [f32; 3] {
    if gain == 0.0 {
        return [0.0, 0.0, 0.0];
    }
    [axis[0] * spinrate, axis[1] * spinrate, axis[2] * spinrate]
}

/// `Util.IsNanOrInfinity` (`Util.cs` 673 at Pin10): any component NaN or
/// infinite. The `AngularVelocity` setter (`SceneObjectPart.cs` 1110-1113)
/// stores the zero vector for such a value.
pub(crate) fn is_nan_or_infinity(v: [f32; 3]) -> bool {
    v.iter()
        .any(|component| component.is_nan() || component.is_infinite())
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: [f32; 3] = [12.5, 40.0, 23.0];
    const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

    // The probe's quaternions, as the library built them: a quarter turn
    // about z, 0.3 radians about x and 0.5 about y — and the quarter turn
    // about x the kept-left fallback's cases turn on, the rotation that puts
    // `UnitY` on Z so the kept left axis goes vertical (the probe's
    // `build-x90` line, `CreateRotationX(pi/2)`).
    const Z90: [f32; 4] = [
        0.0,
        0.0,
        f32::from_bits(0x3F35_04F3),
        f32::from_bits(0x3F35_04F3),
    ];
    const X03: [f32; 4] = [
        f32::from_bits(0x3E19_0650),
        0.0,
        0.0,
        f32::from_bits(0x3F7D_201A),
    ];
    const Y05: [f32; 4] = [
        0.0,
        f32::from_bits(0x3E7D_5777),
        0.0,
        f32::from_bits(0x3F78_0AA5),
    ];
    const X90: [f32; 4] = [
        f32::from_bits(0x3F35_04F3),
        0.0,
        0.0,
        f32::from_bits(0x3F35_04F3),
    ];

    fn q(x: u32, y: u32, z: u32, w: u32) -> [f32; 4] {
        [
            f32::from_bits(x),
            f32::from_bits(y),
            f32::from_bits(z),
            f32::from_bits(w),
        ]
    }

    /// One probe case: the built rotation, the target and the library's
    /// answer bits - the tuple the case list carries.
    type LookAtCase = ([f32; 4], [f32; 3], Option<[f32; 4]>);

    /// One `quad_from_rows` case: the three rows and the library's answer
    /// bits - the tuple the branch tests' tie list carries.
    type QuadCase = ([f32; 3], [f32; 3], [f32; 3], [u32; 4]);

    /// Every case `tools/lookat-oracle` ran through the library's own
    /// `llLookAt` chain, with the library's result bits — the probe's chain
    /// table, case for case, in its order. The east cases carry the normalize
    /// shift (the raw matrix quaternion ends `...04F3`, the stored one
    /// `...04F4`); `turned90Z-down` carries the asymmetric pair the pairwise
    /// quaternion sum produces; the up and down cases carry the kept-left
    /// branch's signed zeros; the closing `x90` pair carries the kept-left
    /// fallback's own branch (the quarter turn about x puts `UnitY` on Z, the
    /// kept left axis goes vertical and `[0, 1, 0]` answers).
    #[test]
    fn levelled_rotation_matches_the_library_bits() {
        let cases: &[LookAtCase] = &[
            (
                IDENTITY,
                [17.5, 40.0, 23.0],
                Some(q(0, 0x3F35_04F4, 0, 0x3F35_04F4)),
            ),
            (
                IDENTITY,
                [7.5, 40.0, 23.0],
                Some(q(0x3F35_04F4, 0, 0xBF35_04F4, 0)),
            ),
            (
                IDENTITY,
                [12.5, 45.0, 23.0],
                Some(q(0xBF00_0000, 0x3F00_0000, 0x3F00_0000, 0x3F00_0000)),
            ),
            (
                IDENTITY,
                [12.5, 35.0, 23.0],
                Some(q(0x3F00_0000, 0x3F00_0000, 0xBF00_0000, 0x3F00_0000)),
            ),
            (IDENTITY, [12.5, 40.0, 28.0], Some(IDENTITY)),
            (
                IDENTITY,
                [12.5, 40.0, 18.0],
                Some(q(0x3F80_0000, 0x8000_0000, 0, 0x8000_0000)),
            ),
            (
                IDENTITY,
                [13.5, 40.0, 24.0],
                Some(q(0, 0x3EC3_EF15, 0, 0x3F6C_835F)),
            ),
            (
                IDENTITY,
                [13.5, 40.0, 22.0],
                Some(q(0, 0x3F6C_835F, 0, 0x3EC3_EF15)),
            ),
            (
                IDENTITY,
                [15.5, 43.0, 23.0],
                Some(q(0xBE8A_8BD4, 0x3F27_3D75, 0x3E8A_8BD4, 0x3F27_3D75)),
            ),
            (
                Z90,
                [17.5, 40.0, 23.0],
                Some(q(0, 0x3F35_04F4, 0, 0x3F35_04F4)),
            ),
            (
                Z90,
                [12.5, 45.0, 23.0],
                Some(q(0xBF00_0000, 0x3F00_0000, 0x3F00_0000, 0x3F00_0000)),
            ),
            (
                Z90,
                [12.5, 40.0, 28.0],
                Some(q(0, 0, 0x3F35_04F4, 0x3F35_04F4)),
            ),
            (
                Z90,
                [12.5, 40.0, 18.0],
                Some(q(0x3F35_04F4, 0x3F35_04F2, 0, 0x8000_0000)),
            ),
            (X03, [12.5, 40.0, 28.0], Some(IDENTITY)),
            (
                X03,
                [12.5, 40.0, 18.0],
                Some(q(0x3F80_0000, 0x8000_0000, 0, 0x8000_0000)),
            ),
            (
                Y05,
                [17.5, 40.0, 23.0],
                Some(q(0, 0x3F35_04F4, 0, 0x3F35_04F4)),
            ),
            (
                Z90,
                [13.5, 41.0, 23.0],
                Some(q(0xBE8A_8BD4, 0x3F27_3D75, 0x3E8A_8BD4, 0x3F27_3D75)),
            ),
            (IDENTITY, AT, None),
            (IDENTITY, [12.509, 40.0, 23.0], None),
            (
                IDENTITY,
                [12.511, 40.0, 23.0],
                Some(q(0, 0x3F35_04F4, 0, 0x3F35_04F4)),
            ),
            (
                IDENTITY,
                [1012.5, 40.0, 23.0],
                Some(q(0, 0x3F35_04F4, 0, 0x3F35_04F4)),
            ),
            (IDENTITY, [1e20 + 12.5, 40.0, 23.0], Some(IDENTITY)),
            (
                IDENTITY,
                [12.5101, 40.0, 23.0],
                Some(q(0, 0x3F35_04F4, 0, 0x3F35_04F4)),
            ),
            // The kept-left fallback's own branch: the quarter turn about x
            // puts `UnitY` on Z, the kept left axis goes vertical, and the
            // `[0, 1, 0]` fallback answers — up unflipped to the identity,
            // down flipped to the half turn the downward pair records. The
            // recording carries no part built at that rotation (the phantom
            // section's quarter turn is about z), so these two are the only
            // cases that reach the fallback line; without them the branch
            // ships untested. The down case is the discriminating one: a port
            // that skipped the fallback normalizes the zero left axis to the
            // guard's zero and answers the quarter turn about x instead.
            (X90, [12.5, 40.0, 28.0], Some(IDENTITY)),
            (
                X90,
                [12.5, 40.0, 18.0],
                Some(q(0x3F80_0000, 0x8000_0000, 0, 0x8000_0000)),
            ),
        ];
        for (current, target, want) in cases {
            let got = levelled_rotation(AT, *current, *target);
            match want {
                Some(want) => {
                    let got =
                        got.unwrap_or_else(|| panic!("a computed target refused: {target:?}"));
                    for (g, w) in got.iter().zip(*want) {
                        assert_eq!(
                            g.to_bits(),
                            w.to_bits(),
                            "levelled_rotation({target:?}) bits differ"
                        );
                    }
                }
                None => assert!(got.is_none(), "zero-distance target computed: {target:?}"),
            }
        }
    }

    /// `quad_from_rows`'s three branch tests at their ties — the probe's
    /// `matrix-tie-*` family, each frame the library's own answer. The three
    /// are proper rotations (orthonormal signed-basis rows, determinant one),
    /// so `llLookAt` can build each, and each carries the one equality its
    /// branch test turns on: a trace of exactly zero (`Quaternion.cs` 905's
    /// `num >= 0f`), `m11 == m22` above `m33` (915's two `>=`), and
    /// `m22 == m33` past the strict `>` at 925. No other case the probe runs
    /// reaches a tie, so without these three the tests are proved only where
    /// the comparisons never touch an equality — and a port that wrote any of
    /// them differently answers the neighbours below instead: `(0.5, 0.5,
    /// 0.5, -0.5)` on a strict trace, `(-0.7071, 0.7071, 0, 0)` on a strict
    /// `m11 > m22` and `(0, 0.7071, -0.7071, 0)` on a `>=` at the third test.
    #[test]
    fn quad_from_rows_takes_the_pins_branch_tests_at_ties() {
        // The rows the pin builds the matrix from (forward, left, up) and the
        // library's answer bits, x y z w.
        let cases: &[QuadCase] = &[
            (
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0xBF00_0000, 0xBF00_0000, 0xBF00_0000, 0x3F00_0000],
            ),
            (
                [0.0, -1.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0],
                [0x3F35_04F3, 0xBF35_04F3, 0x0000_0000, 0x0000_0000],
            ),
            (
                [-1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0],
                [0.0, -1.0, 0.0],
                [0x0000_0000, 0xBF35_04F3, 0x3F35_04F3, 0x0000_0000],
            ),
        ];
        for (fwd, left, up, want) in cases {
            let got = quad_from_rows(*fwd, *left, *up);
            for (g, w) in got.iter().zip(*want) {
                assert_eq!(
                    g.to_bits(),
                    w,
                    "quad_from_rows({fwd:?}, {left:?}, {up:?}) bits differ"
                );
            }
        }
    }

    /// `normalize_vec3` against the probe's library bits — `tools/lookat-oracle`'s
    /// `nvec` family: one random vector and the guard's edges. The random
    /// vector is the one that separates the divide from the reciprocal
    /// multiply.
    #[test]
    fn normalize_vec3_matches_the_library_bits() {
        let v = [
            f32::from_bits(0x42AB_6644),
            f32::from_bits(0x41F5_C890),
            f32::from_bits(0xC28D_633A),
        ];
        let want = [
            f32::from_bits(0x3F3E_5640),
            f32::from_bits(0x3E88_783D),
            f32::from_bits(0xBF1D_0256),
        ];
        let got = normalize_vec3(v);
        for (g, w) in got.iter().zip(want) {
            assert_eq!(
                g.to_bits(),
                w.to_bits(),
                "normalize_vec3 random bits differ"
            );
        }
        assert_eq!(normalize_vec3([1e-20, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        assert_eq!(normalize_vec3([1e20, 1e20, 0.0]), [0.0, 0.0, 0.0]);
        assert_eq!(normalize_vec3([1e30, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        assert_eq!(
            normalize_vec3([f32::from_bits(0x3C25_7A78), 0.0, 0.0]),
            [1.0, 0.0, 0.0]
        );
        assert_eq!(
            normalize_vec3([f32::from_bits(0xBC25_7A78), 0.0, 0.0]),
            [-1.0, 0.0, 0.0]
        );
        // The guard's own edge: (1e-3)^2 sits above 1e-6, so this normalizes.
        assert_eq!(
            normalize_vec3([f32::from_bits(0x3A83_126F), 0.0, 0.0]),
            [1.0, 0.0, 0.0]
        );
        assert_eq!(normalize_vec3([1e-4, 1e-4, 0.0]), [0.0, 0.0, 0.0]);
    }

    /// `normalize_quat` against the probe's library bits —
    /// `tools/lookat-oracle`'s `nquat` family. The first case is the one the
    /// left-to-right sum misses (it answers `0xBF0E_4811` where the library
    /// and the pairwise sum answer `0xBF0E_4812`), and the second is the one
    /// the reciprocal multiply misses.
    #[test]
    fn normalize_quat_matches_the_library_bits() {
        let cases: &[([u32; 4], [u32; 4])] = &[
            (
                [0x3FE0_32D3, 0x3FE7_074A, 0xBF97_471C, 0xBE32_4A3D],
                [0x3F21_0A64, 0x3F25_F24D, 0xBED9_52F2, 0xBD80_1092],
            ),
            (
                [0xBFD0_7C94, 0x3FB6_02C1, 0xBFF2_F7DD, 0xBF0E_A3C7],
                [0xBF0E_4812, 0x3EF8_6D19, 0xBF25_D03E, 0xBE42_B052],
            ),
            (
                [0x3F76_7E59, 0xBFF8_C24A, 0xBF12_E63D, 0xBF87_45F6],
                [0x3EC6_C9EA, 0xBF48_9D9E, 0xBE6C_F053, 0xBEDA_2FCA],
            ),
        ];
        for (in_bits, out_bits) in cases {
            let got = normalize_quat(q(in_bits[0], in_bits[1], in_bits[2], in_bits[3]));
            let want = q(out_bits[0], out_bits[1], out_bits[2], out_bits[3]);
            for (g, w) in got.iter().zip(want) {
                assert_eq!(g.to_bits(), w.to_bits(), "normalize_quat bits differ");
            }
        }
        assert_eq!(normalize_quat([1e-4, 0.0, 0.0, 0.0]), IDENTITY);
        assert_eq!(normalize_quat([0.0, 0.0, 0.0, 0.0]), IDENTITY);
    }

    /// `target_omega`: the gain of zero stops the spin, a negative zero is
    /// zero to the `==`, and otherwise the gain does not enter — the axis is
    /// not normalized and the spin rate scales it as it lies.
    #[test]
    fn target_omega_takes_the_else_branch_shapes() {
        assert_eq!(target_omega([1.0, 0.0, 0.0], 2.0, 0.0), [0.0, 0.0, 0.0]);
        assert_eq!(target_omega([1.0, 0.0, 0.0], 2.0, -0.0), [0.0, 0.0, 0.0]);
        assert_eq!(target_omega([1.0, 0.0, 0.0], 0.0, 5.0), [0.0, 0.0, 0.0]);
        assert_eq!(target_omega([1.0, 0.0, 0.0], 2.0, 3.0), [2.0, 0.0, 0.0]);
        assert_eq!(target_omega([0.0, 2.0, 0.0], 0.5, 7.0), [0.0, 1.0, 0.0]);
        assert_eq!(target_omega([0.0, 0.0, 1.0], -2.0, 1.0), [0.0, 0.0, -2.0]);
    }

    #[test]
    fn is_nan_or_infinity_catches_every_bad_component() {
        assert!(is_nan_or_infinity([f32::NAN, 0.0, 0.0]));
        assert!(is_nan_or_infinity([0.0, f32::INFINITY, 0.0]));
        assert!(is_nan_or_infinity([0.0, 0.0, f32::NEG_INFINITY]));
        assert!(!is_nan_or_infinity([0.0, 0.0, 0.0]));
        assert!(!is_nan_or_infinity([1.0, -2.5, 3.0]));
    }
}
