// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The library-arithmetic probe of Q467's look-at row (P4.G8.4,
// `llLookAt`/`llStopLookAt`/`llRotLookAt`/`llTargetOmega`): the bits
// `crates/ferroan-scene/src/look_at.rs`'s unit tests carry, re-derived from
// the pinned library's own code.
//
// The port writes the SSE4.1 host's normalize shapes explicitly — the
// pairwise quaternion dot sum against the vector's left-to-right sum, the
// divide against the reciprocal multiply — because the library's own paths
// differ by host and round differently (docs/found/Q467.md records the
// shapes). This probe is the pin-side half of that evidence: it runs the
// package's `Vector3.Normalize`, `Quaternion.Normalize`, `Vector3.Cross`,
// `Vector3 * Quaternion`, `Quaternion.CreateFromRotationMatrix`, the
// axis-angle builders and `Vector3.ClampedToShortsBytes` over the case list
// the Rust tests carry, prints every case's answer, and compares it against
// the table below — the committed constants. A pin move that touches
// OpenMetaverse, or a host that takes the scalar path instead of the SSE
// path, shows up here as a FAIL line naming the case and both answers; the
// constants in `look_at.rs` and `terse.rs` are then updated from the printed
// output, never the other way round.
//
// The packing section is the wire half of the same evidence. The terse part
// block's angular-velocity field is six bytes the server writes with the
// library's own `ClampedToShortsBytes` (`CreatePartImprovedTerseBlock`,
// `LLClientView.cs` 7169 at Pin10, the field's write at 7203), and the row's
// frame test asserts
// that field against the stored spin. Those six bytes are a packing, so a
// constant derived by hand from `terse.rs`'s port would prove only that the
// port agrees with itself; the cases below run the library's call and carry
// the numbers the Rust side states.
//
// The levelling chain is the pin's `llLookAt` body
// (`Source/Phlox.ScriptEngine/LSLSystemAPI.cs` 11266-11300 at Pin10
// `7dbaf74dd6d4c520d31875b7e37a31fade29323a`), call for call, with the
// null host's return (11268) and the final `llRotLookAt` (11299) left out —
// the probe answers the levelling quaternion the body hands to
// `llRotLookAt`, or `refused` for the body's zero-distance refusal
// (11276-11277). The library calls inside the chain are the package's; the
// transcription around them is the pin's.
//
//   dotnet run --project tools/lookat-oracle
//
// Prints one line per case — the name, the inputs, the library's answer as
// eight-hex-digit little-endian float bits in x y z w order, and `ok` or
// `FAIL` against the table — then a summary, and exits non-zero on any FAIL.
// The build needs the NuGet package the pin references
// (`UtopiaSkye.OpenMetaverse.Types` 1.2.9), from the local NuGet cache or a
// feed. The bits are the SSE4.1 x86-64 host's: the header line names the
// runtime and the process architecture the run took them on.

using System;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using OpenMetaverse;

static class LookAtOracle
{
    /// The position every case levels from: the unit tests' `AT`, the prim
    /// the writer stands the parts at (LookAt.cs's `PrimAt`).
    static readonly Vector3 At = new(12.5f, 40f, 23f);

    static int Main()
    {
        Console.WriteLine(string.Format(
            CultureInfo.InvariantCulture,
            "lookat-oracle: Q467's levelling arithmetic against UtopiaSkye.OpenMetaverse.Types 1.2.9 (libopenmetaverse a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b) on {0}, {1}",
            RuntimeInformation.FrameworkDescription,
            RuntimeInformation.ProcessArchitecture));

        int fails =
            RunBuilds() + RunMatrix() + RunChain() + RunNormalizeVec3() + RunNormalizeQuat() + RunPacking();
        int total = 4 + MatrixCases.Length + PackCases.Length + ChainCases.Length + VecCases.Length + QuatCases.Length;
        Console.WriteLine(string.Format(
            CultureInfo.InvariantCulture,
            "lookat-oracle: {0} cases, {1} ok, {2} FAIL",
            total,
            total - fails,
            fails));
        return fails == 0 ? 0 : 1;
    }

