// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   OpenMetaverse.Types/Vector3.cs
//   OpenMetaverse.Types/Quaternion.cs
//   OpenMetaverse.Types/Utils.cs
//   OpenMetaverse.Types @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! The OpenMetaverse vector and quaternion operations the vehicle controller
//! uses, in the order they run there.
//!
//! The C# runs its SSE4.1 paths on linux-x64, so each operation here keeps the
//! order the hardware takes: the vector dot adds left to right
//! (`(X*X + Y*Y) + Z*Z`), the quaternion dot pairs (`(X*X + Y*Y) + (Z*Z + W*W)`),
//! `Normalize` divides each component by the square root rather than multiplying
//! by a reciprocal, `Vector3 / float` multiplies by `1f / divider`, and the
//! quaternion product takes its identity fast path before the full form. The
//! vector-by-quaternion rotation is OpenMetaverse's expanded form, term for
//! term. A vector or quaternion is `[f32; 3]` / `[f32; 4]` (x, y, z, w).

pub type Vec3 = [f32; 3];
pub type Quat = [f32; 4];

pub const ZERO: Vec3 = [0.0; 3];
pub const UNIT_X: Vec3 = [1.0, 0.0, 0.0];
pub const UNIT_Y: Vec3 = [0.0, 1.0, 0.0];
pub const UNIT_Z: Vec3 = [0.0, 0.0, 1.0];
pub const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn neg(a: Vec3) -> Vec3 {
    [-a[0], -a[1], -a[2]]
}

pub fn mul(a: Vec3, scale: f32) -> Vec3 {
    [a[0] * scale, a[1] * scale, a[2] * scale]
}

/// `Vector3 / float`: OpenMetaverse multiplies by `1f / divider`.
pub fn div_scalar(a: Vec3, divider: f32) -> Vec3 {
    let factor = 1.0 / divider;
    mul(a, factor)
}

/// `Vector3.Dot`: `(x*x) + (y*y) + (z*z)`, left to right.
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    (a[0] * b[0]) + (a[1] * b[1]) + (a[2] * b[2])
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - b[1] * a[2],
        a[2] * b[0] - b[2] * a[0],
        a[0] * b[1] - b[0] * a[1],
    ]
}

/// `Vector3.LengthSquared`, the SSE path's order: `(X*X + Y*Y) + Z*Z`.
pub fn len_squared(a: Vec3) -> f32 {
    let xx = a[0] * a[0];
    let yy = a[1] * a[1];
    let zz = a[2] * a[2];
    (xx + yy) + zz
}

/// `Vector3.Length`: the square root of [`len_squared`].
pub fn len(a: Vec3) -> f32 {
    len_squared(a).sqrt()
}

/// `Vector3.Normalize` on the SSE path: a dot product over `1e-6`, then each
/// component divided by the square root. A shorter vector becomes zero.
pub fn normalize(a: Vec3) -> Vec3 {
    let factor = len_squared(a);
    if factor > 1e-6 {
        let root = factor.sqrt();
        [a[0] / root, a[1] / root, a[2] / root]
    } else {
        ZERO
    }
}

/// `Vector3 * Quaternion`, OpenMetaverse's expanded form.
pub fn mul_quat(v: Vec3, q: Quat) -> Vec3 {
    let x2 = q[0] + q[0];
    let y2 = q[1] + q[1];
    let z2 = q[2] + q[2];

    let wx2 = q[3] * x2;
    let wy2 = q[3] * y2;
    let wz2 = q[3] * z2;
    let xx2 = q[0] * x2;
    let xy2 = q[0] * y2;
    let xz2 = q[0] * z2;
    let yy2 = q[1] * y2;
    let yz2 = q[1] * z2;
    let zz2 = q[2] * z2;

    [
        v[0] * (1.0 - yy2 - zz2) + v[1] * (xy2 - wz2) + v[2] * (xz2 + wy2),
        v[0] * (xy2 + wz2) + v[1] * (1.0 - xx2 - zz2) + v[2] * (yz2 - wx2),
        v[0] * (xz2 - wy2) + v[1] * (yz2 + wx2) + v[2] * (1.0 - xx2 - yy2),
    ]
}

