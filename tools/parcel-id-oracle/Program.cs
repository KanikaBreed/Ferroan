// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Ground truth for Q701a (P5.11a), the cap parcel_id resolution.
//
// The byte packing, the clipped-lookup arithmetic, the lastX/lastY extent walk
// and the region_handle read are copied verbatim from the pin below; the UUID
// rendering and the LLSD XML reply come from the real UtopiaSkye.OpenMetaverse
// 1.2.9 assemblies the pin references, so the recorded bytes are the pinned ones
// and not a Ferroan round trip. The Rust ports assert these values in
// crates/ferroan-scene/src/land_id.rs and crates/ferroan-region/src/parcel_id.rs.
//
//   pin (arithmetic copied from)
//     OpenSim.Framework/Util.cs                BuildFakeParcelID        2484-2495
//     OpenSim.Framework/Util.cs                BytesToUInt64Big         2476-2481
//     OpenSim.Region.CoreModules/World/Land/
//         LandManagementModule.cs              GetLandObjectClippedXY   985-1018
//         LandManagementModule.cs              RemoteParcelRequest      2212-2292
//     OpenSim.Region.CoreModules/World/Land/
//         LandObject.cs                        UpdateGeometryValues     1203-1253
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//
// usage: ParcelIdOracle generate|verify <directory>

using System;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenMetaverse.StructuredData;

const string Pin = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

if (args.Length != 2 || (args[0] != "generate" && args[0] != "verify"))
{
    Console.Error.WriteLine("usage: ParcelIdOracle generate|verify <directory>");
    return 2;
}

string action = args[0];
string directory = Path.GetFullPath(args[1]);

// Verbatim from OpenSim.Framework/Util.cs BuildFakeParcelID(ulong, uint, uint),
// 2484-2495. The 16-byte array is the pin's; UUID renders it below.
static UUID BuildFakeParcelID(ulong regionHandle, uint x, uint y)
{
    byte[] bytes =
    {
        (byte)regionHandle, (byte)(regionHandle >> 8), (byte)(regionHandle >> 16), (byte)(regionHandle >> 24),
        (byte)(regionHandle >> 32), (byte)(regionHandle >> 40), (byte)(regionHandle >> 48), (byte)(regionHandle >> 56),
        (byte)x, (byte)(x >> 8), 0, 0,
        (byte)y, (byte)(y >> 8), 0, 0
    };
    return new UUID(bytes, 0);
}

// Verbatim from OpenSim.Framework/Util.cs BytesToUInt64Big(byte[]), 2476-2481:
// zero when fewer than eight bytes arrive, otherwise the first eight,
// big-endian. LandManagementModule.cs 2227 reads the request's region_handle
// OSDBinary with it, behind the `tmp is OSDBinary` type test at 2223, so a
// wrong-typed element never reaches the cast.
static ulong BytesToUInt64Big(byte[] bytes)
{
    if (bytes.Length < 8) return 0;
    return ((ulong)bytes[0] << 56) | ((ulong)bytes[1] << 48) | ((ulong)bytes[2] << 40) | ((ulong)bytes[3] << 32) |
        ((ulong)bytes[4] << 24) | ((ulong)bytes[5] << 16) | ((ulong)bytes[6] << 8) | (ulong)bytes[7];
}

// Verbatim arithmetic from LandManagementModule.GetLandObjectClippedXY, 985-1018:
// round half to even, clamp to the region, then divide by Constants.LandUnit (4).
// This is the clipped lookup the cap uses; it is distinct from the truncating
// GetLandObject(float, float), which casts toward zero and returns null off-region.
static (int cx, int cy) ClippedCell(float x, float y, int regionSizeX, int regionSizeY)
{
    int avx = (int)MathF.Round(x);
    if (avx < 0)
        avx = 0;
    else
    {
        if (avx >= regionSizeX)
            avx = regionSizeX - 1;
        avx /= 4; // Constants.LandUnit
    }
    int avy = (int)MathF.Round(y);
    if (avy < 0)
        avy = 0;
    else
    {
        if (avy >= regionSizeY)
            avy = regionSizeY - 1;
        avy /= 4;
    }
    return (avx, avy);
}

// Verbatim lastX/lastY walk from LandObject.UpdateGeometryValues, 1203-1253:
// x is the outer loop 0..W, y the inner 0..H, lastX/lastY take the final marked
// cell. A parcel's fake id packs that extent corner, not the click point.
static (int lastX, int lastY) LastCell(bool[,] bitmap, int w, int h)
{
    int lastX = 0, lastY = 0;
    for (int x = 0; x < w; x++)
        for (int y = 0; y < h; y++)
            if (bitmap[x, y])
            {
                lastX = x;
                lastY = y;
            }
    return (lastX, lastY);
}

var sb = new StringBuilder();
sb.Append("# Q701a parcel-id oracle\n");
sb.Append($"# pin {Pin}\n");
sb.Append("# UUID + LLSDxmlEncode2 from UtopiaSkye.OpenMetaverse 1.2.9\n");

// --- 1. synthetic fake ids ---------------------------------------------------
// The three region handles a 256 m, 1000x1001 m and 1024 m region carry, and
// the x/y the cap can be asked for, including the 256 m edge the clipped lookup
// clamps and the truncating lookup would reject.
ulong[] handles =
{
    ((ulong)256 * 256 << 32) | ((ulong)256 * 256),
    ((ulong)1000 * 256 << 32) | ((ulong)1001 * 256),
    ((ulong)1024 * 256 << 32) | ((ulong)1024 * 256),
};
uint[] xs = { 0, 4, 12, 128, 252, 255, 256 };
uint[] ys = { 0, 8, 60, 132, 252, 255 };
foreach (ulong h in handles)
    foreach (uint x in xs)
        foreach (uint y in ys)
        {
            UUID u = BuildFakeParcelID(h, x, y);
            sb.Append(
                $"fake handle={h} x={x} y={y} uuid={u} " +
                $"bytes={BitConverter.ToString(u.GetBytes()).Replace("-", "").ToLowerInvariant()}\n");
        }
