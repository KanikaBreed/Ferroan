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
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.CoreModules.World.Media.Moap;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Tests.Common;

namespace Ferroan.ObjectMediaOracle;

/// <summary>
/// Observations of the pinned <c>MoapModule</c>: which capabilities it
/// registers for each shape of <c>[MediaOnAPrim]</c>, the bytes its
/// <c>ObjectMedia</c> get answers, the stored list it leaves behind, and the
/// media list a part copy carries.
/// </summary>
public static class Program
{
    static readonly UUID Agent = new("00000000-0000-0000-0000-0000000000a1");
    static readonly UUID Owner = new("00000000-0000-0000-0000-000000000210");
    static readonly UUID Absent = new("99999999-8888-7777-6666-555555555555");
    static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    static readonly FieldInfo EnabledField =
        typeof(MoapModule).GetField("m_isEnabled", BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("MoapModule has no m_isEnabled");

    static readonly FieldInfo SceneField =
        typeof(MoapModule).GetField("m_scene", BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("MoapModule has no m_scene");

    /// <summary>
    /// <c>OSHttpServer.HttpResponse.DefaultContentType</c> (10), the content
    /// type the pin's own HTTP layer writes when a handler leaves the response
    /// unset: <c>GetHeaders</c> (261–262) emits
    /// <c>Content-Type: {m_contentType ?? DefaultContentType}</c>. Read here
    /// from the pinned assembly rather than transcribed, so the recording
    /// carries the value the layer really sends and a pin that changed it moves
    /// the fixture instead of silently diverging.
    /// </summary>
    static readonly FieldInfo DefaultContentTypeField =
        typeof(OSHttpServer.HttpResponse)
            .GetField("DefaultContentType", BindingFlags.NonPublic | BindingFlags.Static)
        ?? throw new InvalidOperationException("OSHttpServer.HttpResponse has no DefaultContentType");

    public static int Main(string[] args)
    {
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine(
                "usage: ObjectMediaOracle generate|verify <fixtures/object-media> --revision <sha>");
            return 2;
        }
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        string revision = Revision(args);
        string directory = args[1];
        Directory.CreateDirectory(directory);
        JsonObject document = new()
        {
            ["registration"] = Registration(),
            ["gets"] = Gets(),
            ["copy"] = Copy(),
        };
        string text = document.ToJsonString(Json) + "\n";
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();
        if (args[0] == "generate")
        {
            File.WriteAllText(Path.Combine(directory, "cases.json"), text);
            File.WriteAllText(Path.Combine(directory, "digest.txt"), digest + "\n");
            File.WriteAllText(Path.Combine(directory, "revision.txt"), revision + "\n");
            Console.WriteLine($"object-media: {document["registration"]!.AsArray().Count} registrations, "
                + $"{document["gets"]!.AsArray().Count} gets, digest {digest}");
            return 0;
        }
        string stored = File.ReadAllText(Path.Combine(directory, "cases.json"));
        string storedDigest = File.ReadAllText(Path.Combine(directory, "digest.txt")).Trim();
        if (stored != text || storedDigest != digest)
        {
            Console.Error.WriteLine("object-media: fixture does not match this revision");
            return 1;
        }
        string storedRevision = File.Exists(Path.Combine(directory, "revision.txt"))
            ? File.ReadAllText(Path.Combine(directory, "revision.txt")).Trim()
            : "";
        if (storedRevision != revision)
        {
            Console.Error.WriteLine("object-media: revision.txt does not match");
            return 1;
        }
        Console.WriteLine($"object-media: fixture matches at {revision}");
        return 0;
    }

    static string Revision(string[] args)
    {
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--revision")
                return args[i + 1];
        }
        throw new InvalidOperationException("no --revision argument");
    }