/// `Quaternion.LengthSquared`, the SSE path's order: `(X*X + Y*Y) + (Z*Z + W*W)`.
pub fn quat_len_squared(q: Quat) -> f32 {
    let xx = q[0] * q[0];
    let yy = q[1] * q[1];
    let zz = q[2] * q[2];
    let ww = q[3] * q[3];
    (xx + yy) + (zz + ww)
}

/// `Quaternion * Quaternion`: the identity fast path first (a `W` within
/// `1e-6` of one returns the other unchanged), then the full product.
pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    if a[3].abs() > (1.0 - 1e-6) {
        return b;
    }
    if b[3].abs() > (1.0 - 1e-6) {
        return a;
    }
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] + a[1] * b[3] + a[2] * b[0] - a[0] * b[2],
        a[3] * b[2] + a[2] * b[3] + a[0] * b[1] - a[1] * b[0],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// `Quaternion.Inverse`: the identity below a squared length of `1e-6`, else
/// each component times `-1 / normsq` and the `W` negated. An identity reads
/// back as `(-0, -0, -0, 1)`.
pub fn quat_inverse(q: Quat) -> Quat {
    let normsq = quat_len_squared(q);
    if normsq < 1e-6 {
        return IDENTITY;
    }
    let oonorm = -1.0 / normsq;
    [q[0] * oonorm, q[1] * oonorm, q[2] * oonorm, -q[3] * oonorm]
}

/// `Quaternion.Normalize` on the SSE path: the squared length over `1e-6`,
/// then each component divided by the square root. A shorter quaternion becomes
/// the identity.
pub fn quat_normalize(q: Quat) -> Quat {
    let mag = quat_len_squared(q);
    if mag > 1e-6 {
        let root = mag.sqrt();
        [q[0] / root, q[1] / root, q[2] / root, q[3] / root]
    } else {
        IDENTITY
    }
}

/// `Math.Sign` for a float: `-1`, `1`, or `0`. A negative zero reads as zero.
pub fn sign(value: f32) -> i32 {
    if value < 0.0 {
        -1
    } else if value > 0.0 {
        1
    } else {
        0
    }
}

