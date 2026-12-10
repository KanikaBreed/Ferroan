// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Collections;
using System.Collections.Specialized;
using System.Net;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Framework.Capabilities;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.Avatar.AvatarFactory;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;

namespace Ferroan.ViewerBakesOracle;

static class Program
{
    static readonly UUID Agent = new UUID("00000000-0000-0000-0000-000000000001");
    static readonly UUID Session = new UUID("00000000-0000-0000-0000-000000000002");

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: ViewerBakesOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        string directory = Path.GetFullPath(args[1]);
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        TextWriter report = Console.Out;
        try
        {
            Console.SetOut(TextWriter.Null);
            JsonObject document = Capture();
            Console.SetOut(report);
            document["revision"] = args[3];
            string json = document.ToJsonString(new JsonSerializerOptions { WriteIndented = true }) + "\n";
            Directory.CreateDirectory(directory);
            Publish(Path.Combine(directory, "cases.json"), json, args[0]);
            Console.WriteLine("viewer-bakes oracle: " + args[0] + " passed");
            return 0;
        }
        catch (Exception error)
        {
            Console.SetOut(report);
            File.WriteAllText(Path.Combine(AppContext.BaseDirectory, "oracle-error.log"), error.ToString());
            Console.Error.WriteLine("viewer-bakes oracle failed: " + error.GetType().Name + "; details in scratch oracle-error.log");
            return 1;
        }
        finally
        {
            Console.SetOut(report);
        }
    }

    static void Publish(string path, string text, string action)
    {
        if (action == "generate")
            File.WriteAllText(path, text, new UTF8Encoding(false));
        else if (!File.Exists(path) || File.ReadAllText(path) != text)
            throw new InvalidOperationException(Path.GetFileName(path) + " differs from the C# observation");
    }

    static JsonObject Capture()
    {
        using Wire wire = Wire.Open();
        var wearables = new JsonArray
        {
            WearableCase(wire, "defaults", AvatarWearable.DefaultWearables, 0),
            WearableCase(wire, "two-layer-shirt", TwoLayerShirt(), 0),
            WearableCase(wire, "empty", EmptyWearables(), 0),
            WearableCase(wire, "serial-minus-one", AvatarWearable.DefaultWearables, -1),
            AddCase(wire, "nil-item", new[] { (UUID.Zero, Id(1)) }),
            AddCase(wire, "duplicate-item", new[] { (Id(1), Id(2)), (Id(1), Id(3)) }),
            AddCase(wire, "sixth-layer", new[]
            {
                (Id(1), Id(0x11)), (Id(2), Id(0x12)), (Id(3), Id(0x13)),
                (Id(4), Id(0x14)), (Id(5), Id(0x15)), (Id(6), Id(0x16))
            })
        };
        // HandleAgentTextureCached returns before a reply when the agent is not in the scene.
        JsonObject absent = CachedCase(wire, "absent", null, 0, false, new[] { Query(UUID.Zero, 8) });
        wire.Seat();
        var cached = new JsonArray
        {
            CachedCase(wire, "null-cache", null, 0, true, new[] { Query(UUID.Zero, 8) }),
            CachedCase(wire, "match", CacheWith(8, Id(0xc8), Id(0xd8)), 0, true, new[] { Query(Id(0xc8), 8) }),
            CachedCase(wire, "mismatch", CacheWith(8, Id(0xc8), Id(0xd8)), 0, true, new[] { Query(Id(0xe8), 8) }),
            CachedCase(wire, "out-of-range", CacheWith(8, Id(0xc8), Id(0xd8)), 0, true, new[] { Query(UUID.Zero, 255) }),
            absent,
            CachedCase(wire, "serial-minus-four", null, -4, true, new[] { Query(UUID.Zero, 8) })
        };
        return new JsonObject
        {
            ["default_texture"] = AppearanceManager.DEFAULT_AVATAR_TEXTURE.ToString(),
            ["max_bytes"] = 6000000,
            ["wearables"] = wearables,
            ["cached"] = cached,
            ["set_appearance"] = SetAppearance(),
            ["texture_bakes"] = TextureBakes(),
            ["upload"] = Upload(),
            ["validate"] = ValidateCases(),
            ["json_rpc_root"] = JsonRpcRootCases()
        };
    }

    /// <summary>
    /// The `AgentSetAppearance` bake of Q52: the entry a viewer's bake pass
    /// sends, the pinned `AvatarAppearance.SetTextureEntries` conversion of
    /// it, and `GetBakesBytes` of the result, plus the two datagrams
    /// `AgentSetAppearancePacket` encodes to. Ferroan replays
    /// `packet_hex` and `packet_bare_hex` through its circuit and pins its
    /// conversion and its default entry against `incoming_hex` and
    /// `bakes_hex`. Face 8 carries a repeat the conversion drops — it copies
    /// the `TextureID` only — so the recorded wire entry and the recorded
    /// conversion are different bytes and a pass-through would match neither.
    /// Applying the entry a second time pins the unchanged appearance's
    /// `changed` as well.
    ///
    /// `absent_default` and `short_stub` pin the two incoming entries whose
    /// absent faces are *not* `DEFAULT_AVATAR_TEXTURE`: one whose default face
    /// is a real bake id, and one too short to carry a default face at all.
    /// `AbsentFaceFacts` measures what the pinned code does with them — the id
    /// an absent face reads, how many of the 45 faces `SetTextureEntries` then
    /// copies, its return value, and the conversion's `GetBakesBytes` — so a
    /// port that reads an absent face as the global default, or that writes
    /// the `GetBytes` form where the pin reads `GetBakesBytes`, is held to the
    /// C# bytes. On these two entries the two encoders of the same converted
    /// entry disagree (287 bytes against 141 and 87), which is the gap the
    /// review's `GetBakesBytes` FIX closes; the shipped entry above is the one
    /// shape where they coincide, and both are recorded.
    /// </summary>
    static JsonObject SetAppearance()
    {
        UUID def = AppearanceManager.DEFAULT_AVATAR_TEXTURE;
        string[] bakedText =
        {
            "aaaaaaaa-0000-4000-8000-000000000008",
            "aaaaaaaa-0000-4000-8000-000000000009",
            "aaaaaaaa-0000-4000-8000-00000000000a",
            "aaaaaaaa-0000-4000-8000-00000000000b"
        };
        var baked = bakedText.Select(UUID.Parse).ToArray();

        // The entry the viewer's bake pass sends: the default entry with
        // faces 8..=11 carrying the baked ids, as CreateFace and TextureID
        // build it, face 8 with a repeat on top, and its wire bytes.
        var incoming = new Primitive.TextureEntry(def);
        for (int i = 0; i < baked.Length; i++)
        {
            var face = incoming.CreateFace((uint)(8 + i));
            face.TextureID = baked[i];
            if (i == 0)
                face.RepeatU = 2.5f;
        }
        byte[] wire = incoming.GetBytes();

        // The packet a viewer puts on the wire for it, and the same packet
        // with an empty texture entry: a size and slider change with no bake.
        var packet = new AgentSetAppearancePacket();
        // The sequences differ: a viewer numbers its reliable packets, and a
        // circuit reads a repeated sequence as a resend to drop.
        packet.Header.Sequence = 1;
        packet.AgentData.AgentID = Agent;
        packet.AgentData.SessionID = Session;
        packet.AgentData.SerialNum = 1;
        packet.AgentData.Size = new Vector3(0.45f, 0.6f, 1.95f);
        packet.VisualParam = Params();
        packet.WearableData = Wearables(baked);
        packet.ObjectData.TextureEntry = wire;
        string packetHex = OnWire(packet);

        var bare = new AgentSetAppearancePacket();
        bare.Header.Sequence = 2;
        bare.AgentData.AgentID = Agent;
        bare.AgentData.SessionID = Session;
        bare.AgentData.SerialNum = 1;
        bare.AgentData.Size = new Vector3(0.45f, 0.6f, 1.95f);
        bare.VisualParam = Params();
        bare.WearableData = Wearables(baked);
        bare.ObjectData.TextureEntry = new byte[0];
        string bareHex = OnWire(bare);

        // The pinned decision code: a default appearance takes the entry the
        // way AvatarFactoryModule.SetAppearance does, and the stored bytes
        // are GetBakesBytes of the result.
        var appearance = new AvatarAppearance();
        bool changed = appearance.SetTextureEntries(new Primitive.TextureEntry(wire, 0, wire.Length));
        string bakes = Hex(appearance.Texture.GetBakesBytes());
        bool changedAgain = appearance.SetTextureEntries(new Primitive.TextureEntry(wire, 0, wire.Length));
        string bakesAgain = Hex(appearance.Texture.GetBakesBytes());

        var faces = new JsonArray();
        for (int i = 0; i < baked.Length; i++)
        {
            var face = new JsonObject { ["index"] = 8 + i, ["id"] = baked[i].ToString() };
            if (i == 0)
                face["repeat_u"] = 2.5f;
            faces.Add(face);
        }

        // The two incoming entries whose absent faces are *not* the global
        // default, and what the pinned code does with them.
        //
        // `TextureEntry.GetFace(i)` does not report an absent face: it creates
        // one from the entry's own `DefaultTexture`, so the id the loop reads is
        // that default's — not `DEFAULT_AVATAR_TEXTURE` unless the entry's
        // default happens to be. `AbsentFaceFacts` measures exactly that, plus
        // how many of the 45 faces `SetTextureEntries` then copies, which is the
        // whole of the decision a port can get wrong.
        //
        // The recorded bytes are the conversion's `GetBakesBytes`: on these two
        // entries the pin's two encoders of the same converted entry disagree
        // (`GetBakesBytes` 287 bytes, `GetBytes` 141 and 87), the shipped case
        // above is the one shape where they coincide at 136, and Ferroan now
        // stores and sends the `GetBakesBytes` form on all three. See
        // docs/found/Q52.md.
        UUID packedDefault = baked[baked.Length - 1];
        var repacked = new Primitive.TextureEntry(packedDefault);
        for (int i = 0; i < baked.Length; i++)
            repacked.CreateFace((uint)(8 + i)).TextureID = baked[i];
        byte[] repackedWire = repacked.GetBytes();

        // An entry too short to carry a default face. `FromBytes` leaves
        // `DefaultTexture` null for 2 to 15 bytes, `GetFace(i)` then builds
        // every face from a null default and its `TextureID` is `UUID.Zero`,
        // which is not the default either — so C# copies all 45 and reports a
        // change. The stub is the first eight bytes of the entry above;
        // `HandlerAgentSetAppearance` builds an entry past one byte, so this is
        // a payload a viewer can put on the wire.
        byte[] stubWire = new byte[8];
        Array.Copy(wire, stubWire, stubWire.Length);

        // Two entries carrying a *present* face without the TextureID attribute
        // bit: face 8 carries only the colour bit, so the wire carries no id
        // for it and the pinned `TextureID` getter reads the entry's default
        // face through the fallback (`TextureEntry.cs` 525-529).
        // `default_default` is the shape whose default is the global one, so
        // the face reads as "no bake" and the look is left alone;
        // `default_bake` is the shape whose default is a real bake id, so the
        // face reads as that id and every face takes the copy branch. A port
        // that reads the raw field instead of the property writes a zero id
        // where the pin writes the default's.
        var attrDefault = new Primitive.TextureEntry(def);
        attrDefault.CreateFace(8).RGBA = new Color4(0f, 0f, 0f, 1f);
        byte[] attrDefaultWire = attrDefault.GetBytes();

        var attrBake = new Primitive.TextureEntry(packedDefault);
        attrBake.CreateFace(8).RGBA = new Color4(0f, 0f, 0f, 1f);
        byte[] attrBakeWire = attrBake.GetBytes();

        return new JsonObject
        {
            ["default_hex"] = Hex(new Primitive.TextureEntry(def).GetBytes()),
            ["incoming_hex"] = Hex(wire),
            ["baked_faces"] = faces,
            ["packet_hex"] = packetHex,
            ["packet_bare_hex"] = bareHex,
            ["size"] = new JsonArray { 0.45f, 0.6f, 1.95f },
            ["visual_params"] = new JsonArray { 9, 8, 7 },
            ["changed"] = changed,
            ["changed_again"] = changedAgain,
            ["bakes_hex"] = bakes,
            ["bakes_hex_again"] = bakesAgain,
            ["absent_default"] = AbsentFaceFacts(repackedWire),
            ["short_stub"] = AbsentFaceFacts(stubWire),
            ["attribute_bits"] = new JsonObject
            {
                ["default_default"] = AttributeBitFacts(attrDefaultWire),
                ["default_bake"] = AttributeBitFacts(attrBakeWire)
            }
        };
    }

    /// <summary>
    /// What the pinned code does with an incoming entry's absent faces, and
    /// what it keeps of the result. <paramref name="wire"/> is decoded twice,
    /// because <c>TextureEntry.GetFace</c> creates the face it reports: the
    /// first decode answers the id an absent face reads, the second is the
    /// entry <c>SetTextureEntries</c> takes, and <c>copied_faces</c> counts
    /// the faces that run takes the copy branch for by the pinned predicate
    /// (<c>AvatarAppearance.cs</c> 394), on a third decode of the same bytes.
    ///
    /// The bytes are the conversion's <c>GetBakesBytes</c> — the form the
    /// pin broadcasts and re-decodes. <c>changed_again</c> and
    /// <c>bakes_hex_again</c> run the same entry a second time on the
    /// appearance the copy constructor re-decodes to
    /// (<c>AvatarAppearance.cs</c> 276-277), which is the state a stored look
    /// in that form reads as: the baked faces survived the round trip and the
    /// rest did not, so the second run reports a change on the faces the wire
    /// entry does not carry and writes the same bytes back.
    /// <c>stored_faces</c> and <c>stored_default_face_id</c> are that
    /// re-decoded entry read face by face.
    /// </summary>
    static JsonObject AbsentFaceFacts(byte[] wire)
    {
        var probe = new Primitive.TextureEntry(wire, 0, wire.Length);
        string absentId = probe.GetFace(0).TextureID.ToString();
        bool hasDefault = probe.DefaultTexture != null;
        UUID? defaultId = probe.DefaultTexture?.TextureID;

        var appearance = new AvatarAppearance();
        bool changed = appearance.SetTextureEntries(new Primitive.TextureEntry(wire, 0, wire.Length));
        byte[] bakes = appearance.Texture.GetBakesBytes();

        int copied = 0;
        var scan = new Primitive.TextureEntry(wire, 0, wire.Length);
        for (uint i = 0; i < AvatarAppearance.TEXTURE_COUNT; ++i)
        {
            if (!scan.GetFace(i).TextureID.Equals(AppearanceManager.DEFAULT_AVATAR_TEXTURE))
                ++copied;
        }

        // The copy constructor's re-decode of the same conversion, and the
        // second run on it.
        var copy = new AvatarAppearance(appearance);
        bool changedAgain = copy.SetTextureEntries(new Primitive.TextureEntry(wire, 0, wire.Length));
        byte[] bakesAgain = copy.Texture.GetBakesBytes();
        var stored = new Primitive.TextureEntry(bakes, 0, bakes.Length);
        var storedFaces = new JsonArray();
        for (uint i = 0; i < AvatarAppearance.TEXTURE_COUNT; ++i)
        {
            if (stored.FaceTextures[i] != null)
            {
                storedFaces.Add(new JsonObject
                {
                    ["index"] = (int)i,
                    ["id"] = stored.FaceTextures[i].TextureID.ToString()
                });
            }
        }

        return new JsonObject
        {
            ["bytes"] = wire.Length,
            ["incoming_hex"] = Hex(wire),
            ["has_default_face"] = hasDefault,
            ["default_face_id"] = defaultId?.ToString(),
            ["absent_face_id"] = absentId,
            ["copied_faces"] = copied,
            ["changed"] = changed,
            ["bakes_hex"] = Hex(bakes),
            ["changed_again"] = changedAgain,
            ["bakes_hex_again"] = Hex(bakesAgain),
            ["stored_faces"] = storedFaces,
            ["stored_default_face_id"] = stored.DefaultTexture?.TextureID.ToString()
        };
    }

    /// <summary>
    /// What the pinned code does with an incoming entry whose face is
    /// *present* but carries no TextureID attribute bit: the wire carries no
    /// id for it, and the `TextureID` getter reads the entry's default face
    /// through the fallback (<c>TextureEntry.cs</c> 525-529), so the recorded
    /// <c>present_face_id</c> is what <c>GetFace(8).TextureID</c> answers —
    /// the id <c>SetTextureEntries</c>'s first comparison sees. The conversion
    /// then runs as <see cref="AbsentFaceFacts"/> records it: the first
    /// application, the copy constructor's re-decode and the second
    /// application, with the stored bytes the conversion's
    /// <c>GetBakesBytes</c>. Face 8 is baked, so the recorded bytes show what
    /// the face was read as: the global default leaves the look unchanged,
    /// and a real bake id takes the copy branch on every face.
    /// </summary>
    static JsonObject AttributeBitFacts(byte[] wire)
    {
        var probe = new Primitive.TextureEntry(wire, 0, wire.Length);
        string presentId = probe.GetFace(8).TextureID.ToString();
        bool hasDefault = probe.DefaultTexture != null;
        UUID? defaultId = probe.DefaultTexture?.TextureID;

        var appearance = new AvatarAppearance();
        bool changed = appearance.SetTextureEntries(new Primitive.TextureEntry(wire, 0, wire.Length));
        byte[] bakes = appearance.Texture.GetBakesBytes();

        var copy = new AvatarAppearance(appearance);
        bool changedAgain = copy.SetTextureEntries(new Primitive.TextureEntry(wire, 0, wire.Length));
        byte[] bakesAgain = copy.Texture.GetBakesBytes();

        return new JsonObject
        {
            ["bytes"] = wire.Length,
            ["incoming_hex"] = Hex(wire),
            ["face_index"] = 8,
            ["has_default_face"] = hasDefault,
            ["default_face_id"] = defaultId?.ToString(),
            ["present_face_id"] = presentId,
            ["changed"] = changed,
            ["bakes_hex"] = Hex(bakes),
            ["changed_again"] = changedAgain,
            ["bakes_hex_again"] = Hex(bakesAgain)
        };
    }

    /// <summary>
    /// The seven `GetBakesBytes` cases the ferroan-types encoder tests replay.
    /// Each builds the entry the Rust test builds — a `TextureEntry` on the
    /// default below with `CreateFace` per face and the same ids — and records
    /// the pinned encoder's answer, so every byte those tests assert comes from
    /// the pin's assemblies through this oracle and `cargo xtask viewer-bakes
    /// generate` regenerates it. The default is the synthetic id the Rust tests
    /// use, not the grid's `DEFAULT_AVATAR_TEXTURE`: these cases pin the
    /// encoder's shape, while the shipped `set_appearance` entry above pins the
    /// conversion on the pin's own default. The NaN case pins the .NET
    /// `float.NaN` bit pattern on this runtime, `0xffc00000` with the sign bit
    /// set, which the encoder stores as given; the legacy case records the
    /// 21-face pick beside the 45-face one.
    /// </summary>
    static JsonArray TextureBakes()
    {
        UUID def = new UUID("00112233-4455-6677-8899-aabbccddeeff");

        // Faces 8..=11 carrying four different ids, as a viewer's bake entry
        // does: the one shape where the two encoders agree.
        var distinct = new Primitive.TextureEntry(def);
        for (int i = 0; i < 4; i++)
            distinct.CreateFace((uint)(8 + i)).TextureID = Id(8 + i);

        // The four baked faces carry one id and a non-baked pair (0 and 3)
        // another: GetBakesBytes writes each baked face on its own and never
        // the pair, GetBytes groups the run and writes the pair.
        var shared = new Primitive.TextureEntry(def);
        UUID x = Id(0xb);
        for (int i = 0; i < 4; i++)
            shared.CreateFace((uint)(8 + i)).TextureID = x;
        shared.CreateFace(0).TextureID = Id(1);
        shared.CreateFace(3).TextureID = Id(1);

        // One property-driven difference per section, each on its own baked
        // face, and no texture id on any of them: the texture section stays
        // empty and every section below it shows its own write.
        var sections = new Primitive.TextureEntry(def);
        sections.CreateFace(9).RepeatU = 2.5f;
        sections.CreateFace(41).RepeatV = 2.5f;
        sections.CreateFace(10).RGBA = new Color4(0f, 0f, 0f, 1f);
        sections.CreateFace(11).OffsetU = 0.5f;
        sections.CreateFace(42).OffsetV = 0.5f;
        sections.CreateFace(20).Rotation = 90f;
        sections.CreateFace(44).Glow = 0.5f;
        sections.CreateFace(8).Bump = Bumpiness.Darkness;
        sections.CreateFace(19).MediaFlags = true;
        sections.CreateFace(40).MaterialID = Id(7);

        // A NaN repeat is never equal, so the RepeatU section writes it, and
        // the value written is the face's stored bits.
        var nan = new Primitive.TextureEntry(def);
        nan.CreateFace(10).RepeatU = float.NaN;

        // Fewer than 16 bytes leave the default face null, and both encoders
        // answer an empty array.
        var stub = new Primitive.TextureEntry(new byte[8], 0, 8);

        // Faces 44 and 8 carry distinct ids: with 45 faces the full set
        // writes both, 44 first; with 21 the legacy six leave out face 44.
        var legacy = new Primitive.TextureEntry(def);
        legacy.CreateFace(44).TextureID = Id(2);
        legacy.CreateFace(8).TextureID = Id(3);

        // The entry a presence holds before its first bake: no faces, and the
        // two encoders agree at the 64-byte default.
        var bare = new Primitive.TextureEntry(def);

        return new JsonArray
        {
            BakesCase("distinct", distinct),
            BakesCase("shared", shared),
            BakesCase("sections", sections),
            BakesCase("nan", nan),
            BakesCase("null-default", stub),
            new JsonObject
            {
                ["name"] = "legacy",
                ["bakes_hex"] = Hex(legacy.GetBakesBytes(45)),
                ["bytes_hex"] = Hex(legacy.GetBytes()),
                ["bakes_hex_21"] = Hex(legacy.GetBakesBytes(21))
            },
            BakesCase("default-entry", bare)
        };
    }

    static JsonObject BakesCase(string name, Primitive.TextureEntry entry)
    {
        return new JsonObject
        {
            ["name"] = name,
            ["bakes_hex"] = Hex(entry.GetBakesBytes()),
            ["bytes_hex"] = Hex(entry.GetBytes())
        };
    }

    static AgentSetAppearancePacket.VisualParamBlock[] Params() => new[]
    {
        new AgentSetAppearancePacket.VisualParamBlock { ParamValue = 9 },
        new AgentSetAppearancePacket.VisualParamBlock { ParamValue = 8 },
        new AgentSetAppearancePacket.VisualParamBlock { ParamValue = 7 }
    };

    static AgentSetAppearancePacket.WearableDataBlock[] Wearables(UUID[] baked) => baked
        .Select((id, i) => new AgentSetAppearancePacket.WearableDataBlock
        {
            CacheID = id,
            TextureIndex = (byte)(8 + i)
        })
        .ToArray();

    /// <summary>
    /// POSTs with `Content-Type: application/json-rpc` to `/` on a started
    /// `BaseHttpServer` bound to loopback, so `OnRequest`, `HandleRequest`'s
    /// root switch, `HandleJsonRpcRequests` and its exception path all run.
    /// No JSON-RPC method is registered.
    /// </summary>
    static JsonArray JsonRpcRootCases()
    {
        var text = new (string Name, string Body)[]
        {
            ("empty", ""),
            ("whitespace", " \r\n\t"),
            ("line-comment-only", "// c"),
            ("open-block-comment", "/* c"),
            ("slash", "/"),
            ("empty-object", "{}"),
            ("unknown-method", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"no_such_method\",\"params\":{}}"),
            ("no-method", "{\"jsonrpc\":\"2.0\",\"id\":7}"),
            ("version-1", "{\"jsonrpc\":\"1.0\",\"method\":\"m\"}"),
            ("duplicate-key", "{\"a\":1,\"a\":2}"),
            ("empty-key", "{\"\":1}"),
            ("object-trailing", "{} x"),
            ("leading-space-object", "  {}"),
            ("comment-object", "/* c */ {}"),
            ("bad-member", "{\"a\" 1}"),
            ("object-with-array-value", "{\"a\":[1,{\"b\":null}]}"),
            ("open-object", "{"),
            ("empty-array", "[]"),
            ("array-of-object", "[{\"jsonrpc\":\"2.0\",\"method\":\"m\"}]"),
            ("array-of-values", "[true,false,null,-0.5e+3,0,1E2,\"s\",'q',[],{}]"),
            ("array-escapes", "[\"\\u00e9\\n\\/\\'\"]"),
            ("array-short-unicode", "[\"\\u12\"]"),
            ("array-bad-escape", "[\"\\x\"]"),
            ("array-non-ascii", "[\"\u00e9\"]"),
            ("array-comments", "[ /* a */ 1 // b\n ]"),
            ("array-trailing-comma", "[1,]"),
            ("array-leading-comma", "[,]"),
            ("array-colon", "[1:2]"),
            ("array-number-colon", "[1 :2]"),
            ("array-zero-colon", "[0:]"),
            ("array-exponent-sign-only", "[1e+]"),
            ("array-dot", "[1.]"),
            ("array-minus", "[-]"),
            ("array-huge-number", "[99999999999999999999999]"),
            ("unsigned-id", "{\"jsonrpc\":\"2.0\",\"id\":9223372036854775808,\"method\":\"no_such_method\"}"),
            ("ulong-max-id", "{\"jsonrpc\":\"2.0\",\"id\":18446744073709551615,\"method\":\"no_such_method\"}"),
            ("unsigned-in-params", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"no_such_method\",\"params\":{\"a\":[18446744073709551615]}}"),
            ("long-max-id", "{\"jsonrpc\":\"2.0\",\"id\":9223372036854775807,\"method\":\"no_such_method\"}"),
            ("past-ulong-id", "{\"jsonrpc\":\"2.0\",\"id\":18446744073709551616,\"method\":\"no_such_method\"}"),
            ("negative-past-long", "{\"a\":-9223372036854775809}"),
            ("unsigned-real", "{\"a\":9223372036854775808.0}"),
            ("unsigned-exponent", "{\"a\":9223372036854775808e0}"),
            ("unsigned-then-bad-char", "{\"a\":9223372036854775808 x}"),
            ("unsigned-then-number", "{\"a\":9223372036854775808 1 }"),
            ("unsigned-eof", "{\"a\":9223372036854775808"),
            ("unsigned-space-eof", "{\"a\":9223372036854775808 "),
            ("unsigned-then-bad-member", "{\"a\":9223372036854775808,\"b\":}"),
            ("bad-member-then-unsigned", "{\"a\":,\"b\":9223372036854775808}"),
            ("object-trailing-unsigned", "{} 9223372036854775808 "),
            ("array-unclosed-object", "[{]"),
            ("array-key-number", "[{1:2}]"),
            ("array-trailing", "[] x"),
            ("array-trailing-object", "[] {"),
            ("array-trailing-number-eof", "[] 1"),
            ("array-trailing-number-space", "[] 1 "),
            ("array-trailing-zero", "[] 0"),
            ("array-trailing-partial-literal", "[] tr"),
            ("array-trailing-open-string", "[] \"abc"),
            ("array-trailing-open-comment", "[] /* c"),
            ("array-trailing-close", "[]]"),
            ("array-trailing-then-garbage", "[] ] x"),
            ("open-array", "["),
            ("array-eof-in-number", "[1"),
            ("nested-arrays", "[[[]],[[1]]]"),
            ("string", "\"x\""),
            ("empty-string", "\"\""),
            ("number", "1"),
            ("number-space", "1 "),
            ("zero", "0"),
            ("negative", "-2"),
            ("real", "1.5"),
            ("exponent", "2e5"),
            ("big-number", "99999999999999999999999"),
            ("number-then-object", "1{}"),
            ("true", "true"),
            ("false", "false"),
            ("null", "null"),
            ("unterminated-string", "\"x"),
            ("bad-literal", "tru"),
            ("bare-word", "x"),
            ("close-bracket", "]"),
            ("xml", "<?xml version=\"1.0\"?><methodCall/>"),
            ("single-quoted", "'x'"),
            ("bom-object", "\uFEFF{}"),
            ("bom-array", "\uFEFF[]")
        };
        var bytes = new (string Name, byte[] Body)[]
        {
            ("utf16le-bom-array", new byte[] { 0xFF, 0xFE, (byte)'[', 0, (byte)']', 0 }),
            ("utf16be-bom-array", new byte[] { 0xFE, 0xFF, 0, (byte)'[', 0, (byte)']' }),
            ("utf16le-bom-odd-byte", new byte[] { 0xFF, 0xFE, (byte)'[', 0, (byte)']', 0, (byte)' ' }),
            ("utf32le-bom-array", new byte[] { 0xFF, 0xFE, 0, 0, (byte)'[', 0, 0, 0, (byte)']', 0, 0, 0 }),
            ("utf32be-bom-array", new byte[] { 0, 0, 0xFE, 0xFF, 0, 0, 0, (byte)'[', 0, 0, 0, (byte)']' }),
            ("invalid-utf8-in-string", new byte[] { (byte)'[', (byte)'"', 0xC3, (byte)'"', (byte)']' }),
            ("invalid-utf8-outside", new byte[] { (byte)'[', (byte)']', (byte)' ', 0xFF }),
            ("nul-after-array", new byte[] { (byte)'[', (byte)']', 0 })
        };
        var cases = new List<(string Name, byte[] Body, bool Raw)>();
        foreach ((string name, string body) in text)
            cases.Add((name, new UTF8Encoding(false).GetBytes(body), false));
        foreach ((string name, byte[] body) in bytes)
            cases.Add((name, body, true));
        var server = new OracleServer(FreePort()) { ListenIPAddress = IPAddress.Loopback };
        server.Start(false, false);
        try
        {
            using var client = new HttpClient();
            var result = new JsonArray();
            foreach ((string name, byte[] body, bool raw) in cases)
            {
                var content = new ByteArrayContent(body);
                content.Headers.TryAddWithoutValidation("Content-Type", "application/json-rpc");
                using HttpResponseMessage reply = client.PostAsync("http://127.0.0.1:" + server.Port + "/", content)
                    .GetAwaiter().GetResult();
                byte[] answer = reply.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                result.Add(new JsonObject
                {
                    ["name"] = name,
                    [raw ? "body_hex" : "body"] = raw ? Convert.ToHexString(body).ToLowerInvariant() : Encoding.UTF8.GetString(body),
                    ["status"] = (int)reply.StatusCode,
                    ["content_type"] = reply.Content.Headers.ContentType?.ToString(),
                    ["reply"] = Encoding.UTF8.GetString(answer)
                });
            }
            return result;
        }
        finally
        {
            server.Stop();
        }
    }

    static uint FreePort()
    {
        var probe = new System.Net.Sockets.TcpListener(IPAddress.Loopback, 0);
        probe.Start();
        int port = ((IPEndPoint)probe.LocalEndpoint).Port;
        probe.Stop();
        return (uint)port;
    }

    static UUID Id(int tail)
    {
        return new UUID("00000000-0000-4000-8000-" + tail.ToString("x12"));
    }

    static (UUID id, byte index) Query(UUID id, int index)
    {
        return (id, (byte)index);
    }

    static AvatarWearable[] EmptyWearables()
    {
        var wearables = new AvatarWearable[AvatarWearable.LEGACY_VERSION_MAX_WEARABLES];
        for (int i = 0; i < wearables.Length; i++)
            wearables[i] = new AvatarWearable();
        return wearables;
    }

    static AvatarWearable[] TwoLayerShirt()
    {
        AvatarWearable[] wearables = AvatarWearable.DefaultWearables;
        wearables[AvatarWearable.SHIRT].Add(
            new UUID("00000000-0000-0000-0000-000000000010"),
            new UUID("00000000-0000-0000-0000-000000000011"));
        return wearables;
    }

    static WearableCacheItem[] CacheWith(int index, UUID cacheId, UUID textureId)
    {
        WearableCacheItem[] items = WearableCacheItem.GetDefaultCacheItem();
        items[index].CacheId = cacheId;
        items[index].TextureID = textureId;
        return items;
    }

    static JsonObject AddCase(Wire wire, string name, (UUID item, UUID asset)[] adds)
    {
        AvatarWearable[] wearables = EmptyWearables();
        var offered = new JsonArray();
        foreach ((UUID item, UUID asset) in adds)
        {
            wearables[AvatarWearable.SHIRT].Add(item, asset);
            offered.Add(new JsonObject
            {
                ["type"] = AvatarWearable.SHIRT,
                ["item"] = item.ToString(),
                ["asset"] = asset.ToString()
            });
        }
        JsonObject document = WearableCase(wire, name, wearables, 0);
        document["offered"] = offered;
        return document;
    }

    static JsonObject WearableCase(Wire wire, string name, AvatarWearable[] wearables, int serial)
    {
        AgentWearablesUpdatePacket packet = wire.SendWearables(wearables, serial);
        packet.Header.Reliable = true;
        packet.Header.Sequence = 1;
        packet.Header.Zerocoded = true;
        var layers = new JsonArray();
        for (int i = 0; i < wearables.Length; i++)
        {
            for (int j = 0; j < wearables[i].Count; j++)
            {
                WearableItem item = wearables[i][j];
                layers.Add(new JsonObject
                {
                    ["type"] = i,
                    ["item"] = item.ItemID.ToString(),
                    ["asset"] = item.AssetID.ToString()
                });
            }
        }
        return new JsonObject
        {
            ["name"] = name,
            ["agent"] = Agent.ToString(),
            ["session"] = Session.ToString(),
            ["serial"] = serial,
            ["layers"] = layers,
            ["datagram"] = OnWire(packet)
        };
    }

    static JsonObject CachedCase(Wire wire, string name, WearableCacheItem[] cache, int serial, bool present, (UUID id, byte index)[] queries)
    {
        var listed = new JsonArray();
        foreach ((UUID id, byte index) in queries)
        {
            listed.Add(new JsonObject
            {
                ["id"] = id.ToString(),
                ["index"] = index
            });
        }
        JsonObject document = new JsonObject
        {
            ["name"] = name,
            ["agent"] = Agent.ToString(),
            ["session"] = Session.ToString(),
            ["serial"] = serial,
            ["present"] = present,
            ["queries"] = listed
        };
        if (cache == null)
        {
            document["cache"] = null;
        }
        else
        {
            document["cache_len"] = cache.Length;
            var items = new JsonArray();
            for (int i = 0; i < cache.Length; i++)
            {
                if (cache[i].CacheId.IsZero() && cache[i].TextureID.IsZero())
                    continue;
                items.Add(new JsonObject
                {
                    ["index"] = i,
                    ["cache_id"] = cache[i].CacheId.ToString(),
                    ["texture_id"] = cache[i].TextureID.ToString()
                });
            }
            document["cache_items"] = items;
        }
        AgentCachedTextureResponsePacket packet = wire.QueryCached(name, cache, serial, present, queries);
        if (packet == null)
        {
            document["datagram"] = null;
            return document;
        }
        packet.Header.Reliable = true;
        packet.Header.Sequence = 1;
        packet.Header.Zerocoded = true;
        document["datagram"] = OnWire(packet);
        return document;
    }

    static string OnWire(Packet packet)
    {
        byte[] data = packet.ToBytes();
        if ((data[0] & Helpers.MSG_ZEROCODED) == 0)
            return Hex(data);
        byte[] dest = new byte[Math.Max(data.Length * 2 + 16, 64)];
        try
        {
            int length = LLUDPServer.ZeroEncode(data, data.Length, dest);
            if (length <= data.Length)
                return Hex(dest, length);
        }
        catch (IndexOutOfRangeException)
        {
        }
        data[0] = (byte)(data[0] & ~Helpers.MSG_ZEROCODED);
        return Hex(data);
    }

    static string Hex(byte[] data)
    {
        return Hex(data, data.Length);
    }

    static string Hex(byte[] data, int length)
    {
        return Convert.ToHexString(data, 0, length).ToLowerInvariant();
    }

    /// <summary>
    /// The two-stage upload as the region runs it: `UploadBakedTextureModule.RegisterCaps`
    /// with `Cap_UploadBakedTexture = localhost`, the cap's own handler, then the
    /// `SimpleBinaryHandler` it adds, which calls `BakedTextureUploader.process`.
    /// The uploader id and the new asset id are random; they are replaced.
    /// </summary>
    static JsonObject Upload()
    {
        var cases = new JsonArray
        {
            UploadCase("same-address", "POST", "POST", "127.0.0.1", "127.0.0.1", Encoding.UTF8.GetBytes("bake-body")),
            UploadCase("other-address", "POST", "POST", "127.0.0.1", "127.0.0.2", Encoding.UTF8.GetBytes("bake-body")),
            UploadCase("mapped-address", "POST", "POST", "127.0.0.1", "::ffff:127.0.0.1", Encoding.UTF8.GetBytes("bake-body")),
            UploadCase("empty-body", "POST", "POST", "127.0.0.1", "127.0.0.1", Array.Empty<byte>()),
            UploadCase("oversized-body", "POST", "POST", "127.0.0.1", "127.0.0.1", new byte[6000001]),
            UploadCase("limit-body", "POST", "POST", "127.0.0.1", "127.0.0.1", new byte[6000000]),
            UploadCase("get-uploader", "POST", "GET", "127.0.0.1", "127.0.0.1", Encoding.UTF8.GetBytes("bake-body")),
            UploadCase("get-offer", "GET", "POST", "127.0.0.1", "127.0.0.1", Encoding.UTF8.GetBytes("bake-body"))
        };
        JsonObject document = new JsonObject
        {
            ["registration"] = new JsonArray
            {
                Registration("localhost"),
                Registration(""),
                Registration("   "),
                Registration("http://bakes.example:8002/bake")
            },
            ["cases"] = cases,
            ["addresses"] = new JsonArray
            {
                Address("127.0.0.1", "127.0.0.1"),
                Address("127.0.0.1", "127.0.0.2"),
                Address("10.0.0.1", "10.0.0.1"),
                Address("::1", "::1"),
                Address("127.0.0.1", "::1"),
                Address("127.0.0.1", "::ffff:127.0.0.1")
            },
            ["max_bytes"] = 6000000
        };
        return document;
    }

    static readonly FieldInfo CacheField =
        typeof(OpenSim.Region.ClientStack.LindenCaps.UploadBakedTextureModule)
            .GetField("m_assetCache", BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("UploadBakedTextureModule has no m_assetCache");

    static (OpenSim.Region.ClientStack.LindenCaps.UploadBakedTextureModule module, OracleServer server, OpenSim.Framework.Capabilities.Caps caps, BakeCache cache)
        Region(string setting)
    {
        var source = new IniConfigSource();
        source.AddConfig("ClientStack.LindenCaps").Set("Cap_UploadBakedTexture", setting);
        var module = new OpenSim.Region.ClientStack.LindenCaps.UploadBakedTextureModule();
        module.Initialise(source);
        var cache = new BakeCache();
        CacheField.SetValue(module, cache);
        var server = new OracleServer();
        var caps = new OpenSim.Framework.Capabilities.Caps(server, "127.0.0.1", 9000, "/CAPS/oracle/", Agent, "Oracle");
        module.RegisterCaps(Agent, caps);
        return (module, server, caps, cache);
    }

    /// <summary>What `RegisterCaps` grants for one `Cap_UploadBakedTexture` value.</summary>
    static JsonObject Registration(string setting)
    {
        var (_, server, caps, _) = Region(setting);
        Hashtable details = caps.CapsHandlers.GetCapsDetails(false, new List<string> { "UploadBakedTexture" });
        bool local = details.ContainsKey("UploadBakedTexture");
        string path = local ? caps.CapsHandlers.GetCapsLocalPaths()["UploadBakedTexture"] : null;
        caps.ExternalCapsHandlers.TryGetValue("UploadBakedTexture", out string external);
        return new JsonObject
        {
            ["setting"] = setting,
            ["local"] = local,
            ["local_path_is_uuid"] = path != null && path.Length == 37 && path[0] == '/' && UUID.TryParse(path.Substring(1), out _),
            ["listener_has_path"] = path != null && server.Find(path) != null,
            ["external"] = external
        };
    }

    static JsonObject UploadCase(string name, string offerMethod, string uploadMethod, string offerFrom, string uploadFrom, byte[] body)
    {
        var (_, server, caps, cache) = Region("localhost");
        string capPath = caps.CapsHandlers.GetCapsLocalPaths()["UploadBakedTexture"];
        ISimpleStreamHandler offerHandler = server.Find(capPath)
            ?? throw new InvalidOperationException(name + ": the cap path is not on the listener");
        int before = server.Count;
        var offerReply = new TestOSHttpResponse();
        offerHandler.Handle(new PostedBody(offerMethod, capPath, IPAddress.Parse(offerFrom), new MemoryStream()), offerReply);
        var result = new JsonObject
        {
            ["name"] = name,
            ["offer_method"] = offerMethod,
            ["upload_method"] = uploadMethod,
            ["offer_from"] = offerFrom,
            ["upload_from"] = uploadFrom,
            ["body_len"] = body.Length,
            ["body_sha256"] = Convert.ToHexString(SHA256.HashData(body)).ToLowerInvariant(),
            ["offer_status"] = offerReply.StatusCode,
            ["offer_content_type"] = offerReply.ContentType
        };
        if (offerReply.RawBuffer == null)
        {
            result["offer_body"] = null;
            result["uploaders_added"] = server.Count - before;
            return result;
        }
        string offer = Encoding.UTF8.GetString(offerReply.RawBuffer);
        const string open = "<key>uploader</key><string>";
        int at = offer.IndexOf(open, StringComparison.Ordinal) + open.Length;
        string uploader = offer.Substring(at, offer.IndexOf("</string>", at, StringComparison.Ordinal) - at);
        const string prefix = "http://127.0.0.1:9000/";
        if (!uploader.StartsWith(prefix, StringComparison.Ordinal) || !uploader.EndsWith("-BK", StringComparison.Ordinal)
            || !UUID.TryParse(uploader.Substring(prefix.Length, uploader.Length - prefix.Length - 3), out _))
            throw new InvalidOperationException(name + ": uploader URL has another shape: " + uploader);
        string uploaderPath = uploader.Substring(prefix.Length - 1);
        result["offer_body"] = offer.Replace(uploader, "http://127.0.0.1:9000/UPLOADER-BK");
        result["uploaders_added"] = server.Count - before;
        ISimpleStreamHandler binary = server.Find(uploaderPath)
            ?? throw new InvalidOperationException(name + ": the uploader path is not on the listener");
        result["max_data_size"] = ((SimpleBinaryHandler)binary).MaxDataSize;
        var uploadReply = new TestOSHttpResponse();
        binary.Handle(new PostedBody(uploadMethod, uploaderPath, IPAddress.Parse(uploadFrom), new MemoryStream(body)), uploadReply);
        result["upload_status"] = uploadReply.StatusCode;
        result["upload_content_type"] = uploadReply.ContentType;
        result["uploader_kept"] = server.Find(uploaderPath) != null;
        string complete = uploadReply.RawBuffer == null ? null : Encoding.UTF8.GetString(uploadReply.RawBuffer);
        result["cached"] = cache.Cached.Count;
        if (cache.Cached.Count > 1)
            throw new InvalidOperationException(name + ": more than one asset cached");
        if (cache.Cached.Count == 1)
        {
            AssetBase asset = cache.Cached[0];
            string id = asset.ID;
            if (complete == null || !complete.Contains("<string>" + id + "</string>", StringComparison.Ordinal))
                throw new InvalidOperationException(name + ": the completion does not name the cached asset");
            complete = complete.Replace(id, "00000000-0000-0000-0000-00000000ba4e");
            result["asset"] = new JsonObject
            {
                ["name"] = asset.Name,
                ["description"] = asset.Description,
                ["type"] = asset.Type,
                ["temporary"] = asset.Temporary,
                ["local"] = asset.Local,
                ["flags"] = (int)asset.Flags,
                ["creator"] = asset.CreatorID,
                ["data_sha256"] = Convert.ToHexString(SHA256.HashData(asset.Data)).ToLowerInvariant(),
                ["replace"] = cache.Replace[0]
            };
        }
        result["upload_body"] = complete;
        return result;
    }

    /// <summary>A listener that never binds. It exposes its simple handlers by path.</summary>
    sealed class OracleServer : BaseHttpServer
    {
        public OracleServer() : base(9000) { }

        public OracleServer(uint port) : base(port) { }

        public ISimpleStreamHandler Find(string path)
        {
            return m_simpleStreamHandlers.TryGetValue(path, out ISimpleStreamHandler handler) ? handler : null;
        }

        public int Count => m_simpleStreamHandlers.Count;
    }

    /// <summary>The region's asset cache, reduced to the call `process` makes.</summary>
    sealed class BakeCache : IAssetCache
    {
        public readonly List<AssetBase> Cached = new List<AssetBase>();
        public readonly List<bool> Replace = new List<bool>();

        public void Cache(AssetBase asset, bool replace = false)
        {
            Cached.Add(asset);
            Replace.Add(replace);
        }

        public void CacheNegative(string id) => throw new NotSupportedException();
        public bool Get(string id, out AssetBase asset) => throw new NotSupportedException();
        public AssetBase GetCached(string id) => throw new NotSupportedException();
        public bool GetFromMemory(string id, out AssetBase asset) => throw new NotSupportedException();
        public bool Check(string id) => throw new NotSupportedException();
        public void Expire(string id) => throw new NotSupportedException();
        public void Clear() => throw new NotSupportedException();
    }

    static JsonObject Address(string stored, string request)
    {
        return new JsonObject
        {
            ["stored"] = stored,
            ["request"] = request,
            ["equal"] = IPAddress.Parse(stored).Equals(IPAddress.Parse(request))
        };
    }

    static JsonArray ValidateCases()
    {
        Harness cache = Harness.Open(true);
        Harness bare = Harness.Open(false);
        UUID head = Id(0x081);
        UUID aux = Id(0x421);
        UUID hit = Id(0x0a1);
        UUID miss = Id(0x0b1);
        UUID baked = Id(0x0c1);
        UUID skirt = Id(0x131);
        UUID skirtFace = Id(0x132);
        cache.Seed(hit);
        return new JsonArray
        {
            cache.Run(new VInput
            {
                Name = "npc",
                Npc = true,
                RegionBakes = true,
                Faces = new[] { (8, head), (42, aux) }
            }),
            cache.Run(new VInput
            {
                Name = "region-bakes",
                RegionBakes = true,
                Zeros = true,
                Faces = new[] { (8, head), (42, aux) }
            }),
            bare.Run(new VInput
            {
                Name = "no-cache",
                Faces = new[] { (8, head) },
                Zeros = true
            }),
            cache.Run(new VInput
            {
                Name = "null-wearable-cache"
            }),
            cache.Run(new VInput
            {
                Name = "default-face",
                Zeros = true,
                Faces = new[] { (8, AppearanceManager.DEFAULT_AVATAR_TEXTURE) }
            }),
            cache.Run(new VInput
            {
                Name = "fs-junk",
                Zeros = true,
                Faces = new[] { (42, aux) }
            }),
            cache.Run(new VInput
            {
                Name = "cache-hit",
                Zeros = true,
                CacheItems = new[] { (8, hit, hit) },
                Faces = new[] { (8, hit) },
                Seeded = new[] { hit }
            }),
            cache.Run(new VInput
            {
                Name = "cache-miss",
                Zeros = true,
                CacheItems = new[] { (8, miss, miss) },
                Faces = new[] { (8, miss) }
            }),
            cache.Run(new VInput
            {
                Name = "external",
                Zeros = true,
                Faces = new[] { (8, miss) },
                External = new[] { (8, baked, Id(0x0c2), true) }
            }),
            cache.Run(new VInput
            {
                Name = "skirt",
                Zeros = true,
                Faces = new[] { (8, miss), (19, skirtFace) },
                External = new[] { (19, skirt, Id(0x133), false) }
            })
        };
    }

    sealed class VInput
    {
        public string Name;
        public bool Npc;
        public bool RegionBakes;
        public bool Zeros;
        public (int index, UUID texture)[] Faces = Array.Empty<(int, UUID)>();
        public (int index, UUID cache, UUID texture)[] CacheItems = Array.Empty<(int, UUID, UUID)>();
        public UUID[] Seeded = Array.Empty<UUID>();
        public (int index, UUID texture, UUID cache, bool hasAsset)[] External;
    }

    sealed class Harness
    {
        public Scene Scene;
        public ScenePresence Presence;
        public RecordingCache Recorder;
        public bool HasCache;

        public static Harness Open(bool hasCache)
        {
            TestsAssetCache cache = hasCache ? new TestsAssetCache() : null;
            var helpers = new SceneHelpers(cache);
            Scene scene = helpers.SetupScene("viewer-bakes", new UUID("00000000-0000-4000-8000-000000000901"), 1000, 1000);
            var module = new AvatarFactoryModule();
            SceneHelpers.SetupSceneModules(scene, module);
            ScenePresence presence = SceneHelpers.AddScenePresence(scene, new UUID("00000000-0000-4000-8000-0000000000a1"));
            RecordingCache recorder = null;
            if (hasCache)
            {
                recorder = new RecordingCache(cache);
                scene.UnregisterModuleInterface<IAssetCache>(cache);
                scene.RegisterModuleInterface<IAssetCache>(recorder);
            }
            return new Harness { Scene = scene, Presence = presence, Recorder = recorder, HasCache = hasCache };
        }

        public void Seed(UUID id)
        {
            var asset = new AssetBase(id, "Baked Texture", (sbyte)AssetType.Texture, Agent.ToString());
            asset.Data = new byte[] { 1 };
            asset.Temporary = true;
            asset.Local = true;
            Recorder.Inner.Cache(asset);
        }

        public JsonObject Run(VInput input)
        {
            Presence.Appearance.WearableCacheItems = input.Zeros ? WearableCacheItem.GetDefaultCacheItem() : null;
            if (input.Zeros)
            {
                foreach ((int index, UUID cache, UUID texture) in input.CacheItems)
                {
                    Presence.Appearance.WearableCacheItems[index].CacheId = cache;
                    Presence.Appearance.WearableCacheItems[index].TextureID = texture;
                }
            }
            Primitive.TextureEntryFace[] faces = Presence.Appearance.Texture.FaceTextures;
            for (int i = 0; i < faces.Length; i++)
                faces[i] = null;
            foreach ((int index, UUID texture) in input.Faces)
                Presence.Appearance.Texture.CreateFace((uint)index).TextureID = texture;

            IServerSideBakingRegion baking = null;
            if (input.RegionBakes)
            {
                baking = new BakingRegion();
                Scene.RegisterModuleInterface(baking);
            }
            ExternalBakes external = null;
            if (input.External != null)
            {
                var items = new WearableCacheItem[input.External.Length];
                for (int i = 0; i < input.External.Length; i++)
                {
                    (int index, UUID texture, UUID cacheId, bool hasAsset) = input.External[i];
                    AssetBase asset = null;
                    if (hasAsset)
                    {
                        asset = new AssetBase(texture, "Baked Texture", (sbyte)AssetType.Texture, Agent.ToString());
                        asset.Data = new byte[] { 2 };
                        asset.Temporary = true;
                        asset.Local = true;
                    }
                    items[i] = new WearableCacheItem
                    {
                        TextureIndex = (uint)index,
                        TextureID = texture,
                        CacheId = cacheId,
                        TextureAsset = asset
                    };
                }
                external = new ExternalBakes { Items = items };
                Scene.RegisterModuleInterface<IBakedTextureModule>(external);
            }
            if (input.Npc)
                SetNpc(Presence, true);
            if (Recorder != null)
            {
                Recorder.Stored.Clear();
                Recorder.Record = true;
            }
            var factory = new AvatarFactoryModule();
            factory.AddRegion(Scene);
            bool result = false;
            try
            {
                result = factory.ValidateBakedTextureCache(Presence);
            }
            finally
            {
                if (Recorder != null)
                    Recorder.Record = false;
                if (input.Npc)
                    SetNpc(Presence, false);
                if (baking != null)
                    Scene.UnregisterModuleInterface(baking);
                if (external != null)
                    Scene.UnregisterModuleInterface<IBakedTextureModule>(external);
            }
            return Document(input, result);
        }

        JsonObject Document(VInput input, bool result)
        {
            var seeded = new JsonArray();
            foreach (UUID id in input.Seeded)
                seeded.Add(id.ToString());
            var faces = new JsonObject();
            foreach ((int index, UUID texture) in input.Faces)
                faces[index.ToString()] = texture.ToString();
            JsonNode external = null;
            if (input.External != null)
            {
                var list = new JsonArray();
                foreach ((int index, UUID texture, UUID cacheId, bool hasAsset) in input.External)
                {
                    list.Add(new JsonObject
                    {
                        ["index"] = index,
                        ["texture_id"] = texture.ToString(),
                        ["cache_id"] = cacheId.ToString(),
                        ["has_asset"] = hasAsset
                    });
                }
                external = list;
            }
            var stored = new JsonArray();
            if (Recorder != null)
            {
                foreach (string id in Recorder.Stored)
                    stored.Add(id);
            }
            return new JsonObject
            {
                ["name"] = input.Name,
                ["npc"] = input.Npc,
                ["region_bakes"] = input.RegionBakes,
                ["has_cache"] = HasCache,
                ["cached_assets"] = seeded,
                ["wearable_cache"] = input.Zeros ? (JsonNode)JsonValue.Create("zeros") : null,
                ["cache_items"] = CacheOverrides(input),
                ["faces"] = faces,
                ["external"] = external,
                ["result"] = result,
                ["faces_after"] = FaceList(Presence.Appearance.Texture.FaceTextures),
                ["cache_after"] = CacheList(Presence.Appearance.WearableCacheItems),
                ["stored"] = stored
            };
        }

        static JsonArray CacheOverrides(VInput input)
        {
            var items = new JsonArray();
            foreach ((int index, UUID cache, UUID texture) in input.CacheItems)
            {
                items.Add(new JsonObject
                {
                    ["index"] = index,
                    ["cache_id"] = cache.ToString(),
                    ["texture_id"] = texture.ToString()
                });
            }
            return items;
        }
    }

    static void SetNpc(ScenePresence presence, bool value)
    {
        typeof(ScenePresence).GetProperty("IsNPC").GetSetMethod(true).Invoke(presence, new object[] { value });
    }

    static JsonArray FaceList(Primitive.TextureEntryFace[] faces)
    {
        var list = new JsonArray();
        int count = faces == null ? 0 : faces.Length;
        for (int i = 0; i < AvatarAppearance.TEXTURE_COUNT; i++)
        {
            if (i < count && faces[i] != null)
                list.Add(faces[i].TextureID.ToString());
            else
                list.Add((JsonNode)null);
        }
        return list;
    }

    static JsonNode CacheList(WearableCacheItem[] items)
    {
        if (items == null)
            return null;
        var list = new JsonArray();
        foreach (WearableCacheItem item in items)
        {
            list.Add(new JsonObject
            {
                ["cache_id"] = item.CacheId.ToString(),
                ["texture_id"] = item.TextureID.ToString()
            });
        }
        return list;
    }

    sealed class BakingRegion : IServerSideBakingRegion
    {
        public bool ServerSideBakingEnabled => true;
        public int BakedCofVersion(UUID agentId) => 7;
        public bool BakesFor(UUID agentId) => true;
    }

    sealed class ExternalBakes : IBakedTextureModule
    {
        public WearableCacheItem[] Items;
        public WearableCacheItem[] Get(UUID id) => Items;
        public void Store(UUID id) { }
        public void Store(UUID id, WearableCacheItem[] wearableCache) { }
        public void UpdateMeshAvatar(UUID id) { }
    }

    sealed class RecordingCache : IAssetCache
    {
        public readonly TestsAssetCache Inner;
        public readonly List<string> Stored = new List<string>();
        public bool Record;

        public RecordingCache(TestsAssetCache inner)
        {
            Inner = inner;
        }

        public void Cache(AssetBase asset, bool replace = false)
        {
            if (Record && asset != null)
                Stored.Add(asset.ID);
            Inner.Cache(asset, replace);
        }

        public void CacheNegative(string id) => Inner.CacheNegative(id);
        public bool Get(string id, out AssetBase asset) => Inner.Get(id, out asset);
        public AssetBase GetCached(string id) => Inner.GetCached(id);
        public bool GetFromMemory(string id, out AssetBase asset) => Inner.GetFromMemory(id, out asset);
        public bool Check(string id) => Inner.Check(id);
        public void Expire(string id) => Inner.Expire(id);
        public void Clear() => Inner.Clear();
    }

    /// <summary>
    /// One <see cref="LLClientView"/> on a <see cref="TestLLUDPServer"/> that records
    /// packets before they are encoded. The UDP server is never started.
    /// </summary>
    sealed class Wire : IDisposable
    {
        readonly TestLLUDPServer udp;
        readonly LLClientView client;
        readonly Scene scene;
        ScenePresence presence;

        Wire(Scene scene, TestLLUDPServer udp, LLClientView client)
        {
            this.scene = scene;
            this.udp = udp;
            this.client = client;
        }

        public static Wire Open()
        {
            Scene scene = new SceneHelpers().SetupScene();
            TestLLUDPServer udp = ClientStackHelpers.AddUdpServer(scene);
            var remote = new IPEndPoint(IPAddress.Loopback, 999);
            var udpClient = new LLUDPClient(udp, udp.ThrottleRates, udp.Throttle, 1, Agent, remote, 0, 0);
            var session = new AuthenticateResponse { Authorised = true, LoginInfo = new Login() };
            var client = new LLClientView(scene, udp, udpClient, session, Agent, Session, 1);
            return new Wire(scene, udp, client);
        }

        public void Seat()
        {
            presence = SceneHelpers.AddScenePresence(scene, Agent);
        }

        public AgentWearablesUpdatePacket SendWearables(AvatarWearable[] wearables, int serial)
        {
            udp.PacketsSent.Clear();
            client.SendWearables(wearables, serial);
            AgentWearablesUpdatePacket[] sent = udp.PacketsSent.OfType<AgentWearablesUpdatePacket>().ToArray();
            if (sent.Length != 1)
                throw new InvalidOperationException("SendWearables produced " + sent.Length + " packets");
            return sent[0];
        }

        public AgentCachedTextureResponsePacket QueryCached(
            string name, WearableCacheItem[] cache, int serial, bool present, (UUID id, byte index)[] queries)
        {
            if (present && presence == null)
                throw new InvalidOperationException(name + " ran before the agent was seated");
            if (present)
            {
                var appearance = new AvatarAppearance();
                appearance.WearableCacheItems = cache;
                presence.Appearance = appearance;
            }
            var packet = new AgentCachedTexturePacket();
            packet.AgentData.AgentID = Agent;
            packet.AgentData.SessionID = Session;
            packet.AgentData.SerialNum = serial;
            packet.WearableData = new AgentCachedTexturePacket.WearableDataBlock[queries.Length];
            for (int i = 0; i < queries.Length; i++)
            {
                packet.WearableData[i] = new AgentCachedTexturePacket.WearableDataBlock
                {
                    ID = queries[i].id,
                    TextureIndex = queries[i].index
                };
            }
            udp.PacketsSent.Clear();
            client.ProcessInPacket(packet);
            AgentCachedTextureResponsePacket[] sent =
                udp.PacketsSent.OfType<AgentCachedTextureResponsePacket>().ToArray();
            if (!present)
            {
                if (sent.Length != 0)
                    throw new InvalidOperationException(name + " sent a reply with no presence");
                return null;
            }
            if (sent.Length != 1)
                throw new InvalidOperationException(name + " produced " + sent.Length + " cached-texture replies");
            return sent[0];
        }

        public void Dispose()
        {
            try
            {
                client.Close(false, true);
            }
            catch (Exception)
            {
                // The recorded packets are already taken. Closing stops the async packet engine.
            }
        }
    }

    /// <summary>Enough of <see cref="IOSHttpRequest"/> for <see cref="SimpleBinaryHandler.Handle"/>.</summary>
    sealed class PostedBody : IOSHttpRequest
    {
        public PostedBody(string method, string path, IPAddress from, Stream body)
        {
            HttpMethod = method;
            InputStream = body;
            RawUrl = path;
            UriPath = path;
            Url = new Uri("http://127.0.0.1:9000" + path);
            RemoteIPEndPoint = new IPEndPoint(from, 9);
        }

        public string[] AcceptTypes { get; } = Array.Empty<string>();
        public Encoding ContentEncoding { get; } = Encoding.UTF8;
        public long ContentLength => InputStream == null ? 0 : InputStream.Length;
        public long ContentLength64 => ContentLength;
        public string ContentType { get; } = "application/octet-stream";
        public bool HasEntityBody => ContentLength > 0;
        public NameValueCollection Headers { get; } = new NameValueCollection();
        public string HttpMethod { get; }
        public Stream InputStream { get; }
        public bool IsSecured => false;
        public bool KeepAlive => false;
        public NameValueCollection QueryString { get; } = new NameValueCollection();
        public Hashtable Query { get; } = new Hashtable();
        public HashSet<string> QueryFlags { get; } = new HashSet<string>();
        public Dictionary<string, string> QueryAsDictionary { get; } = new Dictionary<string, string>();
        public string RawUrl { get; }
        public IPEndPoint RemoteIPEndPoint { get; }
        public IPEndPoint LocalIPEndPoint { get; } = new IPEndPoint(IPAddress.Loopback, 9000);
        public Uri Url { get; }
        public string UriPath { get; }
        public string UserAgent { get; } = "viewer-bakes-oracle";
        public double ArrivalTS => 0;
    }
}