    /// <summary>
    /// <c>MoapModule.Initialise</c>, <c>AddRegion</c>, <c>RegionLoaded</c> and
    /// <c>OnRegisterCaps</c> for each shape of <c>[MediaOnAPrim]</c> the module
    /// reads, plus the three non-boolean <c>Enabled</c> values Nini's getter
    /// throws on, plus the shipped <c>RegionServerDefaults.ini</c>.
    /// </summary>
    static JsonArray Registration()
    {
        var cases = new JsonArray
        {
            RegistrationCase("absent-section", null, null),
            RegistrationCase("enabled-true", "MediaOnAPrim", ("Enabled", "true")),
            RegistrationCase("enabled-false", "MediaOnAPrim", ("Enabled", "false")),
            RegistrationCase("section-without-key", "MediaOnAPrim", null),
            // The three shapes the review names whose value is not a boolean.
            // Nini's GetBoolean answers only true and false and throws on the
            // rest, so these rows record the throw rather than a module state:
            // at the pin the region's startup ends here. "yes" stands for the
            // words, "1" for the numeric truthy a looser reader accepts, and
            // the empty value for the one a looser reader mistakes for an
            // absent key.
            RegistrationCase("enabled-yes", "MediaOnAPrim", ("Enabled", "yes")),
            RegistrationCase("enabled-1", "MediaOnAPrim", ("Enabled", "1")),
            RegistrationCase("enabled-empty", "MediaOnAPrim", ("Enabled", "")),
            RegistrationCase("shipped-ini", "SHIPPED", null),
        };
        return cases;
    }

    static JsonObject RegistrationCase(string label, string section, (string Key, string Value)? value)
    {
        IniConfigSource source;
        string described;
        if (section == "SHIPPED")
        {
            source = new IniConfigSource();
            source.Load("data/RegionServerDefaults.ini");
            described = "data/RegionServerDefaults.ini [MediaOnAPrim]";
        }
        else if (section == null)
        {
            source = new IniConfigSource();
            source.AddConfig("Startup");
            described = "no [MediaOnAPrim] section";
        }
        else
        {
            source = new IniConfigSource();
            IConfig config = source.AddConfig(section);
            if (value is { } pair)
                config.Set(pair.Key, pair.Value);
            described = value is null
                ? $"[{section}] with no Enabled key"
                : $"[{section}] {value.Value.Key} = {value.Value.Value}";
        }

        var module = new MoapModule();
        string threw = null;
        string message = null;
        try
        {
            module.Initialise(source);
        }
        catch (Exception ex)
        {
            // Every exception type is recorded rather than filtered, so a pin
            // that threw something other than Nini's ArgumentException shows up
            // here as itself instead of failing the run; the Rust side asserts
            // the type. Nothing between Initialise and the region's load
            // catches this throw (RegionModulesControllerPlugin.cs 401,
            // OpenSimBase.cs 457, LoadRegionsPlugin.cs 131), so the steps
            // below never run at the pin and this row records no module state.
            threw = ex.GetType().FullName;
            message = ex.Message;
        }
        if (threw != null)
        {
            return new JsonObject
            {
                ["label"] = label,
                ["config"] = described,
                ["initialise_threw"] = true,
                ["exception"] = threw,
                ["message"] = message,
                ["module_enabled"] = null,
                ["scene_attached"] = null,
                ["caps"] = null,
                ["paths_distinct"] = null,
            };
        }
        bool enabled = (bool)EnabledField.GetValue(module);
        var scene = NewScene();
        module.AddRegion(scene);
        // `AddRegion` returns before it assigns `m_scene` and before it
        // registers the module interface, so a disabled module attaches to
        // nothing and `RegionLoaded` leaves both events unsubscribed.
        bool attached = SceneField.GetValue(module) != null;
        module.RegionLoaded(scene);
        var server = new OracleServer();
        var caps = new OpenSim.Framework.Capabilities.Caps(
            server, "127.0.0.1", 9000, "/CAPS/oracle/", Agent, "Oracle");
        scene.EventManager.TriggerOnRegisterCaps(Agent, caps);
        Hashtable details = caps.CapsHandlers.GetCapsDetails(false, new List<string>
        {
            "ObjectMedia", "ObjectMediaNavigate",
        });
        IDictionary paths = caps.CapsHandlers.GetCapsLocalPaths();
        var granted = new JsonArray();
        string first = null;
        string second = null;
        foreach (string name in new[] { "ObjectMedia", "ObjectMediaNavigate" })
        {
            if (!details.ContainsKey(name))
                continue;
            string path = paths.Contains(name) ? (string)paths[name] : null;
            // The literal path is not recorded. `OnRegisterCaps` builds it from
            // `UUID.Random()` (108 and 114), so no two runs agree and a byte
            // comparison in `verify` could never hold. Its shape, its listener
            // registration and the two paths being distinct are recorded.
            granted.Add(new JsonObject
            {
                ["name"] = name,
                ["path_is_uuid"] = path != null && path.Length == 37 && path[0] == '/'
                    && UUID.TryParse(path.Substring(1), out _),
                ["listener_has_path"] = path != null && server.Find(path) != null,
            });
            if (first == null)
                first = path;
            else if (second == null)
                second = path;
        }
        return new JsonObject
        {
            ["label"] = label,
            ["config"] = described,
            ["initialise_threw"] = false,
            ["exception"] = null,
            ["message"] = null,
            ["module_enabled"] = enabled,
            ["scene_attached"] = attached,
            ["caps"] = granted,
            ["paths_distinct"] = first != null && second != null && first != second,
        };
    }