    // ── The builders the tests' `current` constants are ─────────────────────

    /// The four `current` rotations the case list runs, each built by the
    /// library's own axis-angle builder: the tests carry the built bits
    /// ("the probe's quaternions, as the library built them"), and the
    /// quarter turn about x is the kept-left fallback's key — it rotates
    /// `UnitY` onto Z, so the kept left axis goes vertical and the
    /// `[0, 1, 0]` fallback answers (look_at.rs's kept-left branch).
    static int RunBuilds()
    {
        int fails = 0;
        fails += CheckBuild(
            "build-z90",
            "CreateRotationZ(pi/2)",
            Quaternion.CreateRotationZ(MathF.PI / 2f),
            "00000000 00000000 3F3504F3 3F3504F3");
        fails += CheckBuild(
            "build-x03",
            "CreateRotationX(0.3)",
            Quaternion.CreateRotationX(0.3f),
            "3E190650 00000000 00000000 3F7D201A");
        fails += CheckBuild(
            "build-y05",
            "CreateRotationY(0.5)",
            Quaternion.CreateRotationY(0.5f),
            "00000000 3E7D5777 00000000 3F780AA5");
        fails += CheckBuild(
            "build-x90",
            "CreateRotationX(pi/2)",
            Quaternion.CreateRotationX(MathF.PI / 2f),
            "3F3504F3 00000000 00000000 3F3504F3");
        return fails;
    }

    static int CheckBuild(string name, string how, Quaternion built, string expected)
    {
        string got = Quat(built);
        bool ok = got == expected;
        Console.WriteLine(string.Format(
            CultureInfo.InvariantCulture,
            "{0,-14} {1,-22} {2}  {3}",
            name,
            how,
            got,
            ok ? "ok" : "FAIL (table " + expected + ")"));
        return ok ? 0 : 1;
    }

    // ── The matrix's branch tests at their ties ─────────────────────────────

    /// One `Quaternion.CreateFromRotationMatrix` case: the three rows the
    /// pin's `llLookAt` body builds the matrix from (`LSLSystemAPI.cs`
    /// 11292-11296 — forward, left and up, the fourth row and column the
    /// identity's) and the library's answer, unnormalized as the library
    /// returns it. The three frames are the branch tests' own ties, each a
    /// proper rotation (orthonormal rows, determinant one) so `llLookAt` can
    /// build it: a trace of exactly zero takes the first branch only under
    /// `>=` (905), `m11 == m22` above `m33` takes the second only under `>=`
    /// (915), and `m22 == m33` falls to the fourth only past the strict `>`
    /// the library has at the third test (925). Each tie moves the answer, so
    /// a port that wrote any of the three tests differently fails its own
    /// case, and no other case in this table reaches a tie: the cyclic
    /// permutation's first branch answers `(-0.5, -0.5, -0.5, 0.5)` where a
    /// strict trace test falls to the fourth and answers `(0.5, 0.5, 0.5,
    /// -0.5)`; the second's `0.5 * s` sits on x where a strict `m11 > m22`
    /// takes the third branch and answers `(-0.7071, 0.7071, 0, 0)`; the
    /// third's y is `-0.7071` where a `>=` at the third test takes that
    /// branch and answers `(0, 0.7071, -0.7071, 0)`. `look_at.rs`'s
    /// `quad_from_rows_takes_the_pins_branch_tests_at_ties` carries the same
    /// three frames and the same bits.
    sealed record MatrixCase(string Name, Vector3 Fwd, Vector3 Left, Vector3 Up, string Expected);

    static readonly MatrixCase[] MatrixCases =
    {
        new("matrix-tie-trace-zero", new Vector3(0f, 0f, 1f), new Vector3(1f, 0f, 0f), new Vector3(0f, 1f, 0f), "BF000000 BF000000 BF000000 3F000000"),
        new("matrix-tie-m11-m22", new Vector3(0f, -1f, 0f), new Vector3(-1f, 0f, 0f), new Vector3(0f, 0f, -1f), "3F3504F3 BF3504F3 00000000 00000000"),
        new("matrix-tie-m22-m33", new Vector3(-1f, 0f, 0f), new Vector3(0f, 0f, -1f), new Vector3(0f, -1f, 0f), "00000000 BF3504F3 3F3504F3 00000000"),
    };