/// `Math.Max` for a double, as the pinned runtime gives it on linux-x64: a NaN
/// operand passes through with its payload and sign; a max of two zeros is the
/// positive zero unless both operands are negative zeros; otherwise the larger.
/// The Rust standard library's `max` returns the other operand for a NaN and
/// gave `-0` for `Max(+0, -0)` on the probe host, which is why the call sites
/// go through here.
pub fn dotnet_max(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if a == 0.0 && b == 0.0 {
        return if a.is_sign_negative() && b.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    a.max(b)
}

/// `Math.Max` for a float, as [`dotnet_max`].
pub fn dotnet_max_f(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if a == 0.0 && b == 0.0 {
        return if a.is_sign_negative() && b.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    a.max(b)
}

/// `Math.Min` for a float, as [`dotnet_max`]: a min of two zeros takes the
/// negative zero when either operand carries the negative sign.
pub fn dotnet_min_f(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if a == 0.0 && b == 0.0 {
        return if a.is_sign_negative() || b.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    a.min(b)
}

/// `Utils.Clamp`: `(value < max) ? (value > min ? value : min) : max`.
pub fn clamp(value: f32, min: f32, max: f32) -> f32 {
    if value < max {
        if value > min { value } else { min }
    } else {
        max
    }
}

/// `Math.Clamp` for a double: the bounds with the value between them.
pub fn math_clamp(value: f64, min: f64, max: f64) -> f64 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// `Math.Clamp` for a float.
pub fn math_clamp_f(value: f32, min: f32, max: f32) -> f32 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The bits below are the results the pinned OpenMetaverse runs on
    // linux-x64 (the oracle host), taken with the SSE4.1 paths it takes there.

    #[test]
    fn vector_lengths_keep_the_sse_order() {
        // (1, 1, 1): the left-to-right sum of 1 + 1 + 1.
        assert_eq!(len_squared([1.0, 1.0, 1.0]).to_bits(), (3.0f32).to_bits());
        // The pairing would differ on (4096, 1, 1) only through a reassociation
        // the vector dot does not take.
        assert_eq!(len([4096.0, 1.0, 1.0]).to_bits(), 4096.0f32.to_bits());
    }

    #[test]
    fn quaternion_lengths_pair_the_squares() {
        // X=4096 Y=1 Z=1 W=1: the pairing (2^24 + 1) + (1 + 1) is one ulp above
        // the left-to-right sum, and that is what the pinned run gives.
        let q = [4096.0, 1.0, 1.0, 1.0];
        let paired = ((4096.0f32 * 4096.0 + 1.0) + (1.0 + 1.0)).to_bits();
        let left_to_right = (((4096.0f32 * 4096.0 + 1.0) + 1.0) + 1.0).to_bits();
        assert_ne!(paired, left_to_right);
        assert_eq!(quat_len_squared(q).to_bits(), paired);
    }

    #[test]
    fn identity_reads_back_with_negative_zeros() {
        let inv = quat_inverse(IDENTITY);
        assert_eq!(inv[0].to_bits(), (-0.0f32).to_bits());
        assert_eq!(inv[3].to_bits(), 1.0f32.to_bits());
    }

    #[test]
    fn quaternion_product_takes_the_fast_path() {
        // A W of 1 - 1e-7 is within the fast path's reach: the product is the
        // other quaternion unchanged, not the full product's rounded form.
        let near = [0.0f32, 0.0, 0.0, 1.0 - 1e-7];
        let other = [0.1f32, 0.2, 0.3, 0.9];
        assert_eq!(quat_mul(near, other), other);
        assert_eq!(quat_mul(other, near), other);
        // Two 5 degree turns about x: the full product, the bits the pinned
        // OpenMetaverse gives (Quaternion.cs @ a3596616, probed on linux-x64).
        let turn = [0.0436194f32, 0.0, 0.0, 0.999048];
        let twice = quat_mul(turn, turn);
        assert_eq!(
            [
                twice[0].to_bits(),
                twice[1].to_bits(),
                twice[2].to_bits(),
                twice[3].to_bits()
            ],
            [0x3DB27EB7, 0x00000000, 0x00000000, 0x3F7F0696]
        );
    }

    #[test]
    fn division_multiplies_by_the_reciprocal() {
        let scaled = div_scalar([10.0, 20.0, 30.0], 3.0);
        assert_eq!(scaled[0].to_bits(), (10.0f32 * (1.0f32 / 3.0)).to_bits());
        assert_ne!(scaled[0].to_bits(), (10.0f32 / 3.0).to_bits());
    }

    #[test]
    fn normalize_divides_and_gives_up_below_the_threshold() {
        let n = normalize([3.0, 4.0, 0.0]);
        assert_eq!(n, [0.6, 0.8, 0.0]);
        assert_eq!(normalize([1e-4, 0.0, 0.0]), ZERO);
    }

    #[test]
    fn sign_reads_a_negative_zero_as_zero() {
        assert_eq!(sign(-0.0), 0);
        assert_eq!(sign(-3.0), -1);
        assert_eq!(sign(2.0), 1);
    }

    #[test]
    fn max_and_min_pass_a_nan_through_and_keep_the_pinned_zero_rules() {
        // The pinned runtime (probed on linux-x64) gives Max/Min the NaN operand
        // back with its payload and sign, a max of two zeros the positive zero
        // unless both operands are negative, and a min of two zeros the negative
        // zero when either operand is.
        let nan = f64::from_bits(0xFFF8_0000_0000_0000);
        assert_eq!(dotnet_max(nan, 5.0).to_bits(), nan.to_bits());
        assert_eq!(dotnet_max(5.0, nan).to_bits(), nan.to_bits());
        // A quiet NaN with a payload comes back with its payload.
        let pay = f64::from_bits(0x7FF8_0000_0000_0ABC);
        assert_eq!(dotnet_max(pay, 5.0).to_bits(), pay.to_bits());
        assert_eq!(dotnet_min_f(-0.0, 0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(dotnet_max(0.0, -0.0).to_bits(), 0.0f64.to_bits());
        assert_eq!(dotnet_max(-0.0, 0.0).to_bits(), 0.0f64.to_bits());
        assert_eq!(dotnet_max(-0.0, -0.0).to_bits(), (-0.0f64).to_bits());
        assert_eq!(dotnet_max_f(0.0, -0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(dotnet_max_f(-0.0, -0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(dotnet_min_f(0.0, -0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(dotnet_min_f(0.0, 0.0).to_bits(), 0.0f32.to_bits());
    }
}