    /// <summary>
    /// <c>HandleObjectMediaMessage</c> with a get request for one part state.
    /// The request bytes are the pinned serializer's own.
    /// </summary>
    static JsonArray Gets()
    {
        var cases = new JsonArray
        {
            GetCase("no-media-empty-url", null, Array.Empty<int>(), "", false, "GET"),
            GetCase("no-media-stored-url", null, Array.Empty<int>(), "x-mv:0000000007/00000000-0000-0000-0000-0000000000a1", false, "GET"),
            GetCase("face-zero-flagged", new[] { Entry("https://one.example/a"), null }, new[] { 0 }, "", false, "GET"),
            GetCase("face-two-flagged", new[] { null, Entry("https://two.example/b") }, new[] { 2 }, "https://stored.example/v", false, "GET"),
            GetCase("no-face-flagged", new[] { Entry("https://three.example/c"), Entry("https://four.example/d") }, Array.Empty<int>(), "", false, "GET"),
            // Eight entries on a six-sided box, and only the six sides flagged:
            // the pin's loop stops at nentries = min(len, nsides) (301-307) but
            // returns the whole array, so the two entries above the side count
            // are written whatever their MediaFlags say. Flagging all eight
            // would leave that claim untested.
            GetCase("more-entries-than-sides", Eight(), Enumerable.Range(0, 6).ToArray(), "x-mv:0000000003/00000000-0000-0000-0000-0000000000b2", false, "GET"),
            // Face 0, so the full entry survives the filter and the reply
            // carries every field with a value the other kept faces do not:
            // flagging face 1 would null the only entry and record nothing
            // about the whitelist or the permissions.
            GetCase("whitelist-and-permissions", new[] { Full() }, new[] { 0 }, "", false, "GET"),
            GetCase("default-entry", new[] { new MediaEntry() }, new[] { 0 }, "", false, "GET"),
            GetCase("absent-prim", null, Array.Empty<int>(), "", true, "GET"),
            GetCase("lowercase-verb", null, Array.Empty<int>(), "", false, "get"),
            GetCase("update-verb", null, Array.Empty<int>(), "", false, "UPDATE"),
            GetCase("no-verb", null, Array.Empty<int>(), "", false, ""),
        };
        // The label hash is not guaranteed distinct, and two rows sharing a UUID
        // would make the recording say less than it looks like it says.
        var parts = cases.Select(row => row!["part"]!.GetValue<string>()).ToList();
        if (parts.Count != parts.Distinct().Count())
            throw new InvalidOperationException("two get rows drew the same part UUID");
        return cases;
    }

    /// <summary>
    /// One box group whose UUID comes from its label rather than from the run.
    /// The scene draws a random one otherwise, and <c>verify</c> rebuilds the
    /// document and compares it byte for byte, so nothing recorded may depend on
    /// the run's randomness.
    /// </summary>
    static SceneObjectGroup NewGroup(string label)
    {
        var group = new SceneObjectGroup(
            Owner, new Vector3(128, 128, 22), PrimitiveBaseShape.CreateBox());
        group.UUID = LabelUuid(label);
        return group;
    }

