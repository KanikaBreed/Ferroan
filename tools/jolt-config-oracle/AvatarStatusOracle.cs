// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Calls the pinned AvatarStatus (JoltScene.cs 811-845) through
// HandleJoltConsole (665-687, the shared dispatch, and 727-730, the
// avatarstatus arm) and records the console text and the terrain cast the
// handler makes per avatar: one RayCast from (p.X, p.Y, 5000) straight down,
// max 10000, QueryFilter.Terrain (826), skipped entirely for an avatar whose
// position is NaN (the `!nan` gate on the same line).
//
// Every reported avatar is a real JoltCharacter the pin's own nine-argument
// constructor built (JoltCharacter.cs 93-110), so StandHalf (90) is the
// capsule half-height plus its radius from CapsuleFromSize (115-121) and
// FeetOffset (91) is the constructor's stored _feetOffset (104); the drained
// ground state the handler reads (188-194, surfaced at 80-86) is written by
// reflection, as the per-step drain writes it. The avatars go into `_avatars`
// keyed by the handle CreateCharacter answered, as JoltScene.cs 1097-1098
// does, and the recording reads the dictionary's enumeration order back and
// stops if it walked them another way, so the reported order is the pin's and
// not this file's.
//
// The sizes are chosen so StandHalf is exactly 1.0 (0.5 x 0.5 x 2.0 gives
// radius 0.25, total half 1.0, half-height 0.75) and every feet offset,
// terrain Z and position Z is a binary fraction, which is what makes the two
// 0.5 boundaries in the verdict chain (834, 835) decidable rather than a
// rounding accident. Each case states what its recorded text must carry and,
// for the two order cases, what it must not, and generation stops when either
// claim fails, so a case cannot quietly stop discriminating.
//
// No wall-clock field is in the text, so none is masked. Jolt stays unloaded:
// the recording backend scripts the terrain cast and every other method stays
// unexpected.
using System.Collections;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

static class AvatarStatusOracle
{
    const string Region = "North";

    /// <summary>
    /// The step the header prints (819). Non-zero on purpose: a port that
    /// hardcoded 0 would record a different header.
    /// </summary>
    const long Step = 37;

    /// <summary>
    /// The ray the handler casts per avatar (826): origin Z 5000, straight
    /// down, max 10000, terrain only.
    /// </summary>
    const float CastOriginZ = 5000f;
    const float CastMax = 10000f;

    /// <summary>
    /// The size every boundary case uses, so <c>StandHalf</c> is exactly 1.0
    /// and every dZ below is an exact binary fraction.
    /// </summary>
    static readonly Vector3 UnitStandSize = new(0.5f, 0.5f, 2.0f);

    /// <summary>
    /// The appearance box core hands AddAvatar for the default appearance
    /// (JoltCharacter.cs 129), carried by one case so the recorded capsule
    /// dims are not the same three numbers on every line.
    /// </summary>
    static readonly Vector3 DefaultSize = new(0.45f, 0.6f, 2.1f);

    internal readonly record struct Texts(string Calls, string Result);

    internal static Texts Capture()
    {
        CultureInfo culture = CultureInfo.CurrentCulture;
        CultureInfo ui = CultureInfo.CurrentUICulture;
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentUICulture = CultureInfo.InvariantCulture;
        ICommandConsole previous = MainConsole.Instance;
        try
        {
            Texts first = Build();
            Texts second = Build();
            if (first != second)
                throw new InvalidOperationException("avatar status text differed between two reads");
            return first;
        }
        finally
        {
            CultureInfo.CurrentCulture = culture;
            CultureInfo.CurrentUICulture = ui;
            MainConsole.Instance = previous;
        }
    }

