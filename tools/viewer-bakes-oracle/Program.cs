// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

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
    static readonly UUID UploaderAsset = new UUID("22222222-2222-4222-8222-222222222222");
    const string UploaderUrl = "http://127.0.0.1:9000/11111111-1111-4111-8111-111111111111-BK";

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
            ["upload"] = Upload(),
            ["validate"] = ValidateCases()
        };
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

    static JsonObject Upload()
    {
        var offer = new LLSDAssetUploadResponse();
        offer.uploader = UploaderUrl;
        offer.state = "upload";
        var complete = new LLSDAssetUploadComplete();
        complete.new_asset = UploaderAsset.ToString();
        complete.new_inventory_item = UUID.Zero;
        complete.state = "complete";
        byte[] body = Encoding.UTF8.GetBytes("bake-body");
        var asset = new AssetBase(UploaderAsset, "Baked Texture", (sbyte)AssetType.Texture, Agent.ToString());
        asset.Data = body;
        asset.Temporary = true;
        asset.Local = true;
        JsonObject document = new JsonObject
        {
            ["offer_llsd"] = LLSDHelpers.SerialiseLLSDReply(offer),
            ["complete_llsd"] = LLSDHelpers.SerialiseLLSDReply(complete),
            ["uploader"] = UploaderUrl,
            ["asset_id"] = UploaderAsset.ToString(),
            ["body_hex"] = Hex(body),
            ["body_sha256"] = Convert.ToHexString(SHA256.HashData(body)).ToLowerInvariant(),
            ["asset"] = new JsonObject
            {
                ["name"] = asset.Name,
                ["type"] = asset.Type,
                ["temporary"] = asset.Temporary,
                ["local"] = asset.Local,
                ["flags"] = (int)asset.Flags,
                ["creator"] = asset.CreatorID,
                ["id"] = asset.ID
            },
            ["addresses"] = new JsonArray
            {
                Address("127.0.0.1", "127.0.0.1"),
                Address("127.0.0.1", "127.0.0.2"),
                Address("10.0.0.1", "10.0.0.1"),
                Address("::1", "::1"),
                Address("127.0.0.1", "::1"),
                Address("127.0.0.1", "::ffff:127.0.0.1")
            },
            ["inventory_item"] = UUID.Zero.ToString(),
            ["state_upload"] = "upload",
            ["state_complete"] = "complete",
            ["max_bytes"] = 6000000
        };
        int emptyStatus = EmptyUploadStatus(out bool emptyCalled);
        document["empty_status"] = emptyStatus;
        document["empty_process_called"] = emptyCalled;
        return document;
    }

    /// <summary>
    /// `SimpleBinaryHandler.Handle` answers 400 for an empty body and returns
    /// before `process`, so the uploader stays registered.
    /// </summary>
    static int EmptyUploadStatus(out bool processCalled)
    {
        processCalled = false;
        bool called = false;
        var handler = new SimpleBinaryHandler(
            "POST", "/empty-BK", (IOSHttpRequest request, IOSHttpResponse response, byte[] data) => called = true);
        handler.MaxDataSize = 6000000;
        var http = new TestOSHttpResponse();
        handler.Handle(new PostedBody("POST", new MemoryStream()), http);
        processCalled = called;
        return http.StatusCode;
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
        public PostedBody(string method, Stream body)
        {
            HttpMethod = method;
            InputStream = body;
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
        public string RawUrl { get; } = "/empty-BK";
        public IPEndPoint RemoteIPEndPoint { get; } = new IPEndPoint(IPAddress.Loopback, 9);
        public IPEndPoint LocalIPEndPoint { get; } = new IPEndPoint(IPAddress.Loopback, 80);
        public Uri Url { get; } = new Uri("http://127.0.0.1/empty-BK");
        public string UriPath { get; } = "/empty-BK";
        public string UserAgent { get; } = "viewer-bakes-oracle";
        public double ArrivalTS => 0;
    }
}
