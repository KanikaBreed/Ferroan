// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Calls pinned SculptMap and SculptMesh (SculptMap.cs 46-161, SculptMesh.cs
// 275-440 and 580-588, Meshmerizer.cs 669-735). A missing image is the box
// CookPrimShape keeps (JoltScene.cs 1608-1613 and 1271-1275). No body is cooked.

using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.PhysicsModules.Meshing;
using OpenSim.Region.PhysicsModules.SharedBase;
using OpenSim.Region.PhysicsModules.Meshing.PrimMesher;
using SkiaSharp;

namespace Ferroan.JoltConfigOracle;

static class SculptOracle
{
    const int Lod = 32;

    internal static string Capture()
    {
        string first = Read();
        string second = Read();
        if (first != second)
            throw new InvalidOperationException("sculpt capture differed between two reads");
        return first;
    }

    static string Read()
    {
        var sampling = SKSamplingOptions.Default;
        if (sampling.UseCubic || sampling.Filter != SKFilterMode.Nearest || sampling.Mipmap != SKMipmapMode.None)
            throw new InvalidOperationException("SKSamplingOptions.Default is not nearest");
        var text = new StringBuilder();
        text.Append("format 1\n");
        text.Append("method SculptMap\n");
        text.Append("source SculptMap.cs 46-129\n");
        text.Append("source SculptMesh.cs 275-440\n");
        text.Append("source Meshmerizer.cs 669-735\n");
        text.Append("source JoltScene.cs 1608-1613\n");
        text.Append("lod 32\n");
        text.Append("sampling SKSamplingOptions.Default\n");
        text.Append("filter nearest\n");
        text.Append("mipmap none\n");
        text.Append("cubic false\n");
        text.Append("pattern x*17+y*3 y*13+40 x*5+y*7+9\n");
        text.Append("byte_order little-endian\n");
        text.Append("cases 11\n");
        var size = new Vector3(2f, 3f, 4f);
        AppendMesh(text, "small-plane", 8, 8, SculptMesh.SculptType.plane, false, false, size);
        AppendMesh(text, "small-invert", 8, 8, SculptMesh.SculptType.plane, false, true, size);
        AppendMesh(text, "small-mirror", 8, 8, SculptMesh.SculptType.plane, true, false, size);
        AppendMesh(text, "stride-sphere", 64, 64, SculptMesh.SculptType.sphere, false, false, size);
        AppendMesh(text, "resize-torus", 128, 128, SculptMesh.SculptType.torus, false, false, size);
        AppendMesh(text, "resize-plane", 256, 256, SculptMesh.SculptType.plane, false, false, size);
        // 257 is not an integer multiple of the 64-pixel draw. Nearest must
        // follow Skia's pixel-centre floor, not the integer-scale shortcut.
        AppendMesh(text, "fraction-plane", 257, 257, SculptMesh.SculptType.plane, false, false, size);
        // 326×148 draws to 81×37. Column 40 is source 163 when Skia stores
        // the forward scale. Dividing by the destination first is an exact
        // 163 and steps left. The transpose fails on the vertical axis.
        // 934×48 draws to 233×12. Column 116 is source 467.
        AppendMesh(text, "scale-wide", 326, 148, SculptMesh.SculptType.plane, false, false, size);
        AppendMesh(text, "scale-tall", 148, 326, SculptMesh.SculptType.plane, false, false, size);
        AppendMesh(text, "scale-strip", 934, 48, SculptMesh.SculptType.plane, false, false, size);
        AppendMissing(text, size);
        return text.ToString();
    }