    static int RunMatrix()
    {
        int fails = 0;
        foreach (MatrixCase c in MatrixCases)
        {
            string got = Quat(
                Quaternion.CreateFromRotationMatrix(
                    new Matrix4(
                        c.Fwd.X, c.Fwd.Y, c.Fwd.Z, 0f,
                        c.Left.X, c.Left.Y, c.Left.Z, 0f,
                        c.Up.X, c.Up.Y, c.Up.Z, 0f,
                        0f, 0f, 0f, 1f)));
            bool ok = got == c.Expected;
            Console.WriteLine(string.Format(
                CultureInfo.InvariantCulture,
                "{0,-22} rows=<{1}|{2}|{3}>  {4}  {5}",
                c.Name,
                Vec(c.Fwd),
                Vec(c.Left),
                Vec(c.Up),
                got,
                ok ? "ok" : "FAIL (table " + c.Expected + ")"));
            if (!ok)
            {
                fails++;
            }
        }
        return fails;
    }

    // ── The levelling chain ─────────────────────────────────────────────────

    /// One chain case: the built rotation, the target and the library's
    /// answer — the tuple `look_at.rs`'s case list carries, with the bits as
    /// the committed table holds them. `refused` is the zero-distance
    /// refusal's answer.
    sealed record ChainCase(string Name, Quaternion Current, Vector3 Target, string Expected);

    static readonly Quaternion Identity = new(0f, 0f, 0f, 1f);

    static readonly ChainCase[] ChainCases =
    {
        new("identity-east", Identity, new Vector3(17.5f, 40f, 23f), "00000000 3F3504F4 00000000 3F3504F4"),
        new("identity-west", Identity, new Vector3(7.5f, 40f, 23f), "3F3504F4 00000000 BF3504F4 00000000"),
        new("identity-north", Identity, new Vector3(12.5f, 45f, 23f), "BF000000 3F000000 3F000000 3F000000"),
        new("identity-south", Identity, new Vector3(12.5f, 35f, 23f), "3F000000 3F000000 BF000000 3F000000"),
        new("identity-up", Identity, new Vector3(12.5f, 40f, 28f), "00000000 00000000 00000000 3F800000"),
        new("identity-down", Identity, new Vector3(12.5f, 40f, 18f), "3F800000 80000000 00000000 80000000"),
        new("identity-up-east", Identity, new Vector3(13.5f, 40f, 24f), "00000000 3EC3EF15 00000000 3F6C835F"),
        new("identity-down-east", Identity, new Vector3(13.5f, 40f, 22f), "00000000 3F6C835F 00000000 3EC3EF15"),
        new("identity-ne-diag", Identity, new Vector3(15.5f, 43f, 23f), "BE8A8BD4 3F273D75 3E8A8BD4 3F273D75"),
        new("z90-east", Z90(), new Vector3(17.5f, 40f, 23f), "00000000 3F3504F4 00000000 3F3504F4"),
        new("z90-north", Z90(), new Vector3(12.5f, 45f, 23f), "BF000000 3F000000 3F000000 3F000000"),
        new("z90-up", Z90(), new Vector3(12.5f, 40f, 28f), "00000000 00000000 3F3504F4 3F3504F4"),
        new("z90-down", Z90(), new Vector3(12.5f, 40f, 18f), "3F3504F4 3F3504F2 00000000 80000000"),
        new("x03-up", X03(), new Vector3(12.5f, 40f, 28f), "00000000 00000000 00000000 3F800000"),
        new("x03-down", X03(), new Vector3(12.5f, 40f, 18f), "3F800000 80000000 00000000 80000000"),
        new("y05-east", Y05(), new Vector3(17.5f, 40f, 23f), "00000000 3F3504F4 00000000 3F3504F4"),
        new("z90-ne-diag", Z90(), new Vector3(13.5f, 41f, 23f), "BE8A8BD4 3F273D75 3E8A8BD4 3F273D75"),
        new("identity-zero-dist", Identity, At, "refused"),
        new("identity-inside", Identity, new Vector3(12.509f, 40f, 23f), "refused"),
        new("identity-over", Identity, new Vector3(12.511f, 40f, 23f), "00000000 3F3504F4 00000000 3F3504F4"),
        new("identity-far", Identity, new Vector3(1012.5f, 40f, 23f), "00000000 3F3504F4 00000000 3F3504F4"),
        new("identity-extreme", Identity, new Vector3(1e20f + 12.5f, 40f, 23f), "00000000 00000000 00000000 3F800000"),
        new("identity-just-over", Identity, new Vector3(12.5101f, 40f, 23f), "00000000 3F3504F4 00000000 3F3504F4"),
        // The kept-left fallback's own branch: the quarter turn about x puts
        // `UnitY` on Z, the kept left axis goes vertical, and the `[0, 1, 0]`
        // fallback answers — up unflipped, down flipped.
        new("x90-up", X90(), new Vector3(12.5f, 40f, 28f), "00000000 00000000 00000000 3F800000"),
        new("x90-down", X90(), new Vector3(12.5f, 40f, 18f), "3F800000 80000000 00000000 80000000"),
    };