    static Texts Build()
    {
        var calls = new StringBuilder();
        Header(calls);
        var cases = new List<Case>();

        // The dispatch reads _backend once (674-675) and answers before the
        // stamp (686-687), so a null backend speaks nothing else even with
        // avatars in the scene: a port that dropped the null check, or moved
        // it after the stamp, would record a header here.
        {
            var run = new Run("no-backend", backendNull: true);
            run.AddAvatar(MakeAvatar("AlphaNight", 4200, 128.5f, 256.25f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(1.5f, -2.0f, 0.25f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.AddAvatar(MakeAvatar("BetaDay", 7, 64.0f, 32.5f, 26.0f, DefaultSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.Record(new Present("no backend."));
            AppendRun(cases, calls, run);
        }

        // 817: an empty `_avatars` answers the missing-subject line and
        // returns before the header (819) and the legend (844), and casts
        // nothing. A port that printed the header with a count of 0, or that
        // ran the legend anyway, records differently.
        {
            var run = new Run("no-avatars");
            run.Record(
                new Present("no avatars in the physics scene - log in first, then re-run."),
                new Absent("avatar status ("),
                new Absent("PASS = supported=Y"),
                new NoCast());
            AppendRun(cases, calls, run);
        }

        // The PASS arm on the terrain (834): supported, dZ 0.0, ground body
        // the terrain. The velocity is non-zero so `Velocity.Length()` (839)
        // is a computed number and not the zero it would be otherwise.
        {
            var run = new Run("pass-terrain");
            run.AddAvatar(MakeAvatar("AlphaNight", 4200, 128.5f, 256.25f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(1.5f, -2.0f, 0.25f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.Script(GroundHit(26.0f, 1201, 4200));
            run.Record(new Present("PASS: supported, seated on terrain"));
            AppendRun(cases, calls, run);
        }

        // The prim PASS arm (835). It is reachable only at dZ >= 0.5, because
        // 834 takes every supported avatar with |dZ| < 0.5 whatever the ground
        // is: at dZ 0.75 with a valid non-terrain ground body this is the arm
        // that answers, and the recorded text says so.
        {
            var run = new Run("pass-prim");
            run.AddAvatar(MakeAvatar("BetaDay", 7, 64.0f, 32.5f, 26.75f, UnitStandSize, 0f, false,
                new Vector3(1.0f, 2.0f, 3.0f), true, true, new Vector3(0.3f, -0.2f, 0.93f), 900, false));
            run.Script(GroundHit(25.0f, 900, 7));
            run.Record(new Present("PASS: supported, standing on a prim above the terrain"));
            AppendRun(cases, calls, run);
        }

        // The validity clause of the prim PASS arm (835): a supported avatar
        // whose ground body is the invalid one and whose ground is not the
        // terrain, one metre above its seat. 834 cannot take it (dZ 1.0 is not
        // below 0.5), 835 needs a valid handle, and 836 needs an unsupported
        // avatar, so 837 answers and the ground body spells `none` (831). A
        // port that dropped `GroundBody.IsValid` from 835 would print the prim
        // PASS line here, and no earlier case can see that difference:
        // `terrain-miss`'s avatar carries the terrain flag, which 835 refuses
        // before validity, and `ground-body-forms`' NoneBody sits at dZ 0,
        // which 834 answers.
        {
            var run = new Run("prim-arm-invalid-ground");
            run.AddAvatar(MakeAvatar("QuebecGroundless", 51, 16.0f, 48.0f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 0f), 0, false));
            run.Script(GroundHit(25.0f, 0, 0));
            run.Record(
                new Present("OFF: supported but not at terrain height (check dZ)"),
                new Present("groundBody=none"),
                new Present("dZ=1.000"),
                new Absent("PASS: supported, standing on a prim above the terrain"),
                new Casts(1));
            AppendRun(cases, calls, run);
        }

        // The `IsSupported` clause of the prim PASS arm (835): an unsupported
        // avatar carrying a valid non-terrain ground body, one metre above its
        // seat. 834 and 835 both need `IsSupported`, so 836 answers even though
        // the handle is valid and the height would clear 835's `dZ > -0.5f`,
        // and the ground body spells `body(900)` (831). A port that dropped
        // `IsSupported` from 835 would print the prim PASS line here; the
        // earlier unsupported cases all carry the invalid ground body, which
        // 835's validity clause refuses whatever the arm order is.
        {
            var run = new Run("prim-arm-unsupported");
            run.AddAvatar(MakeAvatar("RomeoUnsupported", 52, 80.0f, 16.0f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, -1.25f), false, false, new Vector3(0f, 0f, 1f), 900, false));
            run.Script(GroundHit(25.0f, 900, 52));
            run.Record(
                new Present("off: not supported (in the air / falling)"),
                new Present("groundBody=body(900)"),
                new Present("dZ=1.000"),
                new Absent("PASS: supported, standing on a prim above the terrain"),
                new Casts(1));
            AppendRun(cases, calls, run);
        }

        // 836: supported is false, so the ground body is the invalid one and
        // the third `groundBody` form (831) is `none`.
        {
            var run = new Run("off-not-supported");
            run.AddAvatar(MakeAvatar("GammaFall", 900, 16.0f, 16.0f, 40.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, -3.5f), false, false, new Vector3(0f, 0f, 0f), 0, false));
            run.Script(GroundHit(25.0f, 0, 0));
            run.Record(
                new Present("off: not supported (in the air / falling)"),
                new Present("groundBody=none"),
                new Present("speed=3.500"));
            AppendRun(cases, calls, run);
        }

        // 837: supported, dZ 4.0, so neither PASS arm and not 836 either.
        {
            var run = new Run("off-supported-wrong-height");
            run.AddAvatar(MakeAvatar("DeltaSunk", 12, 8.0f, 8.0f, 30.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.Script(GroundHit(25.0f, 1201, 12));
            run.Record(
                new Present("OFF: supported but not at terrain height (check dZ)"),
                new Present("dZ=4.000"));
            AppendRun(cases, calls, run);
        }

        // The verdict order (832-837): `Flying` is the second arm, ahead of
        // both PASS arms and ahead of 836. Here the avatar is supported at
        // dZ 0.0, which 834 would call PASS, and the recorded text is the
        // flying line with no PASS line at all.
        {
            var run = new Run("flying-wins");
            run.AddAvatar(MakeAvatar("EchoFly", 31, 200.0f, 100.0f, 27.0f, UnitStandSize, 0f, true,
                new Vector3(4.0f, 0.0f, 0.0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.Script(GroundHit(26.0f, 1201, 31));
            run.Record(
                new Present("flying (gravity off - ground checks N/A)"),
                new Present("flying=Y"),
                new Absent("PASS: supported"),
                new Absent("OFF: supported"));
            AppendRun(cases, calls, run);
        }

        // The same arm over an unsupported avatar: 836 would answer
        // "off: not supported", and the flying line wins.
        {
            var run = new Run("flying-unsupported");
            run.AddAvatar(MakeAvatar("FoxtrotGone", 32, 20.0f, 20.0f, 60.0f, UnitStandSize, 0f, true,
                new Vector3(0f, 0f, 0f), false, false, new Vector3(0f, 0f, 0f), 0, false));
            run.Script(GroundHit(25.0f, 0, 0));
            run.Record(
                new Present("flying (gravity off - ground checks N/A)"),
                new Absent("off: not supported"));
            AppendRun(cases, calls, run);
        }

        // The NaN gate (822-823, 826): the first avatar has a NaN X, so the
        // handler prints "FAIL: NaN position", leaves terrainZ NaN (825) and
        // casts nothing for it. The second avatar is cast for. A port that
        // dropped the `!nan` gate records two casts where the pin made one;
        // one that masked the whole line loses the second avatar's numbers.
        {
            var run = new Run("nan-gate");
            run.AddAvatar(MakeAvatar("GolfNaN", 11, float.NaN, 256.25f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(1.0f, 0.0f, 0.0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.AddAvatar(MakeAvatar("HotelGood", 12, 128.5f, 256.25f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(0.0f, 0.0f, 0.0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.Script(GroundHit(26.0f, 1201, 12));
            run.Record(
                new Present("FAIL: NaN position"),
                new Present("pos=(NaN,256.25,27.000)"),
                new Present("terrainZ=NaN expectedCentreZ=NaN dZ=NaN"),
                new Casts(1));
            AppendRun(cases, calls, run);
        }

        // The terrain miss (826-827): the cast answers no hit, terrainZ stays
        // NaN, so both PASS arms fail on `!float.IsNaN(dZ)` and 836 does not
        // apply to a supported avatar. The ground body is the terrain with an
        // invalid handle, which is 831's first arm over an invalid BodyId.
        {
            var run = new Run("terrain-miss");
            run.AddAvatar(MakeAvatar("IndiaMiss", 13, 4.0f, 4.0f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 0, true));
            run.ScriptMiss();
            run.Record(
                new Present("OFF: supported but not at terrain height (check dZ)"),
                new Present("groundBody=terrain(0)"),
                new Present("terrainZ=NaN"),
                new Casts(1));
            AppendRun(cases, calls, run);
        }

        // The strict `<` of 834: dZ is exactly 0.5, so the terrain PASS arm
        // does not take it, 835 needs a valid non-terrain ground body, and
        // 836 needs an unsupported avatar. It answers 837.
        {
            var run = new Run("dz-boundary-terrain");
            run.AddAvatar(MakeAvatar("JulietHalf", 14, 256.0f, 256.0f, 27.5f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.Script(GroundHit(26.0f, 1201, 14));
            run.Record(
                new Present("OFF: supported but not at terrain height (check dZ)"),
                new Present("dZ=0.500"));
            AppendRun(cases, calls, run);
        }

        // Both sides of 835's strict `dZ > -0.5f`, in one run so the pair is
        // compared against the same script: -0.5 exactly fails it and answers
        // 837, +0.5 exactly passes it and answers the prim arm.
        {
            var run = new Run("prim-dz-boundary");
            run.AddAvatar(MakeAvatar("KiloNeg", 21, 32.0f, 32.0f, 25.5f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 900, false));
            run.AddAvatar(MakeAvatar("LimaPos", 22, 48.0f, 48.0f, 26.5f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 900, false));
            run.Script(GroundHit(25.0f, 900, 21));
            run.Script(GroundHit(25.0f, 900, 22));
            run.Record(
                new Present("dZ=-0.500"),
                new Present("dZ=0.500"),
                new Present("PASS: supported, standing on a prim above the terrain"));
            AppendRun(cases, calls, run);
        }

        // NaN is the first arm of the chain (832), ahead of flying (833),
        // ahead of both PASS arms (834, 835) and ahead of unsupported (836).
        // One run with three avatars says so by count: two NaN positions answer
        // FAIL, the one avatar that is not NaN about and unsupported answers 836, and
        // the flying and PASS texts appear nowhere even though the first avatar
        // is flying and supported at dZ 0.0 and the second is unsupported. Only
        // the one avatar that is not NaN about is cast.
        {
            var run = new Run("nan-beats-everything");
            run.AddAvatar(MakeAvatar("NaNFlying", 41, float.NaN, 8.0f, 27.0f, UnitStandSize, 0f, true,
                new Vector3(1f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.AddAvatar(MakeAvatar("NaNFalling", 42, 8.0f, float.NaN, 60.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), false, false, new Vector3(0f, 0f, 0f), 0, false));
            run.AddAvatar(MakeAvatar("Falling", 43, 16.0f, 16.0f, 60.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), false, false, new Vector3(0f, 0f, 0f), 0, false));
            run.Script(GroundHit(26.0f, 0, 0));
            run.Record(
                new Lines("FAIL: NaN position", 2),
                new Lines("off: not supported (in the air / falling)", 1),
                new Lines("flying (gravity off - ground checks N/A)", 0),
                new Lines("PASS: supported, seated on terrain", 0),
                new Lines("PASS: supported, standing on a prim above the terrain", 0),
                new Casts(1));
            AppendRun(cases, calls, run);
        }

        // The three `groundBody` spellings of 831 in one run, inserted in a
        // non-sorted order so a port that sorted, reversed or de-duplicated
        // the list records a different order, and with three id widths so the
        // `,-6` padding of 839 is visible on each. The first is the terrain
        // with a valid handle, the second is neither the terrain nor valid
        // (`none`), the third is the terrain with an invalid handle, which
        // 831's first arm still calls terrain. Every avatar is supported at
        // dZ 0.0, so 834 answers all three and the ground body spelling is
        // the only difference on line 840.
        {
            var run = new Run("ground-body-forms");
            run.AddAvatar(MakeAvatar("MikeTerrain", 4200, 128.5f, 256.25f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(0.0f, 0.0f, 0.0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.AddAvatar(MakeAvatar("NoneBody", 7, 64.0f, 32.5f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(0.0f, 0.0f, 0.0f), true, false, new Vector3(0f, 0f, 1f), 0, false));
            run.AddAvatar(MakeAvatar("OscarInvalid", 900, 12.0f, 12.0f, 26.75f, UnitStandSize, 0.25f, false,
                new Vector3(0.0f, 0.0f, 0.0f), true, false, new Vector3(0f, 0f, 1f), 0, true));
            run.Script(GroundHit(26.0f, 1201, 4200));
            run.Script(GroundHit(26.0f, 0, 0));
            run.Script(GroundHit(25.5f, 0, 0));
            run.Record(
                new Present("groundBody=terrain(1201)"),
                new Present("groundBody=none"),
                new Present("groundBody=terrain(0)"),
                new Present("id=4200  "),
                new Present("id=7     "),
                new Present("id=900   "),
                new Present("feetOffset=0.250"),
                new Casts(3),
                new Order("MikeTerrain", "NoneBody", "OscarInvalid"));
            AppendRun(cases, calls, run);
        }

        // The stamp belongs to the root prompt (686-687). A console scoped to
        // this region gets the same handler text without it.
        {
            var run = new Run("region-scoped", regionScoped: true);
            run.AddAvatar(MakeAvatar("PapaScoped", 15, 96.0f, 96.0f, 27.0f, UnitStandSize, 0f, false,
                new Vector3(0f, 0f, 0f), true, false, new Vector3(0f, 0f, 1f), 1201, true));
            run.Script(GroundHit(26.0f, 1201, 15));
            run.Record(
                new Present("PASS: supported, seated on terrain"),
                new Absent("--- region '"));
            AppendRun(cases, calls, run);
        }

        return new Texts(calls.ToString(), Format(cases));
    }

    static void Header(StringBuilder calls)
    {
        foreach (string line in FormatHeader())
            calls.Append(line).Append('\n');
    }

    static string[] FormatHeader() =>
    [
        "format 1",
        "source JoltScene.cs 811-845",
        "dispatch JoltScene.cs 665-687",
        "dispatch JoltScene.cs 727-730",
        "step " + Step.ToString(CultureInfo.InvariantCulture),
        "region " + Region,
        "filter Terrain",
        "origin Z " + Hex(CastOriginZ),
        "max " + Hex(CastMax),
    ];

    /// <summary>
    /// One scripted avatar: the nine constructor arguments
    /// (JoltCharacter.cs 93-101) and the six drained fields the handler reads
    /// (188-194, surfaced at 80-86).
    /// </summary>
    internal sealed record Avatar(
        string Name,
        uint LocalId,
        Vector3 Position,
        Vector3 Size,
        float FeetOffset,
        bool Flying,
        Vector3 Velocity,
        bool Supported,
        bool Sliding,
        Vector3 GroundNormal,
        uint GroundBody,
        bool GroundIsTerrain);

    static Avatar MakeAvatar(
        string name,
        uint localId,
        float x,
        float y,
        float z,
        Vector3 size,
        float feetOffset,
        bool flying,
        Vector3 velocity,
        bool supported,
        bool sliding,
        Vector3 groundNormal,
        uint groundBody,
        bool groundIsTerrain)
        => new(
            name,
            localId,
            new Vector3(x, y, z),
            size,
            feetOffset,
            flying,
            velocity,
            supported,
            sliding,
            groundNormal,
            groundBody,
            groundIsTerrain);

    /// <summary>
    /// One claim about a recorded body. The oracle states what each case is
    /// there to pin and stops when the pinned handler's own text does not
    /// carry it, so a case cannot quietly stop discriminating.
    /// </summary>
    internal abstract record Claim
    {
        internal abstract void Check(string body, string caseName);
    }

    sealed record Present(string Needle) : Claim
    {
        internal override void Check(string body, string caseName)
        {
            if (!body.Contains(Needle, StringComparison.Ordinal))
                throw new InvalidOperationException(
                    $"case {caseName} does not carry {Needle}: {body}");
        }
    }

    sealed record Absent(string Needle) : Claim
    {
        internal override void Check(string body, string caseName)
        {
            if (body.Contains(Needle, StringComparison.Ordinal))
                throw new InvalidOperationException(
                    $"case {caseName} carries {Needle}, which its order claim forbids: {body}");
        }
    }

    /// <summary>
    /// The recorded text carries the needle exactly this many times, so a case
    /// can say how many avatars reached an arm and not only that one did.
    /// </summary>
    sealed record Lines(string Needle, int Count) : Claim
    {
        internal override void Check(string body, string caseName)
        {
            int found = 0;
            int at = 0;
            while (at < body.Length)
            {
                int next = body.IndexOf(Needle, at, StringComparison.Ordinal);
                if (next < 0)
                    break;
                found++;
                at = next + Needle.Length;
            }
            if (found != Count)
                throw new InvalidOperationException(
                    $"case {caseName} carries {Needle} {found} time(s), not {Count}: {body}");
        }
    }

    /// <summary>The run cast exactly this many terrain rays.</summary>
    sealed record Casts(int Count) : Claim
    {
        internal override void Check(string body, string caseName)
        {
            throw new InvalidOperationException($"case {caseName}: the cast count is checked after the run");
        }
    }

    /// <summary>
    /// The handler printed the avatars in this order. Checked against the
    /// recorded text, not against the run's own insertion list, so a handler
    /// that reported another order fails the case that wrote this claim.
    /// </summary>
    sealed record Order(params string[] Names) : Claim
    {
        internal override void Check(string body, string caseName)
        {
            throw new InvalidOperationException($"case {caseName}: the order is checked after the run");
        }
    }

    /// <summary>The run cast nothing at all.</summary>
    sealed record NoCast() : Claim
    {
        internal override void Check(string body, string caseName)
        {
            throw new InvalidOperationException($"case {caseName}: the cast count is checked after the run");
        }
    }

    internal readonly record struct Case(string Name, string Body);

    /// <summary>
    /// One recorded run: a scene, the avatars it holds, an optional scripted
    /// backend, and the console text the pinned handler spoke.
    /// </summary>
    sealed class Run
    {
        internal string Name;
        internal bool BackendNull;
        internal bool RegionScoped;
        internal string Body = string.Empty;
        internal JoltScene Jolt;
        internal Scene OpenSim;
        internal CapturingConsole Console = new();
        internal RecordingBackend Backend;

        /// <summary>
        /// The one backend the run's character constructors use. It answers a
        /// distinct handle per character, which is what `_avatars` is keyed by
        /// (JoltScene.cs 1097-1098); a backend per avatar would answer the
        /// same handle 1 every time and collapse the avatars into one entry.
        /// It is not the scene's backend, so its scripts and its log stay
        /// separate from the terrain cast the handler makes.
        /// </summary>
        internal RecordingBackend Characters = new() { RecordManyCharacters = true };
        internal readonly List<Avatar> Inserted = new();
        internal readonly List<(uint Key, object Character, Avatar Avatar)> Entries = new();

        internal Run(string name, bool backendNull = false, bool regionScoped = false)
        {
            Name = name;
            BackendNull = backendNull;
            RegionScoped = regionScoped;
            Jolt = NewScene();
            OpenSim = OpenQuiet(SceneName(name));
            SetScene(Jolt, OpenSim);
            SetLong(Jolt, "_stepCount", Step);
            Backend = new RecordingBackend { RecordAvatarGround = true };
            if (!backendNull)
                SetBackend(Jolt, Backend);
        }

        /// <summary>
        /// Builds one real JoltCharacter through the pin's constructor and
        /// puts it in `_avatars` under the handle the run's character backend
        /// answered, as JoltScene.cs 1097-1098 does.
        /// </summary>
        internal void AddAvatar(Avatar avatar)
        {
            object character = CharacterConstructor().Invoke(
                [
                    Jolt, Characters, avatar.LocalId, avatar.Name, avatar.Position, avatar.Size,
                    avatar.FeetOffset, avatar.Flying, false,
                ]);
            SetField(character, "_velocity", avatar.Velocity);
            SetField(character, "_isSupported", avatar.Supported);
            SetField(character, "_isSliding", avatar.Sliding);
            SetField(character, "_groundNormal", avatar.GroundNormal);
            SetField(character, "_groundBody", new BodyId(avatar.GroundBody));
            SetField(character, "_groundIsTerrain", avatar.GroundIsTerrain);

            CharacterId handle = (CharacterId)ReadField(character, "_character")!;
            if (!handle.IsValid)
                throw new InvalidOperationException(
                    $"the backend answered an invalid character handle for {avatar.Name}");
            IDictionary avatars = Avatars();
            if (avatars.Contains(handle.Value))
                throw new InvalidOperationException(
                    $"two avatars answered the character handle {handle.Value}; the recording keys `_avatars` by it");
            avatars[handle.Value] = character;
            Inserted.Add(avatar);
            Entries.Add((handle.Value, character, avatar));
        }

        internal void Script(RayHit hit) => Backend.AvatarGroundScripts.Add(hit);

        internal void ScriptMiss() => Backend.AvatarGroundScripts.Add(null);

        /// <summary>
        /// Speaks `jolt avatarstatus`, checks every claim against the text the
        /// pinned handler spoke, and returns it. The avatars and the scripts
        /// must be set before this runs.
        /// </summary>
        internal string Record(params Claim[] claims)
        {
            if (RegionScoped)
                Console.Scene = OpenSim;
            MainConsole.Instance = Console;
            Console.Clear();
            MethodInfo method = typeof(JoltScene).GetMethod(
                "HandleJoltConsole", BindingFlags.Instance | BindingFlags.NonPublic)
                ?? throw new InvalidOperationException("HandleJoltConsole was not found");
            method.Invoke(Jolt, new object[] { "Physics", new[] { "jolt", "avatarstatus" } });
            Body = string.Join("\n", Console.Lines);

            foreach (Claim claim in claims)
            {
                switch (claim)
                {
                    case Present present:
                        present.Check(Body, Name);
                        break;
                    case Absent absent:
                        absent.Check(Body, Name);
                        break;
                    case Lines lines:
                        lines.Check(Body, Name);
                        break;
                    case Casts casts when casts.Count == Backend.AvatarGroundLog.Count / 2:
                        break;
                    case NoCast when Backend.AvatarGroundLog.Count == 0:
                        break;
                    case Order order when Reported().SequenceEqual(order.Names):
                        break;
                    default:
                        throw new InvalidOperationException(
                            $"case {Name}: claim {claim} does not hold; {Describe()}");
                }
            }
            return Body;
        }

        string Describe()
            => $"cast log has {Backend.AvatarGroundLog.Count} line(s), the run added "
               + $"{string.Join(", ", Names())} and the handler printed "
               + $"{string.Join(", ", Reported())}";

        /// <summary>
        /// The names this run added, in insertion order. Bookkeeping, and the
        /// list every claim in a case is written from, so an `Order` claim
        /// compared against it could never disagree with the report.
        /// </summary>
        List<string> Names()
        {
            var names = new List<string>();
            foreach ((uint key, object character, Avatar avatar) in Entries)
                names.Add(avatar.Name);
            return names;
        }

        /// <summary>
        /// The names the pinned handler printed, in the order it printed them:
        /// one per `  id=` line, between the opening quote and the `' pos=(`
        /// that follows the name. The boundary is that suffix and not the next
        /// quote, so an apostrophe inside a name cannot misplace it. This is the
        /// order the port has to keep, and reading it back out of the recorded
        /// text is the only way an `Order` claim can fail.
        /// </summary>
        List<string> Reported()
        {
            var names = new List<string>();
            foreach (string line in Body.Split('\n'))
            {
                if (!line.StartsWith("  id=", StringComparison.Ordinal))
                    continue;
                int open = line.IndexOf('\'');
                int close = line.IndexOf("' pos=(", StringComparison.Ordinal);
                if (open < 0 || close <= open)
                    throw new InvalidOperationException(
                        $"case {Name}: an id line carries no quoted name: {line}");
                names.Add(line[(open + 1)..close]);
            }
            return names;
        }

        /// <summary>
        /// The avatars in the order the pin's dictionary enumerated them, and
        /// a stop if that is not the order this run added them: the recording
        /// names the order the handler reports, so a run whose insertion order
        /// the dictionary reordered would record a case that proves nothing
        /// about the order the port must keep.
        /// </summary>
        internal List<Avatar> Enumerated()
        {
            var byKey = new Dictionary<uint, Avatar>();
            foreach ((uint key, object character, Avatar avatar) in Entries)
                byKey[key] = avatar;
            var walked = new List<Avatar>();
            foreach (DictionaryEntry entry in Avatars())
            {
                uint key = (uint)entry.Key;
                if (!byKey.TryGetValue(key, out Avatar avatar))
                    throw new InvalidOperationException(
                        $"the scene enumerated character {key}, which this run did not add");
                walked.Add(avatar);
            }
            if (walked.Count != Inserted.Count)
                throw new InvalidOperationException(
                    $"the dictionary enumerated {walked.Count} avatar(s); this run added {Inserted.Count}");
            for (int index = 0; index < walked.Count; index++)
            {
                if (walked[index].Name != Inserted[index].Name)
                    throw new InvalidOperationException(
                        $"the dictionary enumerated {walked[index].Name} before {Inserted[index].Name}; "
                        + "the recording names the order the pin reports, so the run adds them in that order");
            }
            return walked;
        }

        IDictionary Avatars()
            => (IDictionary)typeof(JoltScene)
                .GetField("_avatars", BindingFlags.Instance | BindingFlags.NonPublic)!
                .GetValue(Jolt)!;
    }

    static void AppendRun(List<Case> cases, StringBuilder calls, Run run)
    {
        // The recorded body, after every claim held: the case list is
        // built here so a run whose claims failed never reaches it.
        cases.Add(new Case(run.Name, run.Body));
        calls.Append("case ").Append(run.Name).Append('\n');
        calls.Append("console ").Append(run.RegionScoped ? "region" : "root").Append('\n');
        List<Avatar> walked = run.Enumerated();
        if (walked.Count == 0)
            calls.Append("avatar none\n");
        else
            foreach ((uint key, object character, Avatar avatar) in run.Entries)
                calls.Append(AvatarLine(character, avatar));
        if (run.BackendNull)
        {
            // The avatars are still listed: the dispatch answers before the
            // handler, so the recording says what the scene held when the
            // null backend was read.
            calls.Append("backend none\n");
            return;
        }
        calls.Append("backend scripted\n");
        var script = new StringBuilder();
        foreach (RayHit? answer in run.Backend.AvatarGroundScripts)
        {
            // A hit carries every field the backend's answer line records, so
            // the replay answers with the same hit and logs the same line.
            script.Append(' ');
            script.Append(answer is RayHit hit
                ? "hit " + Hex(hit.Point.X) + " " + Hex(hit.Point.Y) + " " + Hex(hit.Point.Z) + " "
                  + hit.Body.Value.ToString(CultureInfo.InvariantCulture) + " "
                  + hit.UserData.ToString(CultureInfo.InvariantCulture) + " " + Hex(hit.Distance)
                : "miss");
        }
        calls.Append("ground script").Append(script).Append('\n');
        foreach (string call in run.Backend.AvatarGroundLog)
            calls.Append("call ").Append(call).Append('\n');
    }

    /// <summary>
    /// One `avatar NAME …` line, in the order the run added it: the name, the
    /// LocalId, the position and velocity as float bits, the three drained
    /// flags, the ground normal, the ground body and its terrain flag, and
    /// the three capsule numbers the pin's own properties report (85-91),
    /// read back rather than recomputed here.
    /// </summary>
    static string AvatarLine(object character, Avatar avatar)
    {
        Vector3 p = (Vector3)ReadProperty(character, "Position")!;
        Vector3 v = (Vector3)ReadProperty(character, "Velocity")!;
        Vector3 n = (Vector3)ReadProperty(character, "GroundNormal")!;
        BodyId ground = (BodyId)ReadField(character, "_groundBody")!;
        // Prefixed as the sensor fixture's presence lines are, so a bare line
        // cannot be mistaken for one of the cast log's.
        return "avatar " + string.Join(
            " ",
            avatar.Name,
            avatar.LocalId.ToString(CultureInfo.InvariantCulture),
            Hex(p.X), Hex(p.Y), Hex(p.Z),
            Hex(v.X), Hex(v.Y), Hex(v.Z),
            Bit(ReadProperty(character, "Flying")),
            Bit(ReadProperty(character, "IsSupported")),
            Bit(ReadProperty(character, "IsSliding")),
            Hex(n.X), Hex(n.Y), Hex(n.Z),
            ground.Value.ToString(CultureInfo.InvariantCulture),
            Bit(ReadProperty(character, "GroundIsTerrain")),
            Hex((float)ReadProperty(character, "CapsuleHalfHeight")!),
            Hex((float)ReadProperty(character, "CapsuleRadius")!),
            Hex((float)ReadProperty(character, "FeetOffset")!)) + "\n";
    }

    static string Format(List<Case> cases)
    {
        var body = new StringBuilder();
        foreach (string line in FormatHeader())
            body.Append(line).Append('\n');
        body.Append("native not_called\n");
        body.Append("clock none\n");
        foreach (Case item in cases)
        {
            byte[] raw = Encoding.UTF8.GetBytes(item.Body);
            body.Append("case ").Append(item.Name).Append(' ')
                .Append(raw.Length.ToString(CultureInfo.InvariantCulture)).Append('\n');
            body.Append(item.Body);
            body.Append('\n');
        }
        string payload = body.ToString();
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(payload)));
        return payload + "digest " + digest + "\n";
    }

    static RayHit GroundHit(float z, uint body, uint userData) => new()
    {
        Body = new BodyId(body),
        UserData = userData,
        ChildUserData = 0,
        Point = new System.Numerics.Vector3(0f, 0f, z),
        Normal = new System.Numerics.Vector3(0f, 0f, 1f),
        Distance = CastOriginZ - z,
    };

    static JoltScene NewScene()
    {
        var scene = new JoltScene();
        typeof(JoltScene).GetProperty("RegionName")!.GetSetMethod(true)!
            .Invoke(scene, new object[] { Region });
        return scene;
    }

    /// <summary>
    /// The scene name one run opens: the case name with every character that
    /// is not a letter or a digit removed, so the name the pin's Scene builds
    /// from it stays an identifier whatever the case is called.
    /// </summary>
    static string SceneName(string name)
    {
        var kept = new StringBuilder("Avatar");
        foreach (char ch in name)
        {
            if (char.IsLetterOrDigit(ch))
                kept.Append(ch);
        }
        return kept.ToString();
    }

    static Scene OpenQuiet(string name)
    {
        Scene scene = PhysicsEnabledOracle.OpenScene(name, false);
        PhysicsEnabledOracle.Quiet(scene);
        return scene;
    }

    static void SetScene(JoltScene jolt, Scene scene)
    {
        typeof(JoltScene).GetField("_scene", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(jolt, scene);
    }

    static void SetBackend(JoltScene jolt, IPhysicsBackend backend)
    {
        typeof(JoltScene).GetField("_backend", BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(jolt, backend);
    }

    static void SetLong(JoltScene jolt, string field, long value)
    {
        typeof(JoltScene).GetField(field, BindingFlags.Instance | BindingFlags.NonPublic)!
            .SetValue(jolt, value);
    }

    static ConstructorInfo CharacterConstructor()
    {
        Type type = typeof(JoltScene).Assembly.GetType("OpenSim.Region.PhysicsModules.Jolt.JoltCharacter", true);
        return type.GetConstructors(BindingFlags.Instance | BindingFlags.NonPublic)
            .Single(ctor => ctor.GetParameters().Length == 9);
    }

    static void SetField(object host, string name, object value)
        => Field(host, name).SetValue(host, value);

    static object? ReadField(object host, string name) => Field(host, name).GetValue(host);

    static FieldInfo Field(object host, string name)
        => host.GetType().GetField(name, BindingFlags.Instance | BindingFlags.NonPublic)
           ?? throw new InvalidOperationException($"{host.GetType().Name}.{name} was not found");

    static object? ReadProperty(object host, string name)
        => host.GetType().GetProperty(name, BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public)
               ?.GetValue(host)
           ?? throw new InvalidOperationException($"{host.GetType().Name}.{name} was not found");

    static string Bit(object? value) => Convert.ToBoolean(value, CultureInfo.InvariantCulture) ? "1" : "0";

    static string Hex(float value) =>
        BitConverter.ToInt32(BitConverter.GetBytes(value), 0).ToString("X8", CultureInfo.InvariantCulture);
}