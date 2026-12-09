// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The shared mesh-asset cache at the pin: two prims share one asset request
// (JoltScene.cs 2107-2136), a prim removed or changed before the answer is
// skipped (JoltPrim.cs 452-480), a lookup that fails leaves its prims boxes
// and is counted once per asset (2176-2189), and the ten-minute retry window
// (2075, 2078) is exercised on both sides. A tiny mesh and a missing mesher
// result are boxes (1556-1568). The asset bytes recorded here are the bytes
// the Rust replay decodes and cooks.

using System.Globalization;
using System.IO.Compression;
using System.Reflection;
using System.Text;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Jolt;
using OpenSim.Region.PhysicsModules.Jolt.Harness;
using OpenSim.Region.PhysicsModules.SharedBase;

namespace Ferroan.JoltConfigOracle;

static partial class RecordOracle
{
    const long MeshRetryMs = 10 * 60 * 1000;
    const uint MeshFirstId = 7601;
    // JoltScene.BoxFallbackKind (2068), which the oracle cannot name: internal.
    const string MeshBoxKind = "bbox(fallback)";
    const string MeshSmallKind = "box(small mesh)";
    static readonly Vector3 MeshUnit = new(1f, 1f, 1f);
    static readonly Vector3 MeshSmall = new(0.04f, 0.04f, 0.04f);
    static readonly Vector3 MeshEdge = new(0.05f, 0.05f, 0.05f);

    static string MeshCacheText()
    {
        string first = CaptureMeshCache();
        string second = CaptureMeshCache();
        if (!string.Equals(first, second, StringComparison.Ordinal))
            throw new InvalidOperationException("mesh cache recording differed between two reads");
        return first;
    }