    static Quaternion Z90() => Quaternion.CreateRotationZ(MathF.PI / 2f);
    static Quaternion X03() => Quaternion.CreateRotationX(0.3f);
    static Quaternion Y05() => Quaternion.CreateRotationY(0.5f);
    static Quaternion X90() => Quaternion.CreateRotationX(MathF.PI / 2f);

    static int RunChain()
    {
        int fails = 0;
        foreach (ChainCase c in ChainCases)
        {
            string got = LevellingChain(At, c.Current, c.Target) ?? "refused";
            bool ok = got == c.Expected;
            Console.WriteLine(string.Format(
                CultureInfo.InvariantCulture,
                "{0,-20} current=({1}) target=<{2}>  {3}  {4}",
                c.Name,
                Quat(c.Current),
                Vec(c.Target),
                got,
                ok ? "ok" : "FAIL (table " + c.Expected + ")"));
            if (!ok)
            {
                fails++;
            }
        }
        return fails;
    }

    /// The pin's `llLookAt` body (`LSLSystemAPI.cs` 11266-11300 at Pin10),
    /// call for call: the zero-distance refusal answers `null`, otherwise the
    /// levelling quaternion's bits in x y z w order. `current` stands in for
    /// the group's `GroupRotation` (SceneObjectGroup.cs 634-637) and `from`
    /// for its `AbsolutePosition` (931-934).
    static string LevellingChain(Vector3 from, Quaternion current, Vector3 target)
    {
        Vector3 toTarget = target - from;

        if (toTarget.LengthSquared() < 0.0001f)
        {
            return null; // target is at same position, nothing to do
        }

        Vector3 up = Vector3.Normalize(in toTarget);
        Vector3 left = Vector3.Cross(Vector3.UnitZ, up);
        if (left.LengthSquared() < 1e-8f)
        {
            // Straight above or below: keep the current left axis, made
            // horizontal.
            left = Vector3.UnitY * current;
            left.Z = 0f;
            if (left.LengthSquared() < 1e-8f)
            {
                left = Vector3.UnitY;
            }
            if (up.Z < 0f)
            {
                left = -left;
            }
        }
        left = Vector3.Normalize(in left);
        Vector3 fwd = Vector3.Cross(left, up);
        Quaternion newRot = Quaternion.CreateFromRotationMatrix(new Matrix4(
            fwd.X, fwd.Y, fwd.Z, 0f,
            left.X, left.Y, left.Z, 0f,
            up.X, up.Y, up.Z, 0f,
            0f, 0f, 0f, 1f));
        newRot.Normalize();

        return Quat(newRot);
    }

    // ── The normalize shapes ────────────────────────────────────────────────

    /// One `Vector3.Normalize` case: the input and the library's answer. The
    /// first is the vector that separates the divide from the reciprocal
    /// multiply; the rest are the guards' edges the unit tests carry.
    sealed record VecCase(string Name, Vector3 Input, string Expected);