    /// FNV-1a of the label as the last twelve hex digits of a UUID in the range
    /// the other fixed UUIDs here use.
    static UUID LabelUuid(string label)
    {
        uint hash = 2166136261;
        foreach (char c in label)
        {
            hash ^= c;
            hash *= 16777619;
        }
        return new UUID($"71000000-0000-4000-8000-{hash:x8}0a6d");
    }

    static JsonObject GetCase(
        string label, MediaEntry[] media, int[] flags, string url, bool absent, string verb)
    {
        var scene = NewScene();
        var group = NewGroup(label);
        var part = group.RootPart;
        if (media != null)
        {
            var list = new PrimitiveBaseShape.MediaList();
            foreach (MediaEntry entry in media)
                list.Add(entry);
            part.Shape.Media = list;
        }
        var textures = part.Shape.Textures;
        var created = new JsonArray();
        foreach (int face in flags)
        {
            Primitive.TextureEntryFace faceEntry = textures.GetFace((uint)face) ?? textures.CreateFace((uint)face);
            if (textures.GetFace((uint)face) == null)
                created.Add(face);
            faceEntry.MediaFlags = true;
        }
        part.Shape.Textures = textures;
        part.MediaUrl = url;
        bool added = scene.AddNewSceneObject(group, false, false);
        if (!added)
            throw new InvalidOperationException(label + ": the group was not added to the scene");

        var readBack = new JsonArray();
        for (int face = 0; face < part.GetNumberOfSides(); face++)
        {
            Primitive.TextureEntryFace faceEntry = part.Shape.Textures.GetFace((uint)face);
            readBack.Add(faceEntry != null && faceEntry.MediaFlags);
        }

        var (module, server, caps) = EnabledModule(scene);
        // `GetCapsLocalPaths` holds no entry for a name nothing registered, so
        // indexing it with a cast fails with a key or null error that names
        // neither the row nor the path it wanted. The table is the non-generic
        // `IDictionary`, which carries no `TryGetValue` in net10.0 (CS1061), so
        // the guard is `Contains` — the lookup the registration rows above
        // already make of the same table — and an entry that is not a string
        // answers the same named failure as no entry at all. The listener
        // lookup below names its own failure too: a registration that stopped
        // producing the `ObjectMedia` path is a change in the pin this oracle
        // has to report by name, in `generate` and in `verify` alike, rather
        // than as a cast.
        IDictionary paths = caps.CapsHandlers.GetCapsLocalPaths();
        object granted = paths.Contains("ObjectMedia") ? paths["ObjectMedia"] : null;
        string path = granted as string
            ?? throw new InvalidOperationException(label
                + ": the pin registered no ObjectMedia path, so the get has none to post to");
        ISimpleStreamHandler handler = server.Find(path)
            ?? throw new InvalidOperationException(label + ": the ObjectMedia path is not on the listener");
        // The scene draws the group's own UUID, so the request names the part
        // that was added, except in the absent case, which names one that was
        // not.
        UUID prim = absent ? Absent : part.UUID;
        var request = new OSDMap { ["verb"] = verb, ["object_id"] = prim };
        string xml = OSDParser.SerializeLLSDXmlString(request);
        byte[] body = Encoding.UTF8.GetBytes(xml);
        var response = new TestOSHttpResponse();
        handler.Handle(new PostedBody("POST", path, IPAddress.Loopback, new MemoryStream(body)), response);

        MediaEntry[] after = part.Shape.Media == null
            ? null
            : part.Shape.Media.ToArray();
        var faces = new JsonArray();
        if (after != null)
        {
            foreach (MediaEntry entry in after)
                faces.Add(Describe(entry));
        }
        return new JsonObject
        {
            ["label"] = label,
            ["verb"] = verb,
            // The UUID the scene holds the part under, which is not the UUID
            // the request names in the absent case. A replay builds the frame
            // from this and sends `request` as recorded, so the absent case
            // asks for a part the frame does not hold.
            ["part"] = part.UUID.ToString(),
            ["prim"] = prim.ToString(),
            ["request"] = xml,
            ["input_entries"] = DescribeAll(media),
            ["url"] = url,
            ["sides"] = part.GetNumberOfSides(),
            ["created_faces"] = created,
            ["media_flags_read_back"] = readBack,
            ["status"] = response.StatusCode,
            // The content type the pin's response carries on the wire. The
            // module sets none on any path, so this is the layer's default,
            // read from the pinned assembly (see DefaultContentTypeField);
            // a handler that did set one would be recorded as set.
            ["content_type"] = response.ContentType
                ?? (string)DefaultContentTypeField.GetValue(null),
            ["body"] = response.RawBuffer == null ? null : Encoding.UTF8.GetString(response.RawBuffer),
            ["body_sha256"] = response.RawBuffer == null
                ? null
                : Convert.ToHexString(SHA256.HashData(response.RawBuffer)).ToLowerInvariant(),
            ["stored_media_after"] = after == null ? null : faces,
        };
    }

