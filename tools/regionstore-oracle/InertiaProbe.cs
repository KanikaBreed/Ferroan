// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The inertia probe of P3.86 (Q573), run against the pin named on the command
// line. Three sections, all on standalone groups with no Scene and no physics
// actors - what the probe can build without a physics engine, and all the
// recorded gets cover. The row's computed branch also runs in a real region
// on non-physical prims, which carry static actors whose mass is volume x
// density (JoltPrim.cs 10-12 and 1228-1236 at Pin9, 1444-1453 at Pin10;
// found entry Q573 records the adjudication), so that path is pinned by the
// derived test and the worker-path frame tests instead of a recording; a
// real-actor get recording is the deferred row the review named:
//
//   sets  SceneObjectGroup.SetInertiaData stores the root part's
//         PhysicsInertia (SceneObjectGroup.cs 6573-6590 at Pin10) or nulls it
//         on a negative mass, and does not set HasGroupChanged. The store
//         writes the stored value's ToXml2 or String.Empty
//         (SQLiteSimulationData.cs 2383-2386 at Pin10).
//   xml   PhysicsInertiaData.ToXml2 text and FromXml2 parses of it, of the
//         zero-mass value and of the stored showcase cell, whose missing
//         INERTIA and IROT elements load as zeros.
//   gets  SceneObjectGroup.GetInertiaData on a group whose root has no actor:
//         the computed branch (SceneObjectGroup.cs 6547-6571 at Pin10) sums
//         part masses (zero without actors), takes the mass-weighted part
//         centre (zero when the total is zero, never a division), subtracts
//         the group position and rotates by the conjugate of the root
//         rotation. The physics-flags case proves the branch guard is the
//         conjunction: a physical root with no actor still computes. The five
//         random-root rotations are explicit input literals: the draws a
//         seeded Random(20261209) made when the fixture was first recorded
//         (components uniform in [-2, 2], the position in [-100, 100]),
//         written out because the .NET Random sequence is not guaranteed
//         stable across releases and the fixture must regenerate identically
//         on any SDK. The 5000-rotation comparison of the pin's DLL operator
//         against the matrix-form transcription obb.rs ports re-runs from the
//         repository: RotationCrossCheck.cs, cargo xtask regionstore
//         rotation-crosscheck.
//
// Float fields are little-endian IEEE-754 hex, eight characters, lowercase,
// the convention of fixtures/prim-scale/pin8-scales.txt. The XML text is
// recorded as UTF-8 hex as well as text. Line numbers are Pin10 (develop);
// the same methods sit at 6482 and 6508 at Pin9.

using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;

static class InertiaProbe
{
    const uint Physics = 0x1;

    static readonly Vector3 RowCenter = new(0.25f, 0.5f, 0.75f);
    static readonly Vector3 RowInertia = new(2f, 3f, 4f);
    static readonly Vector4 RowAux = new(0.1f, 0.2f, 0.3f, 0.9f);
    const float RowMass = 500f;

