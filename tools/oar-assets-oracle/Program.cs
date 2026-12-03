// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Globalization;
using System.Reflection;
using RegionInfo = OpenSim.Framework.RegionInfo;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Framework.Serialization;
using OpenSim.Region.CoreModules.World.Archiver;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.Framework.Scenes.Serialization;
using OpenSim.Services.Interfaces;

namespace Ferroan.OarAssetsOracle;

static class Program
{
    const int Batch = 32;
    static readonly UUID EstateOwner = new("00000000-0000-0000-0000-000000000002");
    static readonly UUID Stranger = new("00000000-0000-0000-0000-000000000099");
    static readonly UUID PartId = new("00000000-0000-0000-0000-000000001001");

    static int Main(string[] args)
    {
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        CultureInfo.CurrentUICulture = CultureInfo.InvariantCulture;
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: OarAssetsOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }

        string path = Path.GetFullPath(Path.Combine(args[1], "load.json"));
        string emptyArchive = Path.Combine(Path.GetTempPath(), $"ferroan-oar-assets-{Environment.ProcessId}.oar");
        File.WriteAllBytes(emptyArchive, []);
        string json;
        int count;
        try
        {
            string objectXml = ObjectXml();
            string coalescedXml = CoalescedXml();
            var cases = new List<object>
            {
                Observe("existence-reply", "existence-reply", false, false, "scripted",
                    [new[] { false, true, false }], MixedFiles(), objectXml, coalescedXml, emptyArchive),
                Observe("forced-cache", "forced-cache", true, true, "missing",
                    [], MixedFiles(), objectXml, coalescedXml, emptyArchive),
                Observe("existence-null", "existence-reply", false, false, "null",
                    [], Pair(), objectXml, coalescedXml, emptyArchive),
                Observe("existence-short", "existence-reply", false, false, "empty",
                    [], Pair(), objectXml, coalescedXml, emptyArchive),
                Observe("broken-object", "existence-reply", false, false, "missing",
                    [], [Named("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa7_object.xml", "<not-xml")], objectXml, coalescedXml, emptyArchive),
                Observe("trailing-nul", "existence-reply", false, false, "missing",
                    [], [new InputFile("assets/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa9_object.xml", "", true, [0, 0], "")],
                    objectXml, coalescedXml, emptyArchive),
                Observe("embedded-nul", "existence-reply", false, false, "missing",
                    [], [new InputFile("assets/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaab_object.xml", "", true, [], "after-name")],
                    objectXml, coalescedXml, emptyArchive),
                Observe("coalesced-trailing-nul", "existence-reply", false, false, "missing",
                    [], [new InputFile("assets/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaac_object.xml", "", true, [0, 0], "coalesced")],
                    objectXml, coalescedXml, emptyArchive),
                Observe("empty-coalesced", "existence-reply", false, false, "missing",
                    [], [Named("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa8_object.xml", "<CoalescedObject></CoalescedObject>")],
                    objectXml, coalescedXml, emptyArchive),
                Observe("batch-33", "existence-reply", false, false, "missing",
                    [], BatchFiles(), objectXml, coalescedXml, emptyArchive),
            };
            cases.AddRange(TailCases(objectXml, coalescedXml, emptyArchive));
            count = cases.Count;
            var fixture = new
            {
                revision = args[3],
                estateOwner = EstateOwner.ToString(),
                stranger = Stranger.ToString(),
                objectXml,
                coalescedXml,
                cases,
            };
            var options = new JsonSerializerOptions { WriteIndented = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase };
            json = JsonSerializer.Serialize(fixture, options).ReplaceLineEndings("\n") + "\n";
        }
        finally
        {
            File.Delete(emptyArchive);
        }

        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (!File.Exists(path))
        {
            Console.Error.WriteLine($"oar-assets: missing fixture {path}");
            return 1;
        }
        else
        {
            string stored = File.ReadAllText(path).ReplaceLineEndings("\n");
            if (stored != json)
            {
                Console.Error.WriteLine("oar-assets: fixture differs from the Pin9 observation");
                return 1;
            }
        }

