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
// The packets are the datagrams each step of Q387's scenario puts on the wire:
// the distance exit and the re-entry under CheckGroupsInView, the five-minute
// eligibility, the live physical-flag toggle and the cache-miss reply. A kill
// leaves by OutPacket and an update by SendUDPPacket, and TestLLUDPServer
// records the two in PacketsSent and in the client outbox, so the tool reads
// both lists for each viewer.
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (5020–5021, 5152–5181, 5206–5207, 5295, 5528–5602, 5795–5807,
//      5856–5972, 9311–9323, 9743–9752)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs (199–210, 816)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs (4930–5024)
//   Source/OpenSim.Region.Framework/Scenes/Scene.PacketHandlers.cs (169–225)
//   Source/OpenSim.Data.SQLite/SQLiteSimulationData.cs (1935–1937, 2388)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Collections;
using System.Linq;
using System.Net;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Data.SQLite;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;

/// <summary>
/// Two viewers, one region, the object cache on. Run A drives
/// <c>CheckGroupsInView</c> with distance culling on: an exit is a
/// <c>KillObject</c>, and a re-entry is a probe for a cachable group and a
/// fresh update for every other group. Run B drives the eligibility itself
/// with culling off: the five-minute boundary, the live physical-flag toggle,
/// selection, the exclusions and the cache-miss reply of <c>RequestPrim</c>.
/// </summary>
/// <remarks>
/// Every stored part is a single-part group and every step concerns at most
/// one group, so each <c>ObjectUpdate</c> datagram holds one block and the
/// recording stays unambiguous. The range is driven by
/// <c>Scene.ReprioritizationDistance</c>, the same term <c>CheckGroupsInView</c>
/// reads at 5872, together with the viewer's position, instead of by an edit:
/// the geometry the kill and the re-entry decision uses is identical, and
/// nothing else is queued.
/// </remarks>
static class Program
{
    /// <summary>`0x5`: the usual `0x7` with the empty-cache bit (value 2) clear.</summary>
    const uint FilledCache = 0x5;

    /// <summary>`0x7`: an empty cache, so `sendProbes` stays false.</summary>
    const uint EmptyCache = 0x7;

    static readonly UUID RegionId = new("71000000-0000-4000-8000-000000000001");
    static readonly UUID OwnerId = new("71000000-0000-4000-8000-0000000000aa");
    static readonly UUID OwnerSession = new("71000000-0000-4000-8000-0000000000bb");
    static readonly UUID OtherId = new("71000000-0000-4000-8000-0000000000ca");
    static readonly UUID OtherSession = new("71000000-0000-4000-8000-0000000000cb");

    /// <summary>Five minutes, in `DateTime` ticks (`SceneObjectGroup.cs` 207).</summary>
    const long ClearTicks = 3_000_000_000;

    /// <summary>
    /// A margin on both sides of the boundary. A wall clock moves between the
    /// stamp and the read, so "exactly five minutes" is not reachable from
    /// here; Ferroan's own unit test holds the strict `>`.
    /// </summary>
    const long Margin = 10_000_000;

    /// <summary>
    /// The local-id counter before the first admitted part. `Scene.cs` 870 takes
    /// it from `Random.Shared`; the fixture records the ids it produces.
    /// </summary>
    const int LocalIdBase = 730_000;

    /// <summary>
    /// `ReprioritizationDistance` that gives a range of 80: 32 + 32 + 16. A
    /// viewer standing on a group sees it and not the one 128 m away.
    /// </summary>
    const float NearReprioritization = 32.0f;

    /// <summary>
    /// `ReprioritizationDistance` that gives a range of 48: 32 + 0 + 16. From
    /// the midpoint both groups are 64 m away, so both leave.
    /// </summary>
    const float ExitReprioritization = 0.0f;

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
            Console.Error.WriteLine("usage: ViewerCacheOracle generate|verify <dir> --revision <sha>");
            return 2;
        }
        if (!BitConverter.IsLittleEndian)
        {
            Console.Error.WriteLine("viewer-cache oracle requires a little-endian host");
            return 1;
        }

        List<Step> steps;
        var previous = Directory.GetCurrentDirectory();
        // Plugin names are bare file names. LoadFrom resolves them from this directory.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        try
        {
            steps = Capture();
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("viewer-cache: " + error.GetType().Name + ": " + error.Message);
            return 1;
        }
        finally
        {
            Directory.SetCurrentDirectory(previous);
        }

        var states = Render(steps, revision);
        var digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(states))).ToLowerInvariant();
        var files = new Dictionary<string, byte[]>
        {
            ["states.json"] = Encoding.UTF8.GetBytes(states),
            ["digest.txt"] = Encoding.ASCII.GetBytes(digest + "\n"),
        };
        if (writing)
        {
            Directory.CreateDirectory(fixtures);
            foreach (var (name, bytes) in files)
                File.WriteAllBytes(Path.Combine(fixtures, name), bytes);
            Console.WriteLine(
                "viewer-cache: wrote " + fixtures + " digest " + digest + " steps " + steps.Count);
            return 0;
        }
        foreach (var (name, bytes) in files)
        {
            var path = Path.Combine(fixtures, name);
            if (!File.Exists(path))
            {
                Console.Error.WriteLine("viewer-cache: missing " + path);
                return 1;
            }
            var storedBytes = File.ReadAllBytes(path);
            if (!storedBytes.AsSpan().SequenceEqual(bytes))
            {
                Console.Error.WriteLine("viewer-cache: " + name + " does not match the pinned sender");
                return 1;
            }
        }
        Console.WriteLine("viewer-cache: fixture matches digest " + digest);
        return 0;
    }

    static List<Step> Capture()
    {
        TestHelpers.DisableLogging();
        // UseCircuitCode is queued. The regression method runs that handler
        // before AddChildClient returns.
        var previousFire = Util.FireAndForgetMethod;
        Util.FireAndForgetMethod = FireAndForgetMethod.RegressionTest;
        try
        {
            var steps = new List<Step>();
            steps.AddRange(CullingRun());
            steps.AddRange(EligibilityRun());
            // A capture in which no group is ever cachable would agree with
            // Ferroan while proving nothing, so the scenario must reach it.
            if (!steps.Any(step => step.Facts.Any(fact =>
                    (string)fact["name"] == "cold" && Equals(fact["cachable"], true))))
                throw new InvalidOperationException("no step recorded a cachable group");
            return steps;
        }
        finally
        {
            Util.FireAndForgetMethod = previousFire;
        }
    }

    // ---------------------------------------------------------------- run A

    /// <summary>
    /// `ObjectsCullingByDistance` on and `SupportViewerObjectsCache` on. The
    /// two groups stand 128 m apart along X.
    /// </summary>
    static List<Step> CullingRun()
    {
        var steps = new List<Step>();
        using var world = new World(
            "viewer-cache-culling",
            culling: true,
            ("cold", 64, part => { }),
            ("physical", 192, part => part.AddFlag(PrimFlags.Physics)));

        // Both viewers stand on the cachable group. The owner answered with a
        // filled cache, so its re-entry is a probe; the other answered with an
        // empty cache, so it gets a fresh update and clears handshake bit 2.
        Record(steps, "stand-on-cold", world, w =>
        {
            w.Move(w.OwnerPresence, 64);
            w.Move(w.OtherPresence, 64);
            w.Reprioritization(NearReprioritization);
            w.Reprioritize();
        });
        // A cache miss while the part is in view: `RequestPrim` delivers it,
        // compressed because the group is cachable.
        Record(steps, "miss-in-view", world, w => w.Request(w.Part("cold"), w.Owner));
        // An exit: every group the viewer no longer sees is a kill, and the
        // child ids leave the entity maps (LLClientView.cs 5925–5943).
        Record(steps, "exit-to-midpoint", world, w =>
        {
            w.Move(w.OwnerPresence, 128);
            w.Move(w.OtherPresence, 128);
            w.Reprioritization(ExitReprioritization);
            w.Reprioritize();
        });
        // A re-entry with both handshake bits clear: both viewers probe.
        Record(steps, "re-enter-cold", world, w =>
        {
            w.Move(w.OwnerPresence, 64);
            w.Move(w.OtherPresence, 64);
            w.Reprioritization(NearReprioritization);
            w.Reprioritize();
        });
        // The physical group is never cachable, so its re-entry is a fresh
        // update for both viewers and the cold group leaves.
        Record(steps, "re-enter-physical", world, w =>
        {
            w.Move(w.OwnerPresence, 192);
            w.Move(w.OtherPresence, 192);
            w.Reprioritization(NearReprioritization);
            w.Reprioritize();
        });
        Record(steps, "exit-again", world, w =>
        {
            w.Move(w.OwnerPresence, 128);
            w.Move(w.OtherPresence, 128);
            w.Reprioritization(ExitReprioritization);
            w.Reprioritize();
        });
        return steps;
    }

    // ---------------------------------------------------------- run B

    /// <summary>
    /// Culling off, the cache on. Every packet in the recording comes from the
    /// action the step names: the arrival of the two circuits is drained before
    /// the first step, and `CheckGroupsInView` returns at 5858 with culling off.
    /// </summary>
    static List<Step> EligibilityRun()
    {
        var steps = new List<Step>();
        // The groups go in with the constructor, while the scene has no clients.
        // `AddSceneObject` asks for client updates at `SceneGraph.cs` 523, and
        // `ScheduleGroupForUpdate` returns without touching the parts only when
        // `GetNumberOfClients() == 0` (4100). With two viewers already logged
        // in it would advance every `PseudoCRC` and stamp every group, so the
        // "unstamped" step would not be unstamped and the recorded revisions
        // would not be the stored ones.
        using var world = new World(
            "viewer-cache-eligibility",
            culling: false,
            ("cold", 64, part => { }),
            ("physical", 96, part => part.AddFlag(PrimFlags.Physics)),
            ("temporary", 128, part => part.AddFlag(PrimFlags.TemporaryOnRez)),
            ("attached", 160, part =>
            {
                part.Shape.PCode = (byte)PCodeEnum.Primitive;
                part.Shape.State = 1;
            }));

        // An unedited group has `timeLastChanged` 0, so the age is past five
        // minutes and it is cachable. Stamping it fresh takes that away.
        Record(steps, "unstamped", world, w => w.Send(w.Part("cold"), w.Owner));
        Record(steps, "stamped-fresh", world, w =>
        {
            w.Stamp(w.Group("cold"), w.Now);
            w.Send(w.Part("cold"), w.Owner);
        });
        // Just before and just after the five-minute eligibility.
        Record(steps, "stamped-just-before", world, w =>
        {
            w.Stamp(w.Group("cold"), w.Now - ClearTicks + Margin);
            w.Send(w.Part("cold"), w.Owner);
        });
        Record(steps, "stamped-just-after", world, w =>
        {
            w.Stamp(w.Group("cold"), w.Now - ClearTicks - Margin);
            w.Send(w.Part("cold"), w.Owner);
        });
        Record(steps, "changed-again", world, w =>
        {
            w.Send(w.Part("cold"), w.Owner);
            w.Stamp(w.Group("cold"), w.Now);
            w.Send(w.Part("cold"), w.Owner);
        });

        // The live physical-flag toggle (SceneObjectPart.cs 4930–5024). Each
        // call stamps the group, so clearing the flag leaves it ineligible
        // until the age passes again.
        Record(steps, "toggle-physical-on", world, w => w.Toggle(w.Part("cold"), true));
        Record(steps, "toggle-physical-off", world, w => w.Toggle(w.Part("cold"), false));
        Record(steps, "toggle-off-aged", world, w =>
        {
            w.Stamp(w.Group("cold"), w.Now - ClearTicks - Margin);
            w.Send(w.Part("cold"), w.Owner);
        });

        // Selection. `SelectPrim` sends a non-owner a full update first and
        // then the properties (Scene.PacketHandlers.cs 210–223), and a selected
        // group is not cachable (SceneObjectGroup.cs 204).
        Record(steps, "select", world, w => w.Select(w.Part("cold"), w.Other));
        Record(steps, "selected-sends", world, w => w.Send(w.Part("cold"), w.Owner));
        Record(steps, "deselect", world, w => w.Deselect(w.Part("cold"), w.Other));
        Record(steps, "deselected-sends", world, w => w.Send(w.Part("cold"), w.Owner));

        // The exclusions: physical, temporary and attached groups are never
        // cachable, so their updates stay full and a miss stays full.
        Record(steps, "excluded-physical", world, w => w.Send(w.Part("physical"), w.Owner));
        Record(steps, "excluded-temporary", world, w => w.Send(w.Part("temporary"), w.Owner));
        Record(steps, "excluded-attached", world, w => w.Send(w.Part("attached"), w.Owner));

        // `RequestPrim` (Scene.PacketHandlers.cs 169–189): a cache miss
        // delivers the requested part, compressed when the group is cachable.
        Record(steps, "miss-cold", world, w => w.Request(w.Part("cold"), w.Owner));
        Record(steps, "miss-physical", world, w => w.Request(w.Part("physical"), w.Owner));
        Record(steps, "miss-attached", world, w => w.Request(w.Part("attached"), w.Other));

        // The second viewer, with an empty cache, gets the same parts in full.
        Record(steps, "second-viewer-cold", world, w => w.Send(w.Part("cold"), w.Other));
        Record(steps, "second-viewer-miss", world, w => w.Request(w.Part("cold"), w.Other));
        return steps;
    }

    // ------------------------------------------------------------- recording

    /// <summary>Drain both outboxes, run the action, then record both viewers.</summary>
    static void Record(List<Step> steps, string name, World world, Action<World> action)
    {
        world.Drain(world.Owner);
        world.Drain(world.Other);
        action(world);
        var step = new Step { Name = name, Scene = world.Scene.Name };
        step.Facts = Facts(world);
        step.Viewers.Add(Log(world, "owner", world.Owner, world.OwnerPresence));
        step.Viewers.Add(Log(world, "other", world.Other, world.OtherPresence));
        steps.Add(step);
    }

    /// <summary>
    /// The predicate and the stored revision of every group after the action.
    /// The wire form alone does not say which exclusion caused it.
    /// </summary>
    static List<Dictionary<string, object>> Facts(World world)
    {
        var rows = new List<Dictionary<string, object>>();
        // Sorted by name. .NET does not specify a `Dictionary`'s enumeration
        // order, so the row order must not depend on it or on the order the
        // groups were admitted. On .NET 10 a `Dictionary` enumerates in
        // insertion order while a `Hashtable` enumerates in bucket order that
        // changes per process; the sort keeps the record independent of both.
        var names = world.Groups.Keys.ToList();
        names.Sort(StringComparer.Ordinal);
        foreach (var name in names)
        {
            var group = world.Groups[name];
            var root = group.RootPart;
            var changed = Changed(group);
            rows.Add(new Dictionary<string, object>
            {
                ["name"] = name,
                ["local_id"] = root.LocalId,
                ["uuid"] = root.UUID.ToString(),
                ["pseudo_crc"] = root.PseudoCRC,
                ["cachable"] = group.IsViewerCachable,
                ["selected"] = group.IsSelected,
                ["physics"] = group.UsesPhysics,
                ["temporary"] = group.IsTemporary,
                ["attachment_check"] = group.IsAttachmentCheckFull(),
                ["mesh"] = root.Shape.MeshFlagEntry,
                ["keyframe"] = root.KeyframeMotion is not null,
                // The age itself is `DateTime.UtcNow.Ticks - timeLastChanged`
                // (`SceneObjectGroup.cs` 207) and moves between two runs, so
                // only whether the group was stamped is recorded. The step name
                // carries which side of the boundary it stands on.
                ["stamped"] = changed != 0,
                ["backup"] = group.Backup,
                ["in_transit"] = group.inTransit,
            });
        }
        return rows;
    }

    /// <summary>
    /// One viewer after the action: its handshake flags, the range
    /// `CheckGroupsInView` uses (5872), the groups it holds in view, and the
    /// datagrams every throttle category queued. The range and the in-view set
    /// are recorded because a missing kill is otherwise indistinguishable from
    /// a group the range still covers.
    /// </summary>
    static ViewerLog Log(World world, string viewer, LLClientView client, ScenePresence presence)
    {
        var log = new ViewerLog { Viewer = viewer, Handshake = client.m_viewerHandShakeFlags };
        log.Range = presence.DrawDistance + world.Scene.ReprioritizationDistance + 16f;
        log.InView.AddRange(world.InView(client));
        foreach (var (category, datagram) in Datagrams(client.UDPClient, world.Server(client)))
            log.Events.Add(Describe(datagram, category));
        return log;
    }


    /// <summary>
    /// One datagram as records. Message 12 is a full update, 13 a compressed
    /// block, 14 a probe and 16 a kill; anything else is recorded as an
    /// unrecognised message so the comparison, not the recording, decides.
    /// </summary>
    static Dictionary<string, object> Describe(byte[] datagram, int category)
    {
        if (datagram.Length < 8)
            throw new InvalidOperationException("a datagram is shorter than the header");
        var id = datagram[6];
        var row = new Dictionary<string, object>
        {
            ["id"] = id,
            ["category"] = category,
            ["length"] = datagram.Length,
        };
        switch (id)
        {
            case 14:
            {
                // Reliable and unencoded: the region header, then 12-byte records.
                var body = datagram[7..].ToArray();
                if (body.Length < 11)
                    throw new InvalidOperationException("a probe packet has no room for its header");
                row["handle"] = BitConverter.ToUInt64(body, 0).ToString();
                row["dilation"] = BitConverter.ToUInt16(body, 8);
                var count = body[10];
                if (body.Length != 11 + 12 * count)
                    throw new InvalidOperationException(
                        "a probe packet counts " + count + " records and holds " + (body.Length - 11) + " bytes");
                var records = new List<Dictionary<string, object>>();
                for (var i = 0; i < count; i++)
                {
                    var at = 11 + 12 * i;
                    records.Add(new Dictionary<string, object>
                    {
                        ["local_id"] = BitConverter.ToUInt32(body, at),
                        ["crc"] = BitConverter.ToUInt32(body, at + 4),
                        ["flags"] = BitConverter.ToUInt32(body, at + 8),
                    });
                }
                row["records"] = records;
                break;
            }
            case 16:
            {
                var body = datagram[7..].ToArray();
                if (body.Length < 1)
                    throw new InvalidOperationException("a kill packet has no count");
                var count = body[0];
                if (body.Length != 1 + 4 * count)
                    throw new InvalidOperationException(
                        "a kill packet counts " + count + " ids and holds " + (body.Length - 1) + " bytes");
                var ids = new List<uint>();
                for (var i = 0; i < count; i++)
                    ids.Add(BitConverter.ToUInt32(body, 1 + 4 * i));
                row["ids"] = ids;
                break;
            }
            case 13:
            {
                var decoded = ZeroDecode(datagram.AsSpan(6));
                if (decoded.Length < 12 || decoded[0] != 13)
                    throw new InvalidOperationException("a compressed packet is short or has another id");
                row["handle"] = BitConverter.ToUInt64(decoded, 1).ToString();
                row["dilation"] = BitConverter.ToUInt16(decoded, 9);
                var count = decoded[11];
                var blocks = new List<Dictionary<string, object>>();
                var pos = 12;
                while (pos < decoded.Length)
                {
                    if (pos + 6 > decoded.Length)
                        throw new InvalidOperationException("a compressed block header is truncated");
                    var declared = decoded[pos + 4] | (decoded[pos + 5] << 8);
                    var size = 6 + declared;
                    // The reader below takes the local id at pos + 22 and the
                    // revised CRC at pos + 28, four bytes each, so a block has
                    // to declare 26 data bytes for both reads to stay inside
                    // the buffer. A smaller declaration would let a truncated
                    // packet reach the CRC read and throw from BitConverter
                    // instead of being reported as one here.
                    if (declared < 26 || size > decoded.Length - pos)
                        throw new InvalidOperationException(
                            "a compressed block declares " + declared + " data bytes and has "
                            + Math.Max(0, decoded.Length - pos - 6));
                    blocks.Add(new Dictionary<string, object>
                    {
                        // UpdateFlags, the data length, then the UUID, the local
                        // id, the pcode, the state and the revised CRC.
                        ["local_id"] = BitConverter.ToUInt32(decoded, pos + 22),
                        ["crc"] = BitConverter.ToUInt32(decoded, pos + 28),
                    });
                    pos += size;
                }
                if (blocks.Count != count)
                    throw new InvalidOperationException(
                        "a compressed packet counts " + count + " blocks and holds " + blocks.Count);
                row["blocks"] = blocks;
                break;
            }
            case 12:
            {
                var decoded = ZeroDecode(datagram.AsSpan(6));
                if (decoded.Length < 12 || decoded[0] != 12)
                    throw new InvalidOperationException("a full-update packet is short or has another id");
                row["handle"] = BitConverter.ToUInt64(decoded, 1).ToString();
                row["dilation"] = BitConverter.ToUInt16(decoded, 9);
                var count = decoded[11];
                if (count < 1)
                    throw new InvalidOperationException("a full-update packet holds no block");
                var block = decoded[12..].ToArray();
                if (block.Length < 25)
                    throw new InvalidOperationException("a full-update block is shorter than its header");
                // A pass can batch two parts into one packet, so the count is
                // recorded and only the first block's header is read. The block
                // body is the part's own serialization, which
                // fixtures/prim-probes already covers byte for byte. Every group
                // here is single-part and every step concerns at most one group,
                // so a batch is unreachable; the count is checked rather than
                // trusted, and a scenario that batches two parts fails here
                // instead of recording one block of two.
                if (count != 1)
                    throw new InvalidOperationException(
                        "a full-update packet counts " + count
                        + " blocks and this scenario records only the first");
                row["count"] = count;
                row["blocks"] = new List<Dictionary<string, object>>
                {
                    new()
                    {
                        ["local_id"] = BitConverter.ToUInt32(block, 0),
                        ["crc"] = BitConverter.ToUInt32(block, 21),
                    },
                };
                break;
            }
            default:
                row["unrecognised"] = true;
                break;
        }
        return row;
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

    /// <summary>
    /// The datagrams a viewer queued, with each throttle category. The buffer
    /// path (`SendUDPPacket`) reaches the client outbox; the packet path
    /// (`SendPacket`, which a kill uses) is recorded by `TestLLUDPServer`
    /// instead of sent, so it is read from there and queued after the buffer
    /// path. An ack is not object traffic and is dropped.
    /// </summary>
    static List<(int Category, byte[] Data)> Datagrams(LLUDPClient client, TestLLUDPServer server)
    {
        var found = Outbox(client);
        var queued = server.PacketsSent.Count;
        for (var i = 0; i < queued; i++)
        {
            var packet = server.PacketsSent[i];
            if (packet is PacketAckPacket)
                continue;
            found.Add(((int)server.CategoriesSent[i], packet.ToBytes()));
        }
        server.PacketsSent.RemoveRange(0, queued);
        server.CategoriesSent.RemoveRange(0, queued);
        return found;
    }

    static List<(int Category, byte[] Data)> Outbox(LLUDPClient client)
    {
        var field = typeof(LLUDPClient).GetField("m_packetOutboxes", BindingFlags.Instance | BindingFlags.NonPublic);
        if (field?.GetValue(client) is not Array boxes)
            throw new InvalidOperationException("the task outbox is not available");
        var found = new List<(int, byte[])>();
        for (var index = 0; index < boxes.Length; index++)
        {
            var queue = boxes.GetValue(index);
            var dequeue = queue.GetType().GetMethod("Dequeue");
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
                found.Add((index, copy));
            }
        }
        return found;
    }

    static long Changed(SceneObjectGroup group)
    {
        var field = typeof(SceneObjectGroup).GetField(
            "timeLastChanged",
            BindingFlags.Instance | BindingFlags.NonPublic);
        if (field == null)
            throw new InvalidOperationException("SceneObjectGroup.timeLastChanged is missing");
        return (long)field.GetValue(group);
    }

    /// <summary>
    /// `Scene.cs` 870 seeds the local-id counter from `Random.Shared`, and
    /// `AttachToScene` (`SceneObjectGroup.cs` 2386) takes a part's id from it.
    /// The fixture records those ids, so the counter is fixed here and the
    /// record reproduces. `AllocateLocalId` increments before it returns, so the
    /// first admitted part is `LocalIdBase + 1`.
    /// </summary>
    static void SeedIdentifiers(Scene scene)
    {
        var field = typeof(SceneBase).GetField(
            "m_lastAllocatedLocalId",
            BindingFlags.Instance | BindingFlags.NonPublic);
        if (field == null)
            throw new InvalidOperationException("SceneBase.m_lastAllocatedLocalId is missing");
        field.SetValue(scene, LocalIdBase);
    }

    static string Render(List<Step> steps, string revision)
    {
        var payload = new Dictionary<string, object>
        {
            ["revision"] = revision,
            ["filled_cache"] = FilledCache,
            ["empty_cache"] = EmptyCache,
            ["clear_ticks"] = ClearTicks,
            ["margin_ticks"] = Margin,
            ["near_reprioritization"] = NearReprioritization,
            ["exit_reprioritization"] = ExitReprioritization,
            ["steps"] = steps,
        };
        return JsonSerializer.Serialize(payload, new JsonSerializerOptions { WriteIndented = true }) + "\n";
    }

    // ------------------------------------------------------------------ world

    sealed class Step
    {
        public string Name { get; set; }
        public string Scene { get; set; }
        public List<Dictionary<string, object>> Facts { get; set; }
        public List<ViewerLog> Viewers { get; } = new();
    }

    sealed class ViewerLog
    {
        public string Viewer { get; set; }
        public uint Handshake { get; set; }
        public float Range { get; set; }
        public List<string> InView { get; } = new();
        public List<Dictionary<string, object>> Events { get; } = new();
    }

    /// <summary>One region, two viewers and the stored groups they share.</summary>
    sealed class World : IDisposable
    {
        public Scene Scene { get; }
        public LLClientView Owner { get; }
        public LLClientView Other { get; }
        public ScenePresence OwnerPresence { get; }
        public ScenePresence OtherPresence { get; }

        readonly Dictionary<string, SceneObjectGroup> groups = new(StringComparer.Ordinal);
        readonly Dictionary<string, SceneObjectPart> parts = new(StringComparer.Ordinal);
        readonly List<(string Name, SceneObjectGroup Group)> pending = new();
        readonly SQLiteSimulationData store = new();
        readonly string database;
        TestLLUDPServer ownerServer;
        TestLLUDPServer otherServer;
        uint circuit = 710200;
        int stored;

        /// <summary>
        /// The server a viewer's circuit arrived on. Each viewer gets its own,
        /// because `TestLLUDPServer.SendPacket` records a packet instead of
        /// sending it and the list does not say which client it was for.
        /// </summary>
        public TestLLUDPServer Server(LLClientView client) =>
            ReferenceEquals(client, Owner) ? ownerServer : otherServer;

        public World(
            string sceneName,
            bool culling,
            params (string Name, int X, Action<SceneObjectPart> Setup)[] spec)
        {
            database = Path.Combine(
                Path.GetTempPath(),
                "ferroan-viewer-cache-" + Environment.ProcessId + "-" + sceneName + ".db");
            if (File.Exists(database))
                File.Delete(database);
            store.Initialise("Data Source=" + database + ";Version=3;");
            var helpers = new SceneHelpers();
            Scene = helpers.SetupScene(sceneName, RegionId, 1000, 1000);
            SeedIdentifiers(Scene);
            Scene.ObjectsCullingByDistance = culling;
            foreach (var entry in spec)
                Add(entry.Name, entry.X, entry.Setup);
            Admit();

            ownerServer = ClientStackHelpers.AddUdpServer(Scene);
            ownerServer.SupportViewerObjectsCache = true;
            otherServer = ClientStackHelpers.AddUdpServer(Scene);
            otherServer.SupportViewerObjectsCache = true;
            Owner = Client(OwnerId, OwnerSession, FilledCache, 39001, ownerServer);
            Other = Client(OtherId, OtherSession, EmptyCache, 39002, otherServer);
            OwnerPresence = Scene.GetScenePresence(OwnerId);
            OtherPresence = Scene.GetScenePresence(OtherId);
            if (OwnerPresence is null || OtherPresence is null)
                throw new InvalidOperationException("a viewer has no scene presence");
            // A presence draw distance is clamped to 32 and up. Both stand at
            // the same value so the range is the one the fixture names.
            OwnerPresence.DrawDistance = 32.0f;
            OtherPresence.DrawDistance = 32.0f;
        }

        /// <summary>The ticks a step stamps against. One reading per step.</summary>
        public long Now => DateTime.UtcNow.Ticks;

        public IReadOnlyDictionary<string, SceneObjectGroup> Groups => groups;

        public SceneObjectGroup Group(string groupName) => groups[groupName];

        public SceneObjectPart Part(string partName) => parts[partName];

        /// <summary>
        /// The groups this client holds in view, by name. `CheckGroupsInView`
        /// replaces the set at 5922 and a group that leaves it is a kill at
        /// 5930, so the recording says whether the range still covered it.
        /// </summary>
        public List<string> InView(LLClientView client)
        {
            var field = typeof(LLClientView).GetField(
                "GroupsInView",
                BindingFlags.Instance | BindingFlags.NonPublic);
            if (field?.GetValue(client) is not IEnumerable held)
                throw new InvalidOperationException("LLClientView.GroupsInView is missing");
            var names = new List<string>();
            foreach (var entity in held)
            {
                var name = "?";
                foreach (var entry in groups)
                {
                    if (ReferenceEquals(entry.Value, entity))
                    {
                        name = entry.Key;
                        break;
                    }
                }
                names.Add(name);
            }
            names.Sort(StringComparer.Ordinal);
            return names;
        }

        public void Add(string groupName, int x, Action<SceneObjectPart> setup)
        {
            var shape = PrimitiveBaseShape.CreateBox();
            shape.TextureEntry = null;
            var part = new SceneObjectPart(
                OwnerId,
                shape,
                new Vector3(x, 64, 25),
                Quaternion.Identity,
                Vector3.Zero)
            {
                UUID = new UUID("71000000-0000-4000-8000-" + (0x100 + stored).ToString("x12")),
                Name = groupName,
                CreationDate = 1700000000,
                PseudoCRC = 7200 + stored,
            };
            stored++;
            var group = new SceneObjectGroup(part);
            setup(group.RootPart);
            groups[groupName] = group;
            parts[groupName] = group.RootPart;
            pending.Add((groupName, group));
        }

        /// <summary>
        /// Store every pending group and admit what the store reads back, so
        /// the recorded CRC is the stored one (`SQLiteSimulationData.cs` 2388
        /// writes it and 1935–1937 reads it).
        /// </summary>
        public void Admit()
        {
            var revisions = new Dictionary<UUID, int>();
            foreach (var (name, group) in pending)
            {
                revisions[group.UUID] = group.RootPart.PseudoCRC;
                store.StoreObject(group, RegionId);
            }
            pending.Clear();
            var loaded = 0;
            foreach (var group in store.LoadObjects(RegionId))
            {
                if (!revisions.TryGetValue(group.UUID, out var revision))
                    throw new InvalidOperationException("the store returned an unknown part " + group.UUID);
                // The wire CRC is the stored one until an edit revises it.
                if (group.RootPart.PseudoCRC != revision)
                    throw new InvalidOperationException(
                        "the store read back " + group.RootPart.PseudoCRC + " for " + group.Name
                        + " and stored " + revision);
                if (!Scene.AddRestoredSceneObject(group, true, true))
                    throw new InvalidOperationException("the scene refused stored part " + group.UUID);
                groups[group.Name] = group;
                parts[group.Name] = group.RootPart;
                loaded++;
            }
            if (loaded != revisions.Count)
                throw new InvalidOperationException(
                    "stored " + revisions.Count + " parts and loaded " + loaded);
        }

        /// <summary>
        /// `ClientStackHelpers.AddChildClient` with a distinct remote endpoint
        /// per viewer. The helper hard-codes 127.0.0.1:999, and the UDP server
        /// keys a client by that endpoint, so a second viewer through it gets
        /// no presence of its own.
        /// </summary>
        LLClientView Client(
            UUID agent,
            UUID session,
            uint handshake,
            int port,
            TestLLUDPServer server)
        {
            var endpoint = new IPEndPoint(IPAddress.Loopback, port);
            var code = ++circuit;
            var packet = new UseCircuitCodePacket
            {
                CircuitCode = new UseCircuitCodePacket.CircuitCodeBlock
                {
                    Code = code,
                    ID = agent,
                    SessionID = session,
                },
            };
            var bytes = packet.ToBytes();
            var buffer = new UDPPacketBuffer(endpoint);
            buffer.DataLength = bytes.Length;
            Buffer.BlockCopy(bytes, 0, buffer.Data, 0, bytes.Length);
            var data = new AgentCircuitData { AgentID = agent, SessionID = session };
            Scene.AuthenticateHandler.AddNewCircuit(code, data);
            server.PacketReceived(buffer);
            var presence = Scene.GetScenePresence(agent);
            if (presence is null)
                throw new InvalidOperationException("the circuit created no presence for " + agent);
            if (presence.ControllingClient is not LLClientView client)
                throw new InvalidOperationException(
                    "the child circuit has no LLClientView; presence "
                    + presence.UUID
                    + " holds "
                    + (presence.ControllingClient?.GetType().FullName ?? "null"));
            client.IsActive = true;
            // `HandlerRegionHandshakeReply` (LLClientView.cs 9311–9323) copies
            // the region's flags into this field while the cache is on.
            client.m_viewerHandShakeFlags = handshake;
            return client;
        }

        /// <summary>
        /// Move a viewer and drop what the move itself queued, so the recording
        /// holds the culling decision and not the avatar traffic.
        /// </summary>
        public void Move(ScenePresence presence, int x)
        {
            presence.AbsolutePosition = new Vector3(x, 64, 25);
            var back = presence.AbsolutePosition;
            if (back.X != x || back.Y != 64 || back.Z != 25)
                throw new InvalidOperationException(
                    "the presence read back " + back + " after being set to " + x);
            Drain(Owner);
            Drain(Other);
        }

        /// <summary>Drop everything both send paths hold for one viewer.</summary>
        public void Drain(LLClientView client) => Datagrams(client.UDPClient, Server(client));

        /// <summary>`ReprioritizationDistance`, the range term at 5872.</summary>
        public void Reprioritization(float value) => Scene.ReprioritizationDistance = value;

        public void Reprioritize()
        {
            foreach (var client in new[] { Owner, Other })
            {
                client.ReprioritizeUpdates();
                client.FlushPrimUpdates();
            }
        }

        /// <summary>`timeLastChanged` at the supplied ticks.</summary>
        public void Stamp(SceneObjectGroup group, long ticks)
        {
            var field = typeof(SceneObjectGroup).GetField(
                "timeLastChanged",
                BindingFlags.Instance | BindingFlags.NonPublic);
            if (field == null)
                throw new InvalidOperationException("SceneObjectGroup.timeLastChanged is missing");
            field.SetValue(group, ticks);
        }

        public void Send(SceneObjectPart part, LLClientView client)
        {
            client.SendEntityUpdate(part, PrimUpdateFlags.FullUpdate);
            client.FlushPrimUpdates();
        }

        public void Request(SceneObjectPart part, LLClientView client)
        {
            Scene.RequestPrim(part.LocalId, client);
            client.FlushPrimUpdates();
        }

        public void Select(SceneObjectPart part, LLClientView client)
        {
            Scene.SelectPrim(new List<uint> { part.LocalId }, client);
            client.FlushPrimUpdates();
        }

        public void Deselect(SceneObjectPart part, LLClientView client)
        {
            Scene.DeselectPrim(part.LocalId, client);
            client.FlushPrimUpdates();
        }

        public void Toggle(SceneObjectPart part, bool physics) =>
            part.UpdatePrimFlags(physics, false, false, false, false);

        public void Dispose()
        {
            store.Dispose();
            if (File.Exists(database))
                File.Delete(database);
        }
    }
}