    /// <summary>
    /// <c>SceneObjectPart.Copy</c> through <c>OnSceneObjectPartCopy</c>: the
    /// copy's media list holds the same entries as distinct objects, and a null
    /// entry stays null.
    /// </summary>
    static JsonObject Copy()
    {
        var scene = NewScene();
        var group = NewGroup("part-copy");
        var part = group.RootPart;
        var source = new PrimitiveBaseShape.MediaList
        {
            Entry("https://source.example/a"),
            null,
            Entry("https://source.example/b"),
        };
        part.Shape.Media = source;
        var textures = part.Shape.Textures;
        part.Shape.Textures = textures;
        scene.AddNewSceneObject(group, false, false);

        var (module, _, _) = EnabledModule(scene);
        SceneObjectPart dupe = part.Copy(7, Agent, Owner, 0, false);

        var before = new JsonArray();
        foreach (MediaEntry entry in source)
            before.Add(Describe(entry));
        var after = new JsonArray();
        PrimitiveBaseShape.MediaList copied = dupe.Shape.Media;
        if (copied != null)
        {
            foreach (MediaEntry entry in copied)
                after.Add(Describe(entry));
        }
        bool distinct = copied != null && source.Count == copied.Count;
        if (distinct)
        {
            for (int i = 0; i < source.Count; i++)
            {
                if (source[i] == null || copied[i] == null)
                {
                    if (source[i] != copied[i])
                        distinct = false;
                    continue;
                }
                if (ReferenceEquals(source[i], copied[i]))
                    distinct = false;
            }
        }
        // Change the copy's first entry and read the source back: the pin's
        // dupe goes through OSD, so the two lists do not share an entry.
        string sourceAfterEdit = null;
        if (copied != null && copied.Count > 0 && copied[0] != null)
        {
            copied[0].CurrentURL = "https://edited.example/";
            sourceAfterEdit = source[0]?.CurrentURL;
        }
        return new JsonObject
        {
            ["label"] = "part-copy",
            ["source_faces"] = before,
            ["copy_faces"] = after,
            ["copy_media_null"] = copied == null,
            ["entries_distinct_objects"] = distinct,
            ["source_url_after_copy_edit"] = sourceAfterEdit,
            ["module_interface"] = module.GetType().Name,
        };
    }

    static (MoapModule module, OracleServer server, OpenSim.Framework.Capabilities.Caps caps)
        EnabledModule(Scene scene)
    {
        var source = new IniConfigSource();
        source.AddConfig("MediaOnAPrim").Set("Enabled", "true");
        var module = new MoapModule();
        module.Initialise(source);
        module.AddRegion(scene);
        module.RegionLoaded(scene);
        var server = new OracleServer();
        var caps = new OpenSim.Framework.Capabilities.Caps(
            server, "127.0.0.1", 9000, "/CAPS/oracle/", Agent, "Oracle");
        scene.EventManager.TriggerOnRegisterCaps(Agent, caps);
        return (module, server, caps);
    }