        Console.WriteLine($"oar-assets: {count} cases {args[0]} passed");
        return 0;
    }

    sealed record InputFile(string Path, string Text, bool Object, byte[] Suffix, string Embed);

    static InputFile Named(string name, string text) =>
        new("assets/" + name, text, false, Array.Empty<byte>(), "");

    static InputFile[] MixedFiles() =>
    [
        Named("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1_texture.jp2", "texture-1"),
        Named("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa2_notecard.txt", "note-2"),
        Named("abc_texture.jp2", "short"),
        Named("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa4_unknown.bin", "nope"),
        Named("zzzzzzzz-zzzz-4zzz-8zzz-zzzzzzzzzzz5_texture.jp2", "bad-id"),
        new("assets/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa6_object.xml", "", true, Array.Empty<byte>(), ""),
        Named("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1x_texture.jp2", "trailing-unit"),
    ];

    static InputFile[] Pair() =>
    [
        Named("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbb1_texture.jp2", "one"),
        Named("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbb2_sound.ogg", "two"),
    ];

    static InputFile[] BatchFiles()
    {
        var files = new InputFile[33];
        for (int i = 0; i < files.Length; i++)
        {
            string id = $"cccccccc-cccc-4ccc-8ccc-{i:x12}";
            files[i] = Named(id + "_texture.jp2", ((char)('A' + (i % 26))).ToString());
        }
        return files;
    }

    static SceneObjectGroup BoxedGroup()
    {
        var part = new SceneObjectPart(Stranger, PrimitiveBaseShape.CreateBox(), new Vector3(64, 64, 22),
            Quaternion.Identity, Vector3.Zero)
        {
            UUID = PartId,
            Name = "boxed",
            CreatorID = Stranger,
            CreatorData = string.Empty,
            OwnerID = Stranger,
            LastOwnerID = Stranger,
            GroupID = Stranger,
            CreationDate = 1700000000,
        };
        return new SceneObjectGroup(part);
    }

    /// Tails after the root, for the single-object path and the coalesced path.
    ///
    /// `Utils.BytesToString` drops one trailing NUL before `LoadXml`. A suffix
    /// that must still show a NUL to the parser therefore ends with an extra NUL.
    /// Each case records whether Pin9 stores the asset and the stored bytes.
    static object[] TailCases(string objectXml, string coalescedXml, string emptyArchive)
    {
        (string Name, byte[] Suffix)[] tails =
        [
            ("none", []),
            ("nul", [0, 0]),
            ("space-nul", [32, 0, 0]),
            ("nuls", [0, 0, 0]),
            ("comment", Encoding.UTF8.GetBytes("<!--c-->")),
            ("pi", Encoding.UTF8.GetBytes("<?pi?>")),
            ("text", Encoding.UTF8.GetBytes("junk")),
            ("second-root", Encoding.UTF8.GetBytes("<x/>")),
            ("bom", [0xEF, 0xBB, 0xBF]),
            ("comment-nul", Encoding.UTF8.GetBytes("<!--c-->\0\0")),
            ("pi-nul", Encoding.UTF8.GetBytes("<?pi?>\0\0")),
            ("xml-decl", Encoding.UTF8.GetBytes("<?xml version=\"1.0\"?>")),
            ("unclosed", Encoding.UTF8.GetBytes("<open>")),
            ("bad-comment", Encoding.UTF8.GetBytes("<!-- a--b -->")),
            ("dup-attr", Encoding.UTF8.GetBytes("<x a=\"1\" a=\"2\"/>")),
            ("empty-pi", Encoding.UTF8.GetBytes("<??>")),
            ("cdata", Encoding.UTF8.GetBytes("<![CDATA[hello]]>")),
            ("dup-ns-ref", Encoding.UTF8.GetBytes("<x xmlns:a=\"urn:n\" xmlns:b=\"urn&#x3a;n\" a:q=\"1\" b:q=\"2\"/>")),
            ("cdata-close", Encoding.UTF8.GetBytes("<x>]]></x>")),
            ("xmlns-xml-ref", Encoding.UTF8.GetBytes("<x xmlns:xml=\"http://www.w3.org/XML/1998/namespac&#101;\"/>")),
            ("text-escape", Encoding.UTF8.GetBytes("<x>&amp;</x>")),
            ("attr-ref", Encoding.UTF8.GetBytes("<x a=\"&#65;\"/>")),
            ("xmlns-reserved", Encoding.UTF8.GetBytes("<x xmlns=\"http://www.w3.org/2000/xmlns/\"/>")),
        ];
        var cases = new List<object>();
        int number = 1;
        foreach ((string name, byte[] suffix) in tails)
        {
            foreach ((string embed, string label) in new[] { ("", "object"), ("coalesced", "coalesced") })
            {
                string id = $"eeeeeeee-eeee-4eee-8eee-{number:x12}";
                number++;
                cases.Add(Observe(
                    $"{label}-{name}",
                    "existence-reply",
                    false,
                    false,
                    "missing",
                    [],
                    [new InputFile($"assets/{id}_object.xml", "", embed != "coalesced", suffix, embed)],
                    objectXml,
                    coalescedXml,
                    emptyArchive));
            }
        }
        return cases.ToArray();
    }

    static string ObjectXml() => SceneObjectSerializer.ToOriginalXmlFormat(BoxedGroup());

    static string CoalescedXml()
    {
        var coa = new CoalescedSceneObjects(UUID.Zero);
        coa.Add(BoxedGroup());
        return CoalescedSceneObjectsSerializer.ToXml(coa);
    }

    static object Observe(string name, string mode, bool force, bool cache, string reply, bool[][] scripted,
        InputFile[] files, string objectXml, string coalescedXml, string emptyArchive)
    {
        _ = new SceneManager();
        var assets = new RecordingAssets(reply, scripted);
        var remembered = new RecordingCache();
        var info = new RegionInfo { RegionName = "Fixture" };
        info.EstateSettings.EstateOwner = EstateOwner;
        var scene = new FixtureScene(info);
        scene.RegisterModuleInterface<IAssetService>(assets);
        scene.RegisterModuleInterface<IUserAccountService>(InputProxy.For<IUserAccountService>((method, _) =>
        {
            if (method != "GetUserAccount")
                throw new InvalidOperationException($"unexpected user call {method}");
            return null;
        }));
        if (cache)
            scene.RegisterModuleInterface<IAssetCache>(remembered);

        var options = new Dictionary<string, object>();
        if (force)
            options["forceAssets"] = true;
        var request = new ArchiveReadRequest(scene, emptyArchive, Guid.Empty, options);
        var (successful, failed, skipped, batches) = Load(request, files, objectXml, coalescedXml);

        var stored = new List<object>();
        foreach (RecordingAssets.Row row in assets.Rows)
        {
            stored.Add(new
            {
                id = row.Id,
                type = row.Type,
                sha256 = row.Sha256,
                name = row.Name,
                creatorId = row.CreatorId,
                cached = remembered.Ids.Contains(row.Id),
                ownerId = row.OwnerId,
                creatorPart = row.CreatorPart,
                lastOwnerId = row.LastOwnerId,
                groupId = row.GroupId,
            });
        }

        return new
        {
            name,
            mode,
            forceCache = force,
            cacheAvailable = cache,
            reply,
            scripted,
            files = files.Select(file => new
            {
                path = file.Path,
                text = file.Text,
                @object = file.Object,
                suffix = file.Suffix.Select(b => (int)b).ToArray(),
                embed = file.Embed,
            }).ToArray(),
            successful,
            failed,
            skipped,
            batches,
            existCalls = assets.Calls,
            stored,
        };
    }

    static (int Successful, int Failed, int Skipped, int[] Batches) Load(ArchiveReadRequest request, InputFile[] files, string objectXml, string coalescedXml)
    {
        Type infoType = typeof(ArchiveReadRequest).GetNestedType("assetfileInfo", BindingFlags.Public | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("assetfileInfo not found");
        MethodInfo method = typeof(ArchiveReadRequest).GetMethod("loadNeededAssets", BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException("loadNeededAssets not found");
        FieldInfo pathField = infoType.GetField("path") ?? throw new InvalidOperationException("path field not found");
        FieldInfo dataField = infoType.GetField("data") ?? throw new InvalidOperationException("data field not found");
        Array batch = Array.CreateInstance(infoType, Batch);
        int count = 0;
        int successful = 0;
        int failed = 0;
        int skipped = 0;
        var batches = new List<int>();

        void Flush()
        {
            object[] invoke = [batch, count, successful, failed, skipped];
            method.Invoke(request, invoke);
            successful = (int)invoke[2];
            failed = (int)invoke[3];
            skipped = (int)invoke[4];
            batches.Add(count);
            count = 0;
        }

        foreach (InputFile file in files)
        {
            byte[] data = file.Embed == "coalesced"
                ? Encoding.UTF8.GetBytes(coalescedXml)
                : file.Object ? Encoding.UTF8.GetBytes(objectXml) : Encoding.UTF8.GetBytes(file.Text);
            if (file.Embed == "after-name")
            {
                string xml = Encoding.UTF8.GetString(data);
                const string open = "<Name>";
                int at = xml.IndexOf(open, StringComparison.Ordinal);
                if (at < 0)
                    throw new InvalidOperationException("object xml has no Name");
                data = Encoding.UTF8.GetBytes(xml.Insert(at + open.Length, "\0"));
            }
            if (file.Suffix.Length > 0)
            {
                byte[] with = new byte[data.Length + file.Suffix.Length];
                Buffer.BlockCopy(data, 0, with, 0, data.Length);
                Buffer.BlockCopy(file.Suffix, 0, with, data.Length, file.Suffix.Length);
                data = with;
            }
            object slot = Activator.CreateInstance(infoType);
            pathField.SetValue(slot, file.Path);
            dataField.SetValue(slot, data);
            batch.SetValue(slot, count);
            count++;
            if (count == Batch)
                Flush();
        }
        if (count > 0)
            Flush();
        return (successful, failed, skipped, batches.ToArray());
    }

    static string Tag(string xml, string name)
    {
        string open = "<" + name + ">";
        int at = xml.IndexOf(open, StringComparison.Ordinal);
        if (at < 0)
            return "";
        at += open.Length;
        int end = xml.IndexOf("</" + name + ">", at, StringComparison.Ordinal);
        if (end < 0)
            return "";
        return xml.Substring(at, end - at);
    }

    sealed class FixtureScene(RegionInfo info) : Scene(info)
    {
        protected override IConfigSource GetConfig() => new IniConfigSource();
    }

    sealed class RecordingAssets : IAssetService
    {
        internal sealed record Row(string Id, int Type, string Sha256, string Name, string CreatorId,
            string OwnerId, string CreatorPart, string LastOwnerId, string GroupId);

        readonly string reply;
        readonly bool[][] scripted;
        int scriptedAt;
        internal readonly List<string[]> Calls = [];
        internal readonly List<Row> Rows = [];

        internal RecordingAssets(string reply, bool[][] scripted)
        {
            this.reply = reply;
            this.scripted = scripted;
        }

        public bool[] AssetsExist(string[] ids)
        {
            Calls.Add(ids.ToArray());
            if (reply == "null")
                return null;
            if (reply == "empty")
                return [];
            if (reply == "scripted")
            {
                if (scriptedAt >= scripted.Length)
                    throw new InvalidOperationException("AssetsExist was called more times than scripted");
                return scripted[scriptedAt++];
            }
            return new bool[ids.Length];
        }

        public string Store(AssetBase asset)
        {
            byte[] data = asset.Data ?? [];
            string text = asset.Type == (sbyte)AssetType.Object ? Encoding.UTF8.GetString(data) : "";
            Rows.Add(new Row(
                asset.FullID.ToString(),
                asset.Type,
                Convert.ToHexString(SHA256.HashData(data)).ToLowerInvariant(),
                asset.Name ?? "",
                asset.CreatorID ?? "",
                Tag(text, "OwnerID"),
                Tag(text, "CreatorID"),
                Tag(text, "LastOwnerID"),
                Tag(text, "GroupID")));
            return asset.ID;
        }

        public AssetBase Get(string id) => null;
        public AssetBase Get(string id, string foreign, bool store) => null;
        public AssetMetadata GetMetadata(string id) => null;
        public byte[] GetData(string id) => null;
        public AssetBase GetCached(string id) => null;
        public bool Get(string id, object sender, AssetRetrieved handler) => false;
        public void Get(string id, string foreign, bool store, SimpleAssetRetrieved callback) { }
        public bool UpdateContent(string id, byte[] data) => false;
        public bool Delete(string id) => false;
    }

    sealed class RecordingCache : IAssetCache
    {
        internal readonly HashSet<string> Ids = [];
        public void Cache(AssetBase asset, bool replace = false)
        {
            if (!replace)
                throw new InvalidOperationException("Cache replace was false");
            Ids.Add(asset.FullID.ToString());
        }
        public void CacheNegative(string id) => throw new NotSupportedException();
        public bool Get(string id, out AssetBase asset) { asset = null; return false; }
        public AssetBase GetCached(string id) => null;
        public bool GetFromMemory(string id, out AssetBase asset) { asset = null; return false; }
        public bool Check(string id) => false;
        public void Expire(string id) { }
        public void Clear() { }
    }
}

public class InputProxy : DispatchProxy
{
    Func<string, object[], object> read;
    public static T For<T>(Func<string, object[], object> read) where T : class
    {
        T proxy = Create<T, InputProxy>();
        ((InputProxy)(object)proxy).read = read;
        return proxy;
    }
    protected override object Invoke(MethodInfo method, object[] args) => read(method.Name, args);
}
