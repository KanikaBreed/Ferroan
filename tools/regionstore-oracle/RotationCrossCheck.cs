// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The 5000-rotation cross-check of Q573, re-runnable from the repository:
// `cargo xtask regionstore rotation-crosscheck` builds it against the pin's
// OpenMetaverse 1.2.9 package and runs it. The pin's `GetInertiaData`
// computed branch ends with `CenterOfMass *= Quaternion.Conjugate(in
// rootRotation)` (SceneObjectGroup.cs 6547-6571 at Pin10), which compiles to
// the package's `Vector3 * Quaternion` operator - the matrix-form product of
// `Vector3.cs` 1557-1583 at the v1.2-tagged source.
// `crates/ferroan-scene/src/obb.rs`'s `rotate_vec` ports that formula, and
// the fixture's recorded centres pin the port against the pin's own answers.
// This check is the general half of that evidence: on 5000 rotations the
// package's operator and a transcription of the same formula must agree bit
// for bit, or the port and the recorded bits mean nothing.
//
// The trial inputs come from splitmix64 seeded with 20261209 - the seed the
// original design-time probe used - and not from `Random`: the .NET Random
// sequence is not guaranteed stable across releases, and every SDK must see
// the same 5000 rotations so the result reproduces. Rotation components are
// uniform in [-2, 2] and positions in [-100, 100]; the quaternion is
// normalized as the part's setter normalizes it and then conjugated, exactly
// as the computed branch does. A mismatch is a hard error.

using System.Globalization;
using OpenMetaverse;

static class RotationCrossCheck
{
    /// The trial count the recorded evidence claims.
    public const int Trials = 5000;

    /// The seed of the original design-time cross-check; splitmix64 turns it
    /// into the same 5000 inputs on every SDK.
    public const ulong Seed = 20261209;

    public static void Run(string pin)
    {
        ulong state = Seed;
        int matched = 0;
        var mismatches = new List<string>();
        for (int i = 0; i < Trials; i++)
        {
            Quaternion q = new(
                (float)(Unit(ref state) * 4.0 - 2.0),
                (float)(Unit(ref state) * 4.0 - 2.0),
                (float)(Unit(ref state) * 4.0 - 2.0),
                (float)(Unit(ref state) * 4.0 - 2.0));
            q.Normalize();
            // The pin's own call form (SceneObjectGroup.cs 6569 at Pin10).
            Quaternion conj = Quaternion.Conjugate(in q);
            Vector3 v = new(
                (float)(Unit(ref state) * 200.0 - 100.0),
                (float)(Unit(ref state) * 200.0 - 100.0),
                (float)(Unit(ref state) * 200.0 - 100.0));

            Vector3 fromOperator = v * conj;
            (float X, float Y, float Z) fromFormula = FormulaMatrix(conj, v);
            if (Bits(fromOperator.X) == Bits(fromFormula.X)
                && Bits(fromOperator.Y) == Bits(fromFormula.Y)
                && Bits(fromOperator.Z) == Bits(fromFormula.Z))
            {
                matched++;
            }
            else if (mismatches.Count < 3)
            {
                mismatches.Add(string.Format(
                    CultureInfo.InvariantCulture,
                    "trial {0}: q=({1:X8}, {2:X8}, {3:X8}, {4:X8}) v=({5}, {6}, {7}) operator=({8:X8}, {9:X8}, {10:X8}) formula=({11:X8}, {12:X8}, {13:X8})",
                    i,
                    Bits(q.X), Bits(q.Y), Bits(q.Z), Bits(q.W),
                    v.X, v.Y, v.Z,
                    Bits(fromOperator.X), Bits(fromOperator.Y), Bits(fromOperator.Z),
                    Bits(fromFormula.X), Bits(fromFormula.Y), Bits(fromFormula.Z)));
            }
        }
        Console.WriteLine(string.Format(
            CultureInfo.InvariantCulture,
            "rotation-crosscheck {0}: the pin's Vector3 * Quaternion operator vs the matrix-form transcription: {1}/{2} bit-exact (splitmix64 seed {3})",
            pin, matched, Trials, Seed));
        if (mismatches.Count > 0)
        {
            throw new InvalidOperationException(
                $"{Trials - matched} of {Trials} rotations differ; first: {mismatches[0]}");
        }
    }

    /// splitmix64, the generator the check's reproducibility rests on.
    static ulong Splitmix64Next(ref ulong state)
    {
        ulong z = state += 0x9E3779B97F4A7C15UL;
        z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9UL;
        z = (z ^ (z >> 27)) * 0x94D049BB133111EBUL;
        return z ^ (z >> 31);
    }

    /// A double uniform in [0, 1) from the generator's top 53 bits.
    static double Unit(ref ulong state) => (Splitmix64Next(ref state) >> 11) * (1.0 / 9007199254740992.0);

    static int Bits(float value) => BitConverter.SingleToInt32Bits(value);

    /// The exact transcription of OpenMetaverse.Types `Vector3.cs` 1557-1583
    /// (v1.2-tagged source) that `crates/ferroan-scene/src/obb.rs`'s
    /// `rotate_vec` ports: the matrix form, whose association order differs
    /// from the common `v + w*t + q.xyz cross t` rewrite.
    static (float X, float Y, float Z) FormulaMatrix(Quaternion rot, Vector3 vec)
    {
        float x2 = rot.X + rot.X;
        float y2 = rot.Y + rot.Y;
        float z2 = rot.Z + rot.Z;

        float wx2 = rot.W * x2;
        float wy2 = rot.W * y2;
        float wz2 = rot.W * z2;
        float xx2 = rot.X * x2;
        float xy2 = rot.X * y2;
        float xz2 = rot.X * z2;
        float yy2 = rot.Y * y2;
        float yz2 = rot.Y * z2;
        float zz2 = rot.Z * z2;

        float vx = vec.X;
        float vy = vec.Y;
        float vz = vec.Z;

        return (
            vx * (1.0f - yy2 - zz2) + vy * (xy2 - wz2) + vz * (xz2 + wy2),
            vx * (xy2 + wz2) + vy * (1.0f - xx2 - zz2) + vz * (yz2 - wx2),
            vx * (xz2 - wy2) + vy * (yz2 + wx2) + vz * (1.0f - xx2 - yy2));
    }
}