    static readonly VecCase[] VecCases =
    {
        new("nvec-divide", new Vector3(FromBits(0x42AB6644u), FromBits(0x41F5C890u), FromBits(0xC28D633Au)), "3F3E5640 3E88783D BF1D0256"),
        new("nvec-tiny", new Vector3(1e-20f, 0f, 0f), "00000000 00000000 00000000"),
        new("nvec-huge-pair", new Vector3(1e20f, 1e20f, 0f), "00000000 00000000 00000000"),
        new("nvec-huge", new Vector3(1e30f, 0f, 0f), "00000000 00000000 00000000"),
        new("nvec-guard-above", new Vector3(FromBits(0x3C257A78u), 0f, 0f), "3F800000 00000000 00000000"),
        new("nvec-guard-below", new Vector3(FromBits(0xBC257A78u), 0f, 0f), "BF800000 00000000 00000000"),
        new("nvec-thousandth", new Vector3(FromBits(0x3A83126Fu), 0f, 0f), "3F800000 00000000 00000000"),
        new("nvec-under-guard", new Vector3(1e-4f, 1e-4f, 0f), "00000000 00000000 00000000"),
    };

    static int RunNormalizeVec3()
    {
        int fails = 0;
        foreach (VecCase c in VecCases)
        {
            Vector3 v = c.Input;
            Vector3 got = Vector3.Normalize(in v);
            string bits = Vec(got);
            bool ok = bits == c.Expected;
            Console.WriteLine(string.Format(
                CultureInfo.InvariantCulture,
                "{0,-20} in=<{1}>  {2}  {3}",
                c.Name,
                Vec(v),
                bits,
                ok ? "ok" : "FAIL (table " + c.Expected + ")"));
            if (!ok)
            {
                fails++;
            }
        }
        return fails;
    }

    /// One `Quaternion.Normalize` case: the input bits and the library's
    /// answer. The first is the one the left-to-right sum misses (it answers
    /// `BF0E4811` where the library and the pairwise sum answer `BF0E4812`),
    /// the second the one the reciprocal multiply misses, the third a further
    /// random quaternion; the last two are the guards' edges.
    sealed record QuatCase(string Name, uint[] Input, string Expected);

    static readonly QuatCase[] QuatCases =
    {
        new("nquat-pairwise", new uint[] { 0x3FE032D3, 0x3FE7074A, 0xBF97471C, 0xBE324A3D }, "3F210A64 3F25F24D BED952F2 BD801092"),
        new("nquat-reciprocal", new uint[] { 0xBFD07C94, 0x3FB602C1, 0xBFF2F7DD, 0xBF0EA3C7 }, "BF0E4812 3EF86D19 BF25D03E BE42B052"),
        new("nquat-third", new uint[] { 0x3F767E59, 0xBFF8C24A, 0xBF12E63D, 0xBF8745F6 }, "3EC6C9EA BF489D9E BE6CF053 BEDA2FCA"),
        new("nquat-tiny", new uint[] { 0x38D1B717, 0, 0, 0 }, "00000000 00000000 00000000 3F800000"),
        new("nquat-zero", new uint[] { 0, 0, 0, 0 }, "00000000 00000000 00000000 3F800000"),
    };

    static int RunNormalizeQuat()
    {
        int fails = 0;
        foreach (QuatCase c in QuatCases)
        {
            Quaternion q = new(FromBits(c.Input[0]), FromBits(c.Input[1]), FromBits(c.Input[2]), FromBits(c.Input[3]));
            q.Normalize();
            string bits = Quat(q);
            bool ok = bits == c.Expected;
            Console.WriteLine(string.Format(
                CultureInfo.InvariantCulture,
                "{0,-20} in=({1})  {2}  {3}",
                c.Name,
                string.Join(" ", c.Input.Select(b => b.ToString("X8", CultureInfo.InvariantCulture))),
                bits,
                ok ? "ok" : "FAIL (table " + c.Expected + ")"));
            if (!ok)
            {
                fails++;
            }
        }
        return fails;
    }