sb.Append($"zero uuid={new UUID()}\n");

// --- 2. LLSD reply via the real LLSDxmlEncode2 -------------------------------
// LandManagementModule.RemoteParcelRequest 2286-2290. A resolved id encodes as
// <uuid>text</uuid>; the zero id the cap falls back to encodes as <uuid />.
foreach (UUID pid in new[] { BuildFakeParcelID(handles[0], 4, 8), new UUID() })
{
    var enc = LLSDxmlEncode2.Start();
    LLSDxmlEncode2.AddMap(enc);
    LLSDxmlEncode2.AddElem("parcel_id", pid, enc);
    LLSDxmlEncode2.AddEndMap(enc);
    byte[] buf = LLSDxmlEncode2.EndToBytes(enc);
    sb.Append($"reply {pid} = {Encoding.UTF8.GetString(buf)}\n");
}

// --- 3. clipped lookup cells (256 m region, 64 x 64 cells) -------------------
int[][] pts =
{
    new[] { 0, 0 }, new[] { 255, 255 }, new[] { 256, 256 }, new[] { 300, 5 },
    new[] { -1, 7 }, new[] { 127, 129 }, new[] { 128, 128 },
};
foreach (int[] p in pts)
{
    var (cx, cy) = ClippedCell(p[0], p[1], 256, 256);
    sb.Append($"clip x={p[0]} y={p[1]} cell={cx},{cy}\n");
}

// --- 4. per-parcel extent (lastX/lastY) over sample bitmaps ------------------
// An L plus a stray cell at x=3,y=0 makes the final marked cell (3, 0), so the
// parcel's fake id packs (12, 0), not the shape's bounding box.
bool[,] bm = new bool[4, 4];
for (int y = 1; y <= 3; y++) { bm[1, y] = true; bm[2, y] = true; }
bm[3, 0] = true;
var (lx, ly) = LastCell(bm, 4, 4);
sb.Append($"extent lastX={lx} lastY={ly} fake={BuildFakeParcelID(handles[0], (uint)(lx * 4), (uint)(ly * 4))}\n");
// A plain rectangle x 0..1, y 0..1 packs its far corner (4, 4).
bool[,] rect = new bool[2, 2];
rect[0, 0] = rect[0, 1] = rect[1, 0] = rect[1, 1] = true;
var (rx, ry) = LastCell(rect, 2, 2);
sb.Append($"rect lastX={rx} lastY={ry} fake={BuildFakeParcelID(handles[0], (uint)(rx * 4), (uint)(ry * 4))}\n");

// --- 5. the region_handle read: Util.BytesToUInt64Big -------------------------
// LandManagementModule.cs 2227 reads the request's region_handle OSDBinary with
// Util.BytesToUInt64Big. Each of the three handles above is recorded in both
// directions, because the viewer echoes back a handle the cap packed, and none
// of the three is byte-palindromic: a little-endian reader differs on every
// one. The short inputs answer 0, and the two 11-byte inputs answer from their
// first eight bytes, so a reader that zero-pads on the left, that reads the
// last eight, or that takes the whole array differs on every one of them.
foreach (ulong h in handles)
{
    byte[] big =
    {
        (byte)(h >> 56), (byte)(h >> 48), (byte)(h >> 40), (byte)(h >> 32),
        (byte)(h >> 24), (byte)(h >> 16), (byte)(h >> 8), (byte)h,
    };
    sb.Append(
        $"b2u handle={h} len={big.Length} " +
        $"bytes={BitConverter.ToString(big).Replace("-", "").ToLowerInvariant()} " +
        $"value={BytesToUInt64Big(big)}\n");
}
byte[][] reads =
{
    Array.Empty<byte>(),
    new byte[] { 1, 2, 3, 4, 5, 6, 7 },
    new byte[] { 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00 },
    new byte[] { 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xAA, 0xBB, 0xCC },
    new byte[] { 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B },
};
foreach (byte[] input in reads)
{
    sb.Append(
        $"b2u len={input.Length} " +
        $"bytes={BitConverter.ToString(input).Replace("-", "").ToLowerInvariant()} " +
        $"value={BytesToUInt64Big(input)}\n");
}

byte[] encoded = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false).GetBytes(sb.ToString());
string digest = Convert.ToHexString(SHA256.HashData(encoded)).ToLowerInvariant();
Directory.CreateDirectory(directory);
string casesPath = Path.Combine(directory, "cases.txt");
string digestPath = Path.Combine(directory, "digest.txt");

if (action == "verify")
{
    if (!File.Exists(casesPath) || !File.Exists(digestPath))
    {
        Console.Error.WriteLine("parcel-id fixture is missing");
        return 1;
    }
    byte[] stored = File.ReadAllBytes(casesPath);
    string storedDigest = File.ReadAllText(digestPath).Trim();
    if (!stored.AsSpan().SequenceEqual(encoded) || storedDigest != digest)
    {
        Console.Error.WriteLine($"parcel-id fixture differs: {digest}");
        return 1;
    }
}
else
{
    File.WriteAllBytes(casesPath, encoded);
    File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
}

Console.WriteLine($"parcel-id: {digest}");
return 0;