    static MediaEntry Entry(string url) => new()
    {
        CurrentURL = url,
        HomeURL = url,
        AutoPlay = true,
        AutoLoop = false,
        AutoScale = true,
        AutoZoom = false,
        EnableAlterntiveImage = false,
        InteractOnFirstClick = true,
        Controls = (MediaControls)1,
        ControlPermissions = (MediaPermission)2,
        InteractPermissions = (MediaPermission)0,
        Height = 128,
        Width = 256,
        EnableWhiteList = false,
        WhiteList = null,
    };

    static MediaEntry Full() => new()
    {
        CurrentURL = "https://full.example/e",
        HomeURL = "https://full.example/home",
        AutoPlay = false,
        AutoLoop = true,
        AutoScale = false,
        AutoZoom = true,
        EnableAlterntiveImage = true,
        InteractOnFirstClick = false,
        Controls = (MediaControls)3,
        ControlPermissions = (MediaPermission)1,
        InteractPermissions = (MediaPermission)2,
        Height = 64,
        Width = 512,
        EnableWhiteList = true,
        WhiteList = new[] { "https://ok.example/*", "other.example" },
    };

    static MediaEntry[] Eight()
    {
        var entries = new MediaEntry[8];
        for (int i = 0; i < entries.Length; i++)
            entries[i] = Entry($"https://eight.example/{i}");
        return entries;
    }

    /// <summary>
    /// The stored list as recorded, or JSON null when the part has no media
    /// list at all. The two are different branches of the pin's get (297 and
    /// 321–324), and `parse_media` keeps them apart the same way.
    /// </summary>
    static JsonNode DescribeAll(MediaEntry[] media)
    {
        if (media == null)
            return null;
        var items = new JsonArray();
        foreach (MediaEntry entry in media)
            items.Add(Describe(entry));
        return items;
    }

    static JsonObject Describe(MediaEntry me) => me == null
        ? null
        : new JsonObject
        {
            ["alt_image_enable"] = me.EnableAlterntiveImage,
            ["auto_loop"] = me.AutoLoop,
            ["auto_play"] = me.AutoPlay,
            ["auto_scale"] = me.AutoScale,
            ["auto_zoom"] = me.AutoZoom,
            ["controls"] = (int)me.Controls,
            ["current_url"] = me.CurrentURL,
            ["first_click_interact"] = me.InteractOnFirstClick,
            ["height_pixels"] = me.Height,
            ["home_url"] = me.HomeURL,
            ["perms_control"] = (int)me.ControlPermissions,
            ["perms_interact"] = (int)me.InteractPermissions,
            ["whitelist"] = me.WhiteList == null
                ? null
                : new JsonArray(me.WhiteList.Select(w => (JsonNode)w).ToArray()),
            ["whitelist_enable"] = me.EnableWhiteList,
            ["width_pixels"] = me.Width,
        };

    sealed class FixtureScene(RegionInfo info, IConfigSource config) : Scene(info)
    {
        protected override IConfigSource GetConfig() => config;
    }

    static FixtureScene NewScene()
    {
        var config = new IniConfigSource();
        config.AddConfig("Startup");
        return new FixtureScene(new RegionInfo { RegionName = "Fixture" }, config);
    }

    /// <summary>A listener that never binds. It exposes its simple handlers by path.</summary>
    sealed class OracleServer : BaseHttpServer
    {
        public OracleServer()
            : base(9000) { }

        public ISimpleStreamHandler Find(string path)
        {
            return m_simpleStreamHandlers.TryGetValue(path, out ISimpleStreamHandler handler) ? handler : null;
        }
    }

    /// <summary>Enough of <see cref="IOSHttpRequest"/> for the capability handler.</summary>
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
        public long ContentLength => InputStream?.Length ?? 0;
        public long ContentLength64 => ContentLength;
        public string ContentType { get; } = "text/xml";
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
        public string UserAgent { get; } = "object-media-oracle";
        public double ArrivalTS => 0;
    }
}