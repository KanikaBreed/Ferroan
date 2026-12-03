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
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// The packets are the datagrams ProcessEntityUpdates queues for stored parts.
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs (4996–5525)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Reflection;
using System.Security.Cryptography;
using System.Text.Json;
using OpenMetaverse;
using OpenSim.Data.SQLite;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;

/// <summary>
/// Stored boxes cross <c>MAXPAYLOAD - 200</c> inside Pin9 <c>ProcessEntityUpdates</c>.
/// The parts round-trip through <c>SQLiteSimulationData</c> and are admitted with
/// <c>AddRestoredSceneObject</c>. <c>FlushPrimUpdates</c> calls
/// <c>CreateCompressedUpdateBlockZC</c> before the cut and again on the next packet.
/// </summary>
static class Program
{
    const int PartCount = 24;
    const ulong ExpectedDilation = 65535;
    // Scene.cs:869 replaces the 720000 initializer with a random draw.
    // One below the first committed local id, so admission repeats those ids.
    const int LocalIdBeforeParts = 846599899;
    static readonly UUID RegionId = new("71000000-0000-4000-8000-000000000001");
    static readonly UUID AgentId = new("71000000-0000-4000-8000-0000000000aa");
    static readonly UUID SessionId = new("71000000-0000-4000-8000-0000000000bb");