    static void AppendMesh(StringBuilder text, string name, int width, int height, SculptMesh.SculptType kind, bool mirror, bool invert, Vector3 size)
    {
        using var bitmap = Bitmap(width, height);
        var sculpt = new SculptMesh(bitmap, kind, Lod, false, mirror, invert);
        sculpt.Scale(size.X, size.Y, size.Z);
        text.Append("case ").Append(name).Append('\n');
        text.Append("width ").Append(width.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("height ").Append(height.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("kind ").Append(KindName(kind)).Append('\n');
        text.Append("mirror ").Append(mirror ? "true" : "false").Append('\n');
        text.Append("invert ").Append(invert ? "true" : "false").Append('\n');
        text.Append("vertex_count ").Append(sculpt.coords.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("face_count ").Append(sculpt.faces.Count.ToString(CultureInfo.InvariantCulture)).Append('\n');
        Coord first = sculpt.coords[0];
        text.Append("first ").Append(Bits(first.X)).Append(' ').Append(Bits(first.Y)).Append(' ').Append(Bits(first.Z)).Append('\n');
        int edge = width <= 32 ? width : 32;
        if (edge >= sculpt.coords.Count)
            throw new InvalidOperationException("sculpt edge is past the first row");
        Coord repeated = sculpt.coords[edge];
        Coord previous = sculpt.coords[edge - 1];
        text.Append("edge ").Append(edge.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(Bits(repeated.X)).Append(' ').Append(Bits(repeated.Y)).Append(' ').Append(Bits(repeated.Z)).Append('\n');
        text.Append("edge_prev ").Append(Bits(previous.X)).Append(' ').Append(Bits(previous.Y)).Append(' ').Append(Bits(previous.Z)).Append('\n');
        Face face = sculpt.faces[0];
        text.Append("face ").Append(face.v1.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(face.v2.ToString(CultureInfo.InvariantCulture)).Append(' ').Append(face.v3.ToString(CultureInfo.InvariantCulture)).Append('\n');
        text.Append("digest ").Append(Digest(sculpt)).Append('\n');
    }

    static void AppendMissing(StringBuilder text, Vector3 size)
    {
        var mesher = new Meshmerizer();
        var shape = new PrimitiveBaseShape();
        shape.SculptEntry = true;
        shape.SculptType = (byte)SculptType.Sphere;
        shape.SculptTexture = UUID.Zero;
        shape.SculptData = Array.Empty<byte>();
        IMesh mesh = mesher.CreateMesh("missing", shape, size, Lod, false, false);
        if (mesh != null)
            throw new InvalidOperationException("missing sculpt image produced a mesh");
        text.Append("case missing\n");
        text.Append("mesh null\n");
        text.Append("kind bbox(fallback)\n");
        text.Append("half ").Append(Bits(size.X * 0.5f)).Append(' ').Append(Bits(size.Y * 0.5f)).Append(' ').Append(Bits(size.Z * 0.5f)).Append('\n');
    }

    static string KindName(SculptMesh.SculptType kind)
    {
        return kind switch
        {
            SculptMesh.SculptType.sphere => "sphere",
            SculptMesh.SculptType.torus => "torus",
            SculptMesh.SculptType.plane => "plane",
            SculptMesh.SculptType.cylinder => "cylinder",
            _ => throw new InvalidOperationException("sculpt kind"),
        };
    }

    static SKBitmap Bitmap(int width, int height)
    {
        var bitmap = new SKBitmap(width, height, SKColorType.Rgba8888, SKAlphaType.Opaque);
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                byte r = (byte)((x * 17 + y * 3) & 255);
                byte g = (byte)((y * 13 + 40) & 255);
                byte b = (byte)((x * 5 + y * 7 + 9) & 255);
                bitmap.SetPixel(x, y, new SKColor(r, g, b, 255));
            }
        }
        return bitmap;
    }

    static string Digest(SculptMesh sculpt)
    {
        var bytes = new List<byte>();
        foreach (Coord coord in sculpt.coords)
        {
            bytes.AddRange(BitConverter.GetBytes(coord.X));
            bytes.AddRange(BitConverter.GetBytes(coord.Y));
            bytes.AddRange(BitConverter.GetBytes(coord.Z));
        }
        foreach (Face face in sculpt.faces)
        {
            bytes.AddRange(BitConverter.GetBytes(face.v1));
            bytes.AddRange(BitConverter.GetBytes(face.v2));
            bytes.AddRange(BitConverter.GetBytes(face.v3));
        }
        return Convert.ToHexString(SHA256.HashData(bytes.ToArray()));
    }

    static string Bits(float value)
    {
        return BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);
    }
}