    public static void Run(string pin)
    {
        var root = new JsonObject
        {
            ["pin"] = ShortPin(pin),
            ["conventions"] = "sets and gets record float fields as little-endian IEEE-754 hex, lowercase. "
                + "xml records the UTF-8 bytes of the ToXml2 text as lowercase hex and the text itself. "
                + "A null stored or parsed field is JSON null. group_changed is SceneObjectGroup.HasGroupChanged "
                + "after the call: SetInertiaData does not set it, so a stored override persists at the group's "
                + "next save, not at the set.",
            ["sets"] = Sets(),
            ["xml"] = Xml(),
            ["gets"] = Gets(),
        };
        Console.WriteLine(root.ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
    }

    static JsonArray Sets()
    {
        var cases = new JsonArray
        {
            SetCase("row-values", RowMass, RowCenter, RowInertia, RowAux, null),
            SetCase("showcase", 2.5f, new Vector3(1f, 2f, 3f), Vector3.Zero, Vector4.Zero, null),
            SetCase("zero-mass", 0f, Vector3.Zero, Vector3.Zero, Vector4.Zero, null),
            SetCase("clear-after-set", -1f, Vector3.Zero, Vector3.Zero, Vector4.Zero,
                new PhysicsInertiaData { TotalMass = RowMass, CenterOfMass = RowCenter, Inertia = RowInertia, InertiaRotation = RowAux }),
            SetCase("clear-fresh", -1f, new Vector3(1f, 2f, 3f), new Vector3(4f, 5f, 6f), new Vector4(7f, 8f, 9f, 10f), null),
            SetCase("negative-half", -0.5f, RowCenter, RowInertia, RowAux, null),
            SetCase("overwrite", 2.5f, new Vector3(1f, 2f, 3f), Vector3.Zero, Vector4.Zero,
                new PhysicsInertiaData { TotalMass = RowMass, CenterOfMass = RowCenter, Inertia = RowInertia, InertiaRotation = RowAux }),
        };
        return cases;
    }

    static JsonObject SetCase(string name, float mass, Vector3 center, Vector3 inertia, Vector4 aux, PhysicsInertiaData prior)
    {
        var group = NewGroup(new Vector3(128f, 128f, 25f), Quaternion.Identity, 0);
        if (prior != null)
            group.SetInertiaData(prior.TotalMass, prior.CenterOfMass, prior.Inertia, prior.InertiaRotation);
        bool changedBefore = group.HasGroupChanged;
        group.SetInertiaData(mass, center, inertia, aux);
        PhysicsInertiaData stored = group.RootPart.PhysicsInertia;
        var json = new JsonObject
        {
            ["name"] = name,
            ["input"] = Input(mass, center, inertia, aux),
            ["prior_changed"] = changedBefore,
            ["group_changed"] = group.HasGroupChanged,
            // The cell the store writes (SQLiteSimulationData.cs 2383-2386 at
            // Pin10): the stored value's ToXml2, or String.Empty when nothing
            // is stored.
            ["store_cell"] = stored == null ? string.Empty : stored.ToXml2(),
        };
        json["stored"] = stored == null
            ? null
            : new JsonObject
            {
                ["mass"] = Hex(stored.TotalMass),
                ["center"] = Vec3(stored.CenterOfMass),
                ["inertia"] = Vec3(stored.Inertia),
                ["aux"] = Vec4(stored.InertiaRotation),
            };
        return json;
    }

    static JsonArray Xml()
    {
        var cases = new JsonArray
        {
            ToXmlCase("row-values", RowMass, RowCenter, RowInertia, RowAux),
            ToXmlCase("showcase", 2.5f, new Vector3(1f, 2f, 3f), Vector3.Zero, Vector4.Zero),
            ToXmlCase("zero-mass", 0f, Vector3.Zero, Vector3.Zero, Vector4.Zero),
            FromXmlCase("empty", string.Empty),
            // The showcase cell as objects.db stores it: MASS and CM only. The
            // missing INERTIA and IROT elements load as zeros.
            FromXmlCase("stored-showcase-cell", "<PhysicsInertia><MASS>2.5</MASS><CM><X>1</X><Y>2</Y><Z>3</Z></CM></PhysicsInertia>"),
            // An unknown element is skipped (EReadProcessors reads its outer XML).
            FromXmlCase("unknown-element", "<PhysicsInertia><MASS>3</MASS><BOGUS><A>1</A></BOGUS><CM><X>1</X><Y>2</Y><Z>3</Z></CM></PhysicsInertia>"),
        };
        return cases;
    }

    static JsonObject ToXmlCase(string name, float mass, Vector3 center, Vector3 inertia, Vector4 aux)
    {
        var data = new PhysicsInertiaData { TotalMass = mass, CenterOfMass = center, Inertia = inertia, InertiaRotation = aux };
        string text = data.ToXml2();
        PhysicsInertiaData back = PhysicsInertiaData.FromXml2(text);
        if (back == null)
            throw new InvalidOperationException(name + " ToXml2 did not parse back");
        var json = new JsonObject
        {
            ["name"] = name,
            ["text"] = text,
            ["text_hex"] = HexBytes(Encoding.UTF8.GetBytes(text)),
            ["parsed"] = Parsed(back),
        };
        return json;
    }

    static JsonObject FromXmlCase(string name, string text)
    {
        PhysicsInertiaData parsed = PhysicsInertiaData.FromXml2(text);
        var json = new JsonObject
        {
            ["name"] = name,
            ["text"] = text,
            ["parsed"] = parsed == null ? null : Parsed(parsed),
        };
        return json;
    }

    static JsonArray Gets()
    {
        // 90 degrees about Z, as the constructor stores it after Normalize.
        var z90 = new Quaternion(0f, 0f, 0.70710677f, 0.70710677f);
        var cases = new JsonArray
        {
            GetCase("identity-root", new Vector3(128f, 128f, 25f), Quaternion.Identity, 0, Array.Empty<(Vector3, uint)>()),
            GetCase("z90-root", new Vector3(1f, 2f, 3f), z90, 0, Array.Empty<(Vector3, uint)>()),
            GetCase("unit-arbitrary-root", new Vector3(10f, 20f, 30f), new Quaternion(0.5f, 0.5f, 0.5f, 0.5f), 0, Array.Empty<(Vector3, uint)>()),
            GetCase(
                "linkset-children",
                new Vector3(7f, 8f, 9f),
                z90,
                0,
                new[] { (new Vector3(1f, 0f, 0f), 1u), (new Vector3(0f, 2f, 0f), 1u) }),
            // The branch guard is the conjunction: a physical root with no
            // actor still computes.
            GetCase("physics-flag-no-actor", new Vector3(4f, 5f, 6f), Quaternion.Identity, Physics, Array.Empty<(Vector3, uint)>()),
        };
        // The random-root rotations: explicit literals, the five triples a
        // seeded Random(20261209) drew when the fixture was first recorded
        // (rotation components uniform in [-2, 2], positions in [-100, 100],
        // that draw order), written out so the committed fixture regenerates
        // byte for byte on any SDK: the .NET Random sequence is not guaranteed
        // stable across releases. The part's setter normalizes the quaternion
        // as it stores it.
        (float A, float B, float C, float E, float PX, float PY, float PZ)[] randomRoots =
        {
            (-1.1843202f, 1.0112345f, 0.12631598f, -0.46269843f, -72.011894f, 32.944412f, -40.05675f),
            (1.9186046f, 1.6057179f, -0.67194724f, -0.019164382f, -97.91623f, -57.329144f, -57.334698f),
            (-1.0092689f, -0.25985512f, 1.3503243f, 1.7626101f, -13.462825f, -27.442234f, 12.353582f),
            (1.8100187f, 1.3150673f, 1.6277741f, 1.7754074f, 85.30951f, 11.244203f, -88.57969f),
            (1.1491928f, -1.7256049f, 0.27424958f, -1.4871075f, -94.96939f, -73.766716f, 42.63906f),
        };
        for (int i = 0; i < randomRoots.Length; i++)
        {
            (float A, float B, float C, float E, float PX, float PY, float PZ) root = randomRoots[i];
            cases.Add(
                GetCase(
                    $"random-root-{i + 1}",
                    new Vector3(root.PX, root.PY, root.PZ),
                    new Quaternion(root.A, root.B, root.C, root.E),
                    0,
                    Array.Empty<(Vector3, uint)>()));
        }
        return cases;
    }

    static JsonObject GetCase(string name, Vector3 position, Quaternion rotation, uint flags, (Vector3 offset, uint parentID)[] children)
    {
        var group = NewGroup(position, rotation, flags);
        var childJson = new JsonArray();
        foreach ((Vector3 offset, uint parentID) in children)
        {
            var child = new SceneObjectPart(UUID.Random(), PrimitiveBaseShape.CreateBox(), Vector3.Zero, Quaternion.Identity, offset);
            child.ParentID = parentID;
            group.AddPart(child);
            childJson.Add(new JsonObject
            {
                ["offset"] = Vec3(offset),
                ["parent_id"] = parentID.ToString(CultureInfo.InvariantCulture),
            });
        }
        group.GetInertiaData(out float mass, out Vector3 center, out Vector3 inertia, out Vector4 aux);
        return new JsonObject
        {
            ["name"] = name,
            ["root"] = new JsonObject
            {
                ["position"] = Vec3(position),
                // The rotation as the part stores it: the constructor runs the
                // setter, which normalizes.
                ["rotation"] = Vec4(group.RootPart.RotationOffset),
                ["flags"] = ((uint)group.RootPart.Flags).ToString(CultureInfo.InvariantCulture),
            },
            ["children"] = childJson,
            ["result"] = new JsonObject
            {
                ["mass"] = Hex(mass),
                ["center"] = Vec3(center),
                ["inertia"] = Vec3(inertia),
                ["aux"] = Vec4(aux),
            },
        };
    }

    static SceneObjectGroup NewGroup(Vector3 position, Quaternion rotation, uint flags)
    {
        var part = new SceneObjectPart(UUID.Random(), PrimitiveBaseShape.CreateBox(), position, rotation, Vector3.Zero);
        if (flags != 0)
            part.Flags = (PrimFlags)flags;
        return new SceneObjectGroup(part);
    }

    static JsonObject Input(float mass, Vector3 center, Vector3 inertia, Vector4 aux) => new()
    {
        ["mass"] = Hex(mass),
        ["center"] = Vec3(center),
        ["inertia"] = Vec3(inertia),
        ["aux"] = Vec4(aux),
    };

    static JsonObject Parsed(PhysicsInertiaData data) => new()
    {
        ["mass"] = Hex(data.TotalMass),
        ["center"] = Vec3(data.CenterOfMass),
        ["inertia"] = Vec3(data.Inertia),
        ["aux"] = Vec4(data.InertiaRotation),
    };

    static string ShortPin(string pin)
    {
        if (pin.Length < 10)
            throw new ArgumentException("pin is shorter than 10 hex characters");
        string shortPin = pin.Substring(0, 10).ToLowerInvariant();
        foreach (char c in shortPin)
        {
            bool hex = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
            if (!hex)
                throw new ArgumentException("pin is not hex");
        }
        return shortPin;
    }

    static string Hex(float value) => Convert.ToHexString(BitConverter.GetBytes(value)).ToLowerInvariant();

    static JsonArray Vec3(Vector3 value) => new() { Hex(value.X), Hex(value.Y), Hex(value.Z) };

    static JsonArray Vec4(Vector4 value) => new() { Hex(value.X), Hex(value.Y), Hex(value.Z), Hex(value.W) };

    /// The root's stored rotation: a `Quaternion` the setter normalized.
    static JsonArray Vec4(Quaternion value) => new() { Hex(value.X), Hex(value.Y), Hex(value.Z), Hex(value.W) };

    static string HexBytes(byte[] bytes) => Convert.ToHexString(bytes).ToLowerInvariant();
}