    static int Main(string[] args)
    {
        var writing = false;
        var revision = "";
        var fixtures = "";
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] == "generate")
                writing = true;
            else if (args[i] == "verify")
                writing = false;
            else if (args[i] == "--revision" && i + 1 < args.Length)
                revision = args[++i];
            else if (!args[i].StartsWith("--"))
                fixtures = args[i];
        }
        if (fixtures.Length == 0 || revision.Length == 0)
        {
            Console.Error.WriteLine("usage: CompressedSplitOracle generate|verify <dir> --revision <sha>");
            return 2;
        }
        if (!BitConverter.IsLittleEndian)
        {
            Console.Error.WriteLine("compressed-split oracle requires a little-endian host");
            return 1;
        }

        Captured captured;
        var previousDirectory = Directory.GetCurrentDirectory();
        // Plugin names are bare file names. LoadFrom resolves them from this directory.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        try
        {
            captured = Capture();
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("compressed-split: " + error.GetType().Name + ": " + error.Message);
            return 1;
        }
        finally
        {
            Directory.SetCurrentDirectory(previousDirectory);
        }
        if (captured.Error != null)
        {
            Console.Error.WriteLine("compressed-split: " + captured.Error);
            return 1;
        }

        var files = Files(captured, revision);
        if (writing)
        {
            Directory.CreateDirectory(fixtures);
            foreach (var name in new[] { "block-0.bin", "block-1.bin" })
            {
                var stale = Path.Combine(fixtures, name);
                if (File.Exists(stale))
                    File.Delete(stale);
            }
            foreach (var (name, bytes) in files)
                File.WriteAllBytes(Path.Combine(fixtures, name), bytes);
            Console.WriteLine(
                "compressed-split: wrote "
                + fixtures
                + " digest "
                + captured.Digest
                + " parts "
                + captured.Blocks.Count
                + " counts "
                + captured.Counts[0]
                + ","
                + captured.Counts[1]);
            return 0;
        }
        foreach (var (name, bytes) in files)
        {
            var path = Path.Combine(fixtures, name);
            if (!File.Exists(path))
            {
                Console.Error.WriteLine("compressed-split: missing " + path);
                return 1;
            }
            var stored = File.ReadAllBytes(path);
            if (!stored.AsSpan().SequenceEqual(bytes))
            {
                Console.Error.WriteLine("compressed-split: " + name + " does not match the pinned sender");
                return 1;
            }
        }
        Console.WriteLine("compressed-split: fixture matches digest " + captured.Digest);
        return 0;
    }

    static Dictionary<string, byte[]> Files(Captured captured, string revision)
    {
        var blocks = new MemoryStream();
        foreach (var block in captured.Blocks)
        {
            blocks.Write(BitConverter.GetBytes(block.Length));
            blocks.Write(block);
        }
        var members = new List<Dictionary<string, object>>();
        for (var i = 0; i < captured.Members.Count; i++)
        {
            var member = captured.Members[i];
            members.Add(new Dictionary<string, object>
            {
                ["uuid"] = member.Uuid,
                ["local_id"] = member.LocalId,
                ["packet"] = member.Packet,
            });
        }
        var meta = JsonSerializer.Serialize(new Dictionary<string, object>
        {
            ["revision"] = revision,
            ["region_handle"] = captured.RegionHandle.ToString(),
            ["time_dilation"] = captured.TimeDilation,
            ["packet_lengths"] = new[] { captured.Packets[0].Length, captured.Packets[1].Length },
            ["block_counts"] = captured.Counts,
            ["carried_zeros"] = captured.CarriedZeros,
            ["block_count"] = captured.Blocks.Count,
            ["members"] = members,
            ["digest"] = captured.Digest,
        }, new JsonSerializerOptions { WriteIndented = true }) + "\n";
        var split = "region_handle " + captured.RegionHandle + "\n"
            + "time_dilation " + captured.TimeDilation + "\n"
            + "packet_counts " + captured.Counts[0] + " " + captured.Counts[1] + "\n"
            + "carried_zeros " + captured.CarriedZeros[0] + " " + captured.CarriedZeros[1] + "\n"
            + "threshold_uuid " + captured.Members[^1].Uuid + "\n";
        return new Dictionary<string, byte[]>
        {
            ["packet-0.bin"] = captured.Packets[0],
            ["packet-1.bin"] = captured.Packets[1],
            ["blocks.bin"] = blocks.ToArray(),
            ["split.txt"] = System.Text.Encoding.ASCII.GetBytes(split),
            ["meta.json"] = System.Text.Encoding.UTF8.GetBytes(meta),
        };
    }

    static Captured Capture()
    {
        TestHelpers.DisableLogging();
        // UseCircuitCode is queued. The regression method runs that handler before AddChildClient returns.
        var previousFire = Util.FireAndForgetMethod;
        Util.FireAndForgetMethod = FireAndForgetMethod.RegressionTest;
        try
        {
            return CaptureStored();
        }
        finally
        {
            Util.FireAndForgetMethod = previousFire;
        }
    }

    static Captured CaptureStored()
    {
        var stored = LoadStoredParts();
        var helpers = new SceneHelpers();
        var scene = helpers.SetupScene("compressed-split", RegionId, 1000, 1000);
        scene.ObjectsCullingByDistance = false;
        PinLocalIds(scene);
        foreach (var group in stored)
        {
            if (!scene.AddRestoredSceneObject(group, true, true))
                return Captured.Fail("the scene refused stored part " + group.UUID);
            if (!group.IsViewerCachable)
                return Captured.Fail("stored part " + group.UUID + " is not viewer-cachable");
        }

        var udp = ClientStackHelpers.AddUdpServer(scene);
        udp.SupportViewerObjectsCache = true;
        var presence = ClientStackHelpers.AddChildClient(scene, udp, AgentId, SessionId, 710206);
        if (presence?.ControllingClient is not LLClientView client)
            return Captured.Fail("the child circuit has no LLClientView");
        client.IsActive = true;
        if (client.SceneAgent is not ScenePresence)
            return Captured.Fail("the sender has no scene presence");

        var parts = stored.Select(group => group.RootPart).ToArray();
        Captured found = null;
        for (var count = 2; count <= parts.Length; count++)
        {
            for (var i = 0; i < count; i++)
                client.SendEntityUpdate(parts[i], PrimUpdateFlags.FullUpdate);
            client.FlushPrimUpdates();
            var datagrams = TaskDatagrams(client.UDPClient);
            var compressed = datagrams.Where(IsCompressed).ToArray();
            if (compressed.Length == 1)
                continue;
            if (compressed.Length != 2)
                return Captured.Fail(
                    "prefix " + count + " produced " + compressed.Length + " compressed packets and "
                    + datagrams.Count + " task datagrams");
            found = Describe(compressed, parts.Take(count).ToArray());
            break;
        }
        return found ?? Captured.Fail("no stored prefix crossed the payload threshold");
    }

    static void PinLocalIds(Scene scene)
    {
        var field = typeof(SceneBase).GetField(
            "m_lastAllocatedLocalId",
            BindingFlags.Instance | BindingFlags.NonPublic);
        if (field == null)
            throw new InvalidOperationException("SceneBase.m_lastAllocatedLocalId is missing");
        field.SetValue(scene, LocalIdBeforeParts);
    }

    static SceneObjectGroup[] LoadStoredParts()
    {
        var path = Path.Combine(Path.GetTempPath(), "ferroan-compressed-split-" + Environment.ProcessId + ".db");
        if (File.Exists(path))
            File.Delete(path);
        var store = new SQLiteSimulationData();
        try
        {
            store.Initialise("Data Source=" + path + ";Version=3;");
            for (var n = 1; n <= PartCount; n++)
            {
                var shape = PrimitiveBaseShape.CreateBox();
                shape.TextureEntry = null;
                var part = new SceneObjectPart(
                    AgentId,
                    shape,
                    new Vector3(64, 64, 25),
                    Quaternion.Identity,
                    Vector3.Zero)
                {
                    UUID = new UUID("71000000-0000-4000-8000-" + n.ToString("x12")),
                    Name = "split-" + n.ToString("d2"),
                    CreationDate = 1700000000,
                    PseudoCRC = 7100 + n,
                };
                store.StoreObject(new SceneObjectGroup(part), RegionId);
            }
            var loaded = store.LoadObjects(RegionId);
            if (loaded.Count != PartCount)
                throw new InvalidOperationException("stored " + PartCount + " parts and loaded " + loaded.Count);
            return loaded.OrderBy(group => group.Name, StringComparer.Ordinal).ToArray();
        }
        finally
        {
            store.Dispose();
            if (File.Exists(path))
                File.Delete(path);
        }
    }

    static Captured Describe(byte[][] packets, SceneObjectPart[] sent)
    {
        if (packets[0].Length < 7 || packets[1].Length < 7)
            return Captured.Fail("a compressed datagram is shorter than the header");
        var logical = new byte[2][];
        var blocks = new List<byte[]>();
        var counts = new int[2];
        ulong handle = 0;
        ushort dilation = 0;
        for (var packet = 0; packet < 2; packet++)
        {
            var body = packets[packet].AsSpan(6);
            if (body[0] != 13)
                return Captured.Fail("packet " + packet + " is not message 13");
            byte[] decoded;
            try
            {
                decoded = ZeroDecode(body);
            }
            catch (InvalidOperationException error)
            {
                return Captured.Fail(error.Message);
            }
            if (decoded.Length < 12 || decoded[0] != 13)
                return Captured.Fail("packet " + packet + " logical body is short");
            var packetHandle = BitConverter.ToUInt64(decoded, 1);
            var packetDilation = BitConverter.ToUInt16(decoded, 9);
            if (packet == 0)
            {
                handle = packetHandle;
                dilation = packetDilation;
            }
            else if (packetHandle != handle || packetDilation != dilation)
                return Captured.Fail("the two packets disagree on the region header");
            counts[packet] = decoded[11];
            var parsed = ParseBlocks(decoded.AsSpan(12));
            if (parsed.Error != null)
                return Captured.Fail("packet " + packet + ": " + parsed.Error);
            if (parsed.Blocks.Count != counts[packet])
                return Captured.Fail(
                    "packet " + packet + " count " + counts[packet] + " has " + parsed.Blocks.Count + " blocks");
            blocks.AddRange(parsed.Blocks);
        }
        if (dilation != ExpectedDilation)
            return Captured.Fail("time dilation byte value is " + dilation);
        if (counts[0] < 1 || counts[1] != 1 || counts[0] + counts[1] != blocks.Count)
            return Captured.Fail("block counts are " + counts[0] + " and " + counts[1]);
        if (blocks.Count != sent.Length)
            return Captured.Fail("sent " + sent.Length + " parts and decoded " + blocks.Count + " blocks");

        var members = new List<Member>();
        for (var i = 0; i < blocks.Count; i++)
        {
            var block = blocks[i];
            var uuid = new byte[16];
            Buffer.BlockCopy(block, 6, uuid, 0, 16);
            var expected = new byte[16];
            sent[i].UUID.ToBytes(expected, 0);
            if (!uuid.AsSpan().SequenceEqual(expected))
                return Captured.Fail("block " + i + " is not the stored part sent at that position");
            var localId = BitConverter.ToUInt32(block, 22);
            if (localId != sent[i].LocalId)
                return Captured.Fail("block " + i + " local id " + localId + " is not the admitted id " + sent[i].LocalId);
            members.Add(new Member(sent[i].UUID.ToString(), localId, i < counts[0] ? 0 : 1));
        }

        var carried = new int[2];
        for (var packet = 0; packet < 2; packet++)
        {
            var body = packets[packet];
            if (body.Length < 2 || body[^2] != 0 || body[^1] == 0)
                return Captured.Fail("packet " + packet + " does not end with a pending zero run");
            carried[packet] = body[^1];
        }
        if (carried[0] == 0)
            return Captured.Fail("the cut has an empty pending zero run");

        var digest = Convert.ToHexString(SHA256.HashData(packets[0].Concat(packets[1]).ToArray())).ToLowerInvariant();
        return new Captured
        {
            Packets = packets,
            Blocks = blocks,
            Members = members,
            Counts = counts,
            CarriedZeros = carried,
            RegionHandle = handle,
            TimeDilation = dilation,
            Digest = digest,
        };
    }

    static ParsedBlocks ParseBlocks(ReadOnlySpan<byte> logical)
    {
        var blocks = new List<byte[]>();
        var pos = 0;
        while (pos < logical.Length)
        {
            if (pos + 6 > logical.Length)
                return ParsedBlocks.Fail("a block header is truncated");
            var declared = logical[pos + 4] | (logical[pos + 5] << 8);
            var size = 6 + declared;
            if (declared < 22 || size > logical.Length - pos)
                return ParsedBlocks.Fail("a block declares " + declared + " data bytes and has " + Math.Max(0, logical.Length - pos - 6));
            blocks.Add(logical.Slice(pos, size).ToArray());
            pos += size;
        }
        return new ParsedBlocks(blocks, null);
    }

    static byte[] ZeroDecode(ReadOnlySpan<byte> coded)
    {
        var decoded = new List<byte>(coded.Length);
        for (var i = 0; i < coded.Length; i++)
        {
            if (coded[i] != 0)
            {
                decoded.Add(coded[i]);
                continue;
            }
            if (i + 1 >= coded.Length || coded[i + 1] == 0)
                throw new InvalidOperationException("a zero run has no count");
            var count = coded[i + 1];
            for (var n = 0; n < count; n++)
                decoded.Add(0);
            i++;
        }
        return decoded.ToArray();
    }

    static bool IsCompressed(byte[] datagram)
    {
        return datagram.Length > 6 && datagram[6] == 13 && (datagram[0] & Helpers.MSG_ZEROCODED) != 0;
    }

    static List<byte[]> TaskDatagrams(LLUDPClient client)
    {
        var field = typeof(LLUDPClient).GetField("m_packetOutboxes", BindingFlags.Instance | BindingFlags.NonPublic);
        if (field?.GetValue(client) is not Array boxes)
            throw new InvalidOperationException("the task outbox is not available");
        var queue = boxes.GetValue((int)ThrottleOutPacketType.Task);
        var dequeue = queue.GetType().GetMethod("Dequeue");
        var found = new List<byte[]>();
        var args = new object[] { null };
        while ((bool)dequeue.Invoke(queue, args))
        {
            if (args[0] is not OutgoingPacket outgoing || outgoing.Buffer == null)
                continue;
            var length = outgoing.Buffer.DataLength;
            if (length < 0 || length > outgoing.Buffer.Data.Length)
                throw new InvalidOperationException("a task datagram length is outside its buffer");
            var copy = new byte[length];
            Buffer.BlockCopy(outgoing.Buffer.Data, 0, copy, 0, length);
            found.Add(copy);
        }
        return found;
    }

    sealed class Captured
    {
        public byte[][] Packets;
        public List<byte[]> Blocks;
        public List<Member> Members;
        public int[] Counts;
        public int[] CarriedZeros;
        public ulong RegionHandle;
        public ushort TimeDilation;
        public string Digest;
        public string Error;

        public static Captured Fail(string error) => new() { Error = error };
    }

    sealed record Member(string Uuid, uint LocalId, int Packet);

    sealed record ParsedBlocks(List<byte[]> Blocks, string Error)
    {
        public static ParsedBlocks Fail(string error) => new(null, error);
    }
}