    // ── The terse block's clamped-short packing ───────────────────────────────

    /// One `Vector3.ClampedToShortsBytes` case: the vector the pin's terse
    /// part block writes into its angular-velocity field at the 64.0 range
    /// (`CreatePartImprovedTerseBlock`, `LLClientView.cs` 7169 at Pin10,
    /// `part.AngularVelocity.ClampedToShortsBytes(64f, data, pos)` at 7203),
    /// and the six bytes the library's own call produces, read back as three
    /// little-endian u16 in the order the block writes them.
    ///
    /// The Rust side carries the same numbers in two places: the row's frame
    /// test `the_offered_update_blocks_carry_the_stored_spin`
    /// (`frame/tests/lookat_replay.rs`) asserts the field a stored spin of
    /// 2 on z packs to, and `clamped_shorts_takes_the_pins_packing_at_its_branches`
    /// (`terse.rs`) carries all five. Each case moves one thing the port
    /// decides: the stored spin, the factor and the zero point answer; the
    /// zero, the unwritten vector; the two-axis vector, the scale; the
    /// negative component, the below-zero step; and the floor, a spin past the
    /// range, which answers 0. A port that scaled, clamped or rounded
    /// differently fails its own case here rather than agreeing with itself.
    ///
    /// Read the scaled case's number through the scale, which runs before the
    /// packing: once the largest axis is past the range the library scales the
    /// whole vector by `range / largest`, so (30, 0, 128) at 64 packs as
    /// (15, 0, 64) and x answers 40447, the truncation of (15 + 64) / 64 times
    /// 32767.5 — not 48127, which is 30 packed unscaled. z saturates at 65535
    /// whatever the factor is, so the case carries the second axis: x is what
    /// moves when the scale is wrong, and z alone would not show it.
    sealed record PackCase(string Name, Vector3 Input, float Range, string Expected);

    static readonly PackCase[] PackCases =
    {
        new("pack-omega-stored", new Vector3(0f, 0f, 2f), 64f, "32767 32767 33791"),
        new("pack-omega-zero", new Vector3(0f, 0f, 0f), 64f, "32767 32767 32767"),
        new("pack-omega-scaled", new Vector3(30f, 0f, 128f), 64f, "40447 32767 65535"),
        new("pack-omega-negative", new Vector3(0f, 0f, -2f), 64f, "32767 32767 31743"),
        new("pack-omega-floor", new Vector3(0f, 0f, -70f), 64f, "32767 32767 0"),
    };

    static int RunPacking()
    {
        int fails = 0;
        foreach (PackCase c in PackCases)
        {
            byte[] data = new byte[6];
            c.Input.ClampedToShortsBytes(c.Range, data, 0);
            string got = string.Join(
                " ",
                Enumerable.Range(0, 3).Select(index =>
                    BitConverter.ToUInt16(data, index * 2).ToString(CultureInfo.InvariantCulture)));
            bool ok = got == c.Expected;
            Console.WriteLine(string.Format(
                CultureInfo.InvariantCulture,
                "{0,-20} in=<{1}> range={2}  {3}  {4}",
                c.Name,
                Vec(c.Input),
                c.Range.ToString("0.#", CultureInfo.InvariantCulture),
                got,
                ok ? "ok" : "FAIL (table " + c.Expected + ")"));
            if (!ok)
            {
                fails++;
            }
        }
        return fails;
    }

    // ── The bit helpers ─────────────────────────────────────────────────────

    /// The float's little-endian bits as eight hex digits.
    static string Bits(float value) =>
        ((uint)BitConverter.SingleToInt32Bits(value)).ToString("X8", CultureInfo.InvariantCulture);

    static string Quat(Quaternion q) => Bits(q.X) + " " + Bits(q.Y) + " " + Bits(q.Z) + " " + Bits(q.W);

    static string Vec(Vector3 v) => Bits(v.X) + " " + Bits(v.Y) + " " + Bits(v.Z);

    /// A float from its bits, for the case lists' literal inputs.
    static float FromBits(uint bits) => BitConverter.Int32BitsToSingle(unchecked((int)bits));
}