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
// The split loop is transcribed from
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs (5441–5525)
// and the bytes are written by that tree's LLUDPZeroEncoder.
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Security.Cryptography;
using System.Text.Json;
using OpenMetaverse;
using OpenSim.Region.ClientStack.LindenUDP;

/// <summary>
/// One threshold cut of <c>ProcessEntityUpdates</c>' compressed list.
/// The first block stops below <c>MAXPAYLOAD - 200</c> with a pending zero run.
/// The second block reaches that position. Pin9 saves the encoder position and
/// the pending run, writes that run onto the first packet, and encodes the
/// second block again on the next packet.
/// </summary>
static class Program
{
    const int BufferSize = 4096;
    const int SplitAt = 1000;
    const ulong RegionHandle = 0x0102030405060708;
    const ushort TimeDilation = ushort.MaxValue;
    const int ExpectedCut = 997;
    const int ExpectedZeros = 4;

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

        var first = Block(0x11, 979, ExpectedZeros);
        var second = Block(0x22, 5, 2);
        var split = Split(RegionHandle, TimeDilation, new[] { first, second });
        if (split.CutPosition != ExpectedCut || split.CutZeros != ExpectedZeros)
        {
            Console.Error.WriteLine(
                $"compressed-split: cut was position {split.CutPosition} zeros {split.CutZeros}");
            return 1;
        }
        if (split.Packets.Count != 2)
        {
            Console.Error.WriteLine($"compressed-split: expected 2 packets, got {split.Packets.Count}");
            return 1;
        }
        if (!EndsWith(split.Packets[0], 0x00, (byte)ExpectedZeros) || !EndsWith(split.Packets[1], 0x00, 2))
        {
            Console.Error.WriteLine("compressed-split: a packet lost its carried zero run");
            return 1;
        }
        if (split.Packets[0][17] != 1 || split.Packets[1][17] != 1)
        {
            Console.Error.WriteLine("compressed-split: block counts are not one and one");
            return 1;
        }
        if (Array.IndexOf(split.Packets[0], (byte)0x22) >= 0 || Array.IndexOf(split.Packets[1], (byte)0x22) < 0)
        {
            Console.Error.WriteLine("compressed-split: the threshold block was not moved whole");
            return 1;
        }

        var digest = Convert.ToHexString(SHA256.HashData(split.Packets[0].Concat(split.Packets[1]).ToArray())).ToLowerInvariant();
        var meta = JsonSerializer.Serialize(new Dictionary<string, object>
        {
            ["revision"] = revision,
            ["region_handle"] = "0x0102030405060708",
            ["time_dilation"] = TimeDilation,
            ["split_at"] = SplitAt,
            ["cut_position"] = split.CutPosition,
            ["cut_zeros"] = split.CutZeros,
            ["packet_lengths"] = new[] { split.Packets[0].Length, split.Packets[1].Length },
            ["block_counts"] = new[] { 1, 1 },
            ["carried_zeros"] = new[] { ExpectedZeros, 2 },
            ["digest"] = digest,
        }, new JsonSerializerOptions { WriteIndented = true }) + "\n";

        var files = new Dictionary<string, byte[]>
        {
            ["block-0.bin"] = first,
            ["block-1.bin"] = second,
            ["packet-0.bin"] = split.Packets[0],
            ["packet-1.bin"] = split.Packets[1],
            ["meta.json"] = System.Text.Encoding.UTF8.GetBytes(meta),
        };
        if (writing)
        {
            Directory.CreateDirectory(fixtures);
            foreach (var (name, bytes) in files)
                File.WriteAllBytes(Path.Combine(fixtures, name), bytes);
            Console.WriteLine($"compressed-split: wrote {fixtures} digest {digest}");
            return 0;
        }
        foreach (var (name, bytes) in files)
        {
            var path = Path.Combine(fixtures, name);
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"compressed-split: missing {path}");
                return 1;
            }
            var stored = File.ReadAllBytes(path);
            if (!stored.AsSpan().SequenceEqual(bytes))
            {
                Console.Error.WriteLine($"compressed-split: {name} does not match the pinned split");
                return 1;
            }
        }
        Console.WriteLine($"compressed-split: fixture matches digest {digest}");
        return 0;
    }

    static byte[] Block(byte fill, int nonzero, int trailingZeros)
    {
        var block = new byte[nonzero + trailingZeros];
        Array.Fill(block, fill, 0, nonzero);
        return block;
    }

    static bool EndsWith(byte[] packet, byte marker, byte count)
    {
        return packet.Length >= 2 && packet[^2] == marker && packet[^1] == count;
    }

    /// <summary>
    /// <c>LLClientView.cs</c> 5441–5525. <c>CreateCompressedUpdateBlockZC</c> is
    /// the bytes of one block passed to <see cref="LLUDPZeroEncoder.AddBytes(byte[], int)"/>.
    /// </summary>
    static SplitResult Split(ulong regionHandle, ushort timeDilation, byte[][] blocks)
    {
        var current = new byte[BufferSize];
        current[0] = Helpers.MSG_RELIABLE;
        current[6] = 13;
        current[0] |= Helpers.MSG_ZEROCODED;

        var zc = new LLUDPZeroEncoder(current);
        zc.Position = 7;
        zc.AddUInt64(regionHandle);
        zc.AddUInt16(timeDilation);
        zc.AddByte(1);
        var countPosition = zc.Position - 1;

        var count = 0;
        var cutPosition = -1;
        var cutZeros = -1;
        var packets = new List<byte[]>();
        foreach (var block in blocks)
        {
            var lastPos = zc.Position;
            var lastZeros = zc.ZeroCount;
            zc.AddBytes(block, block.Length);
            if (zc.Position < SplitAt)
            {
                count++;
                continue;
            }

            var next = new byte[BufferSize];
            Buffer.BlockCopy(current, 0, next, 0, countPosition);
            current[countPosition] = (byte)count;
            if (lastZeros > 0)
            {
                current[lastPos++] = 0;
                current[lastPos++] = (byte)lastZeros;
            }
            packets.Add(current[..lastPos]);
            cutPosition = lastPos - (lastZeros > 0 ? 2 : 0);
            cutZeros = lastZeros;

            var sent = current;
            current = next;
            zc.Data = current;
            sent[0] |= Helpers.MSG_ZEROCODED;
            zc.ZeroCount = 0;
            zc.Position = countPosition + 1;
            zc.AddBytes(block, block.Length);
            count = 1;
        }

        if (count > 0)
        {
            current[countPosition] = (byte)count;
            var end = zc.Finish();
            packets.Add(current[..end]);
        }
        return new SplitResult(packets, cutPosition, cutZeros);
    }

    sealed record SplitResult(List<byte[]> Packets, int CutPosition, int CutZeros);
}