    static string CaptureMeshCache()
    {
        ClearMesherCaches();
        byte[] valid = MeshAssetBytes();
        byte[] garbage = { 0xDE, 0xAD, 0xBE, 0xEF };
        var obs = new List<string>();

        // Run one: the region's mesher, the whole cache sequence.
        var requests = new List<UUID>();
        var pending = new Dictionary<UUID, AssetReceivedDelegate>();
        long clock = 1_000;
        var scenario = new Scenario
        {
            Name = "mesh",
            Description = "The shared mesh-asset cache: one request per asset, skip, failure and the retry window.",
            DefaultDuration = _ => 1f / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("mesh scene was not Jolt");
                scene.RequestAssetMethod = (assetId, callback) =>
                {
                    requests.Add(assetId);
                    pending[assetId] = callback;
                };
                FieldInfo clockField = typeof(JoltScene).GetField("MeshAssetClockMs", Inst)
                    ?? throw new InvalidOperationException("MeshAssetClockMs is missing");
                clockField.SetValue(scene, (Func<long>)(() => clock));

                string Waiting(UUID asset)
                {
                    var map = (System.Collections.IDictionary)Member(scene, "_meshAssetWaiting");
                    return map.Contains(asset)
                        ? ((System.Collections.IList)map[asset]).Count.ToString(CultureInfo.InvariantCulture)
                        : "none";
                }
                string Failed(UUID asset)
                {
                    var map = (System.Collections.IDictionary)Member(scene, "_meshAssetFailedAt");
                    return map.Contains(asset)
                        ? ((long)map[asset]).ToString(CultureInfo.InvariantCulture)
                        : "none";
                }
                int Failures() => (int)Member(scene, "MeshAssetFailuresLogged");
                void Fire(UUID asset, byte[] data)
                {
                    if (!pending.TryGetValue(asset, out AssetReceivedDelegate callback))
                        throw new InvalidOperationException("no asset request was made for " + asset);
                    callback(data == null ? null : new AssetBase { FullID = asset, Data = data });
                }

                // Two prims, one asset, one request: the second joins the first.
                UUID u1 = MeshAsset(1);
                PhysicsActor a = run.AddPart(MeshPrim(u1), MeshUnit, new Vector3(100f, 100f, 30f), Quaternion.Identity, true, MeshFirstId);
                obs.Add("case shared");
                obs.Add("obs add_a requests " + requests.Count + " waiting_u1 " + Waiting(u1) + " kind_a " + Kind(a) + " failures " + Failures());
                PhysicsActor b = run.AddPart(MeshPrim(u1), MeshUnit, new Vector3(104f, 100f, 30f), Quaternion.Identity, false, MeshFirstId + 1);
                obs.Add("obs add_b requests " + requests.Count + " waiting_u1 " + Waiting(u1) + " kind_b " + Kind(b) + " failures " + Failures());
                Fire(u1, valid);
                obs.Add("obs fire_valid_u1 requests " + requests.Count + " waiting_u1 " + Waiting(u1) + " kind_a " + Kind(a) + " kind_b " + Kind(b) + " failures " + Failures() + " failed_u1 " + Failed(u1));
                if (Kind(a) == MeshBoxKind || Kind(b) == MeshBoxKind)
                    throw new InvalidOperationException("the shared asset did not cook: " + Kind(a) + " " + Kind(b));

                // One of two waiters is removed before the answer; the other cooks.
                // A lone waiter that is removed leaves the asset without a failure.
                UUID u2 = MeshAsset(2);
                PhysicsActor c = run.AddPart(MeshPrim(u2), MeshUnit, new Vector3(108f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 2);
                obs.Add("case removed");
                obs.Add("obs add_c requests " + requests.Count + " waiting_u2 " + Waiting(u2) + " kind_c " + Kind(c) + " failures " + Failures());
                PhysicsActor d = run.AddPart(MeshPrim(u2), MeshUnit, new Vector3(112f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 3);
                obs.Add("obs add_d requests " + requests.Count + " waiting_u2 " + Waiting(u2) + " kind_d " + Kind(d) + " failures " + Failures());
                run.PhysicsScene.RemovePrim(c);
                Fire(u2, valid);
                obs.Add("obs fire_valid_u2 requests " + requests.Count + " waiting_u2 " + Waiting(u2) + " kind_d " + Kind(d) + " failures " + Failures() + " failed_u2 " + Failed(u2));
                UUID u3 = MeshAsset(3);
                PhysicsActor e = run.AddPart(MeshPrim(u3), MeshUnit, new Vector3(116f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 4);
                obs.Add("obs add_e requests " + requests.Count + " waiting_u3 " + Waiting(u3) + " kind_e " + Kind(e) + " failures " + Failures());
                run.PhysicsScene.RemovePrim(e);
                Fire(u3, valid);
                obs.Add("obs fire_valid_u3 requests " + requests.Count + " waiting_u3 " + Waiting(u3) + " failures " + Failures() + " failed_u3 " + Failed(u3));

                // A waiting prim whose mesh changed before the answer skips it,
                // and its new mesh asks for its own asset.
                UUID u4 = MeshAsset(4);
                UUID u5 = MeshAsset(5);
                PhysicsActor f = run.AddPart(MeshPrim(u4), MeshUnit, new Vector3(120f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 5);
                obs.Add("case changed");
                obs.Add("obs add_f requests " + requests.Count + " waiting_u4 " + Waiting(u4) + " kind_f " + Kind(f) + " failures " + Failures());
                f.Shape = MeshPrim(u5);
                obs.Add("obs set_shape requests " + requests.Count + " waiting_u4 " + Waiting(u4) + " waiting_u5 " + Waiting(u5) + " kind_f " + Kind(f) + " failures " + Failures());
                Fire(u4, valid);
                obs.Add("obs fire_valid_u4 requests " + requests.Count + " waiting_u4 " + Waiting(u4) + " kind_f " + Kind(f) + " failures " + Failures() + " failed_u4 " + Failed(u4));
                if (Kind(f) != MeshBoxKind)
                    throw new InvalidOperationException("the changed prim cooked from the old asset: " + Kind(f));
                Fire(u5, valid);
                obs.Add("obs fire_valid_u5 requests " + requests.Count + " waiting_u5 " + Waiting(u5) + " kind_f " + Kind(f) + " failures " + Failures() + " failed_u5 " + Failed(u5));

                // A lookup that fails leaves its prim a box for ten minutes.
                // One millisecond short of the window it is still blocked; at
                // the window it asks again. The retry fails again: the warning
                // is counted once and the failure's time is the new one. The
                // retry at the next window cooks. j and its success stay after
                // the failures: a successful cook leaves the mesh in the
                // mesher's cache, and any later prim of the same asset and
                // size would take it without asking.
                UUID u6 = MeshAsset(6);
                PhysicsActor g = run.AddPart(MeshPrim(u6), MeshUnit, new Vector3(124f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 6);
                obs.Add("case missing");
                obs.Add("obs add_g requests " + requests.Count + " waiting_u6 " + Waiting(u6) + " kind_g " + Kind(g) + " failures " + Failures());
                Fire(u6, null);
                obs.Add("obs fire_null_u6 requests " + requests.Count + " waiting_u6 " + Waiting(u6) + " kind_g " + Kind(g) + " failures " + Failures() + " failed_u6 " + Failed(u6));
                clock = 1_000 + MeshRetryMs - 1;
                PhysicsActor h = run.AddPart(MeshPrim(u6), MeshUnit, new Vector3(128f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 7);
                obs.Add("obs add_h requests " + requests.Count + " waiting_u6 " + Waiting(u6) + " kind_h " + Kind(h) + " failures " + Failures() + " failed_u6 " + Failed(u6));
                clock = 1_000 + MeshRetryMs;
                PhysicsActor i = run.AddPart(MeshPrim(u6), MeshUnit, new Vector3(132f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 8);
                obs.Add("obs add_i requests " + requests.Count + " waiting_u6 " + Waiting(u6) + " kind_i " + Kind(i) + " failures " + Failures() + " failed_u6 " + Failed(u6));
                Fire(u6, null);
                obs.Add("obs fire_null_u6 requests " + requests.Count + " waiting_u6 " + Waiting(u6) + " kind_i " + Kind(i) + " failures " + Failures() + " failed_u6 " + Failed(u6));
                clock = 1_000 + 2 * MeshRetryMs;
                PhysicsActor j = run.AddPart(MeshPrim(u6), MeshUnit, new Vector3(136f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 9);
                obs.Add("obs add_j requests " + requests.Count + " waiting_u6 " + Waiting(u6) + " kind_j " + Kind(j) + " failures " + Failures() + " failed_u6 " + Failed(u6));
                Fire(u6, valid);
                obs.Add("obs fire_valid_u6 requests " + requests.Count + " waiting_u6 " + Waiting(u6) + " kind_j " + Kind(j) + " failures " + Failures() + " failed_u6 " + Failed(u6));

                // A mesh that cannot be read, and an asset with no data, both
                // fail the asset and leave their prim a box.
                UUID u7 = MeshAsset(7);
                clock = 1_201_100;
                PhysicsActor k = run.AddPart(MeshPrim(u7), MeshUnit, new Vector3(140f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 10);
                obs.Add("case unreadable");
                obs.Add("obs add_k requests " + requests.Count + " waiting_u7 " + Waiting(u7) + " kind_k " + Kind(k) + " failures " + Failures() + " failed_u6 " + Failed(u6));
                Fire(u7, garbage);
                obs.Add("obs fire_garbage_u7 requests " + requests.Count + " waiting_u7 " + Waiting(u7) + " kind_k " + Kind(k) + " failures " + Failures() + " failed_u7 " + Failed(u7));
                UUID u8 = MeshAsset(8);
                clock = 1_201_200;
                PhysicsActor l = run.AddPart(MeshPrim(u8), MeshUnit, new Vector3(144f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 11);
                obs.Add("obs add_l requests " + requests.Count + " waiting_u8 " + Waiting(u8) + " kind_l " + Kind(l) + " failures " + Failures() + " failed_u7 " + Failed(u7));
                Fire(u8, Array.Empty<byte>());
                obs.Add("obs fire_empty_u8 requests " + requests.Count + " waiting_u8 " + Waiting(u8) + " kind_l " + Kind(l) + " failures " + Failures() + " failed_u8 " + Failed(u8));

                // A tiny non-physical mesh is a box and never asks. Exactly at
                // the tiny side it asks. A physical mesh is never boxed for its
                // size.
                UUID u9 = MeshAsset(9);
                PhysicsActor m = run.AddPart(MeshPrim(u9), MeshSmall, new Vector3(148f, 100f, 30f), Quaternion.Identity, false, MeshFirstId + 12);
                obs.Add("case tiny");
                obs.Add("obs add_m requests " + requests.Count + " waiting_u9 " + Waiting(u9) + " kind_m " + Kind(m) + " failures " + Failures());
                UUID u10 = MeshAsset(10);
                PhysicsActor n = run.AddPart(MeshPrim(u10), MeshEdge, new Vector3(152f, 100f, 30f), Quaternion.Identity, false, MeshFirstId + 13);
                obs.Add("obs add_n requests " + requests.Count + " waiting_u10 " + Waiting(u10) + " kind_n " + Kind(n) + " failures " + Failures());
                Fire(u10, valid);
                obs.Add("obs fire_valid_u10 requests " + requests.Count + " waiting_u10 " + Waiting(u10) + " kind_n " + Kind(n) + " failures " + Failures() + " failed_u10 " + Failed(u10));
                UUID u11 = MeshAsset(11);
                PhysicsActor o = run.AddPart(MeshPrim(u11), MeshSmall, new Vector3(156f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 14);
                obs.Add("obs add_o requests " + requests.Count + " waiting_u11 " + Waiting(u11) + " kind_o " + Kind(o) + " failures " + Failures());
                Fire(u11, valid);
                obs.Add("obs fire_valid_u11 requests " + requests.Count + " waiting_u11 " + Waiting(u11) + " kind_o " + Kind(o) + " failures " + Failures() + " failed_u11 " + Failed(u11));

                if (requests.Count != 12)
                    throw new InvalidOperationException("mesh requests were " + requests.Count.ToString(CultureInfo.InvariantCulture));
                if (Failures() != 3)
                    throw new InvalidOperationException("mesh failures were " + Failures().ToString(CultureInfo.InvariantCulture));
                run.Actor = a;
                run.ActorSize = MeshUnit;
            },
        };
        RunResult result = Harness.Run(scenario, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 1f / 11f,
            WarmUpStep = false,
        });
        if (result.PhysicsRateHz != 0)
            throw new InvalidOperationException("mesh physics rate was not 0");

        // Run two: no mesher. A mesh prim is its bounding box and never asks;
        // a tiny mesh is still the small-mesh box.
        requests.Clear();
        pending.Clear();
        var noMesher = new Scenario
        {
            Name = "mesh",
            Description = "The mesh-asset cache without the region's mesher.",
            DefaultDuration = _ => 1f / 11f,
            Setup = run =>
            {
                if (run.PhysicsScene is not JoltScene scene)
                    throw new InvalidOperationException("mesh scene was not Jolt");
                scene.RequestAssetMethod = (assetId, callback) =>
                {
                    requests.Add(assetId);
                    pending[assetId] = callback;
                };
                UUID u12 = MeshAsset(12);
                UUID u13 = MeshAsset(13);
                PhysicsActor p = run.AddPart(MeshPrim(u12), MeshUnit, new Vector3(100f, 100f, 30f), Quaternion.Identity, true, MeshFirstId + 15);
                PhysicsActor q = run.AddPart(MeshPrim(u13), MeshSmall, new Vector3(104f, 100f, 30f), Quaternion.Identity, false, MeshFirstId + 16);
                obs.Add("case no-mesher");
                obs.Add("obs add_p requests " + requests.Count + " kind_p " + Kind(p) + " failures " + (int)Member(scene, "MeshAssetFailuresLogged"));
                obs.Add("obs add_q requests " + requests.Count + " kind_q " + Kind(q) + " failures " + (int)Member(scene, "MeshAssetFailuresLogged"));
                if (Kind(p) != MeshBoxKind || Kind(q) != MeshSmallKind)
                    throw new InvalidOperationException("no-mesher kinds were " + Kind(p) + " " + Kind(q));
                if (requests.Count != 0)
                    throw new InvalidOperationException("no-mesher requests were " + requests.Count.ToString(CultureInfo.InvariantCulture));
                run.Actor = p;
                run.ActorSize = MeshUnit;
            },
        };
        RunResult second = Harness.Run(noMesher, new HarnessOptions
        {
            RateHz = 11.0,
            PhysicsRateHz = 0.0,
            Duration = 1f / 11f,
            WarmUpStep = false,
            RegionMesher = false,
        });
        if (second.PhysicsRateHz != 0)
            throw new InvalidOperationException("no-mesher physics rate was not 0");

        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("channel harness\n");
        text.Append("scenario mesh\n");
        text.Append("baseline ").Append(Baseline).Append('\n');
        text.Append("source_request JoltScene.cs 2107-2136\n");
        text.Append("source_received JoltScene.cs 2140-2174\n");
        text.Append("source_failed JoltScene.cs 2176-2189\n");
        text.Append("source_wants JoltScene.cs 2101-2103\n");
        text.Append("source_is_mesh JoltScene.cs 2089-2090\n");
        text.Append("source_is_sculpt JoltScene.cs 2097-2098\n");
        text.Append("source_retry JoltScene.cs 2075\n");
        text.Append("source_clock JoltScene.cs 2078\n");
        text.Append("source_counter JoltScene.cs 2081-2082\n");
        text.Append("source_arrival JoltPrim.cs 444-449\n");
        text.Append("source_cook_arrived JoltPrim.cs 452-480\n");
        text.Append("source_small JoltScene.cs 1556-1562\n");
        text.Append("source_nomesher JoltScene.cs 1563-1568\n");
        text.Append("source_remove JoltScene.cs 1134-1142\n");
        text.Append("source_shape_set JoltPrim.cs 1155-1164\n");
        text.Append("rate_hz 11\n");
        text.Append("physics_rate_hz 0\n");
        text.Append("reads 2\n");
        text.Append("retry_ms ").Append(MeshRetryMs.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("mesher Meshmerizer\n");
        text.Append("mesher_off none\n");
        for (int n = 1; n <= 13; n++)
            text.Append("asset_u").Append(n.ToString(CultureInfo.InvariantCulture))
               .Append(' ').Append(MeshAssetHex(MeshAsset(n))).Append('\n');
        text.Append("asset_valid ").Append(Convert.ToHexString(valid).ToLowerInvariant()).Append('\n');
        text.Append("asset_valid_sha ").Append(HashBytes(valid).ToLowerInvariant()).Append('\n');
        text.Append("asset_garbage ").Append(Convert.ToHexString(garbage).ToLowerInvariant()).Append('\n');
        text.Append("asset_garbage_sha ").Append(HashBytes(garbage).ToLowerInvariant()).Append('\n');
        foreach (string line in obs)
            text.Append(line).Append('\n');
        return text.ToString();
    }

    static string Kind(PhysicsActor actor) => (string)Member(actor, "_shapeKind");

    // The mesher's decoded-mesh caches are static: a mesh one run decoded
    // answers the next prim of the same asset and size without an asset
    // request. Each capture starts cold, as a fresh region process does, so
    // the two reads of a recording cannot differ by what an earlier read left
    // behind.
    static void ClearMesherCaches()
    {
        foreach (string name in new[] { "m_uniqueMeshes", "m_uniqueBoundingBoxMeshes", "m_boundingBoxSources" })
        {
            FieldInfo field = RegionMesher.Type.GetField(name, BindingFlags.NonPublic | BindingFlags.Static)
                ?? throw new InvalidOperationException("mesher cache " + name + " is missing");
            field.SetValue(null, Activator.CreateInstance(field.FieldType));
        }
    }

    static PrimitiveBaseShape MeshPrim(UUID texture)
    {
        PrimitiveBaseShape pbs = PrimitiveBaseShape.CreateBox();
        pbs.SculptEntry = true;
        pbs.SculptType = (byte)SculptType.Mesh;
        pbs.SculptTexture = texture;
        return pbs;
    }

    static UUID MeshAsset(int n)
        => new("00000000-0000-0000-0000-" + n.ToString("x12", CultureInfo.InvariantCulture));

    static string MeshAssetHex(UUID asset)
        => Convert.ToHexString(asset.GetBytes()).ToLowerInvariant();

    // One tetrahedron hull and the four triangles of its surface: a physical
    // mesh prim cooks the hull list, a non-physical one the triangles. The
    // hull list is one four-point entry; the positions are the same four
    // corners quantized into the 0..1 domain.
    static byte[] MeshAssetBytes()
    {
        ushort[] corners = { 0, 0, 0, 65535, 0, 0, 0, 65535, 0, 0, 0, 65535 };
        var sub = new OSDMap();
        var domain = new OSDMap();
        domain["Min"] = new Vector3(0f, 0f, 0f);
        domain["Max"] = new Vector3(1f, 1f, 1f);
        sub["PositionDomain"] = domain;
        sub["Position"] = OSD.FromBinary(PackMesh(corners));
        sub["TriangleList"] = OSD.FromBinary(PackMesh(new ushort[] { 0, 1, 2, 0, 1, 3, 0, 2, 3, 1, 2, 3 }));
        var array = new OSDArray();
        array.Add(sub);
        var convex = new OSDMap();
        convex["Min"] = new Vector3(0f, 0f, 0f);
        convex["Max"] = new Vector3(1f, 1f, 1f);
        convex["HullList"] = OSD.FromBinary(new byte[] { 4 });
        convex["Positions"] = OSD.FromBinary(PackMesh(corners));
        return MeshJoin(
            ("physics_shape", MeshCompress(array)),
            ("physics_convex", MeshCompress(convex)));
    }

    static byte[] MeshJoin(params (string Key, byte[] Payload)[] parts)
    {
        var header = new OSDMap();
        int cursor = 0;
        foreach ((string key, byte[] payload) in parts)
        {
            var block = new OSDMap();
            block["offset"] = OSD.FromInteger(cursor);
            block["size"] = OSD.FromInteger(payload.Length);
            header[key] = block;
            cursor += payload.Length;
        }
        byte[] head = OSDParser.SerializeLLSDBinary(header);
        var all = new MemoryStream();
        all.Write(head);
        foreach ((string _, byte[] payload) in parts)
            all.Write(payload);
        return all.ToArray();
    }

    static byte[] MeshCompress(OSD value)
    {
        byte[] raw = OSDParser.SerializeLLSDBinary(value);
        var payload = new MemoryStream();
        payload.WriteByte(0x78);
        payload.WriteByte(0x9C);
        using (var deflate = new DeflateStream(payload, CompressionLevel.Fastest, leaveOpen: true))
            deflate.Write(raw, 0, raw.Length);
        return payload.ToArray();
    }

    static byte[] PackMesh(ushort[] values)
    {
        var bytes = new byte[values.Length * 2];
        for (int i = 0; i < values.Length; i++)
        {
            bytes[i * 2] = (byte)values[i];
            bytes[i * 2 + 1] = (byte)(values[i] >> 8);
        }
        return bytes;
    }
}