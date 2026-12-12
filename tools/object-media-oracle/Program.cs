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
using OpenMetaverse.Messages.Linden;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.CoreModules.World.Media.Moap;
using OpenSim.Region.CoreModules.World.Permissions;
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
            ["updates"] = Updates(),
            ["navigates"] = Navigates(),
            ["script_sets"] = ScriptSets(),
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
                + $"{document["gets"]!.AsArray().Count} gets, {document["updates"]!.AsArray().Count} updates, "
                + $"{document["navigates"]!.AsArray().Count} navigates, "
                + $"{document["script_sets"]!.AsArray().Count} script sets, digest {digest}");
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

        var (module, server, caps) = EnabledModule(scene, Agent);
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

        var (module, _, _) = EnabledModule(scene, Agent);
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

    /// <summary>
    /// The update's observations (Q609): <c>HandleObjectMediaUpdate</c>
    /// (347–448) through the capability the pin registers, with the request
    /// bytes the pin's own <c>ObjectMediaUpdate.Serialize</c> writes. The set
    /// covers TB243's four stored versions — the empty value's first version,
    /// the short value's <c>Substring</c> throw, the nonnumeric slice's
    /// <c>int.Parse</c> throw and the foreign prefix that parses at offset 5
    /// and is rewritten as <c>x-mv:</c> — the version's ends (the wrap and the
    /// value whose eleven-character body slices to a parseable ten), the
    /// gates' two answers, the all-gated-away walk that writes no face and
    /// still answers 200 with the version bumped, the listless store, and the
    /// shapes the handler answers before any face: too many faces, a missing
    /// or empty data list, and an absent part. Every row records the stored
    /// list, the texture flags and the version after the call, so a partial
    /// write — the faces before a version throw — is recorded as the pin
    /// leaves it in memory.
    /// </summary>
    static JsonArray Updates()
    {
        var cases = new JsonArray
        {
            UpdateCase(
                "owner-writes-stored-and-null",
                new[] { Entry("https://stored.example/0"), null },
                new[] { 0 },
                "x-mv:0000000004/old",
                Owner,
                new[] { Entry("https://new.example/0"), Entry("https://new.example/1") }),
            UpdateCase(
                "stranger-skips-stored-writes-null",
                new[] { Entry("https://stored.example/0"), null },
                new[] { 0 },
                "x-mv:0000000004/old",
                Agent,
                new[] { Entry("https://new.example/0"), Entry("https://new.example/1") }),
            // The all-gated-away walk: every stored face carries an entry,
            // so `CanControlPrimMedia` reads the entry and refuses the
            // stranger on both (the everyone mask carries no Modify), and
            // no face is written — yet the walk still completes: the
            // put-back restores the input texture, the version bumps and
            // the answer is 200. This is the shape a viewer sees when a
            // stranger sends an update to a fully media-set prim.
            UpdateCase(
                "stranger-skips-all-stored-faces",
                new[] { Entry("https://stored.example/0"), Entry("https://stored.example/1") },
                new[] { 0, 1 },
                "x-mv:0000000004/old",
                Agent,
                new[] { Entry("https://new.example/0"), Entry("https://new.example/1") }),
            UpdateCase(
                "listless-store",
                null,
                Array.Empty<int>(),
                "",
                Owner,
                new[] { Entry("https://first.example/0"), null, Entry("https://third.example/2") }),
            // The listless door runs no permission check, and that is the
            // pin's own shape: `CanControlPrimMedia`'s gate lives only in
            // the existing-list branch (415), because a prim with no media
            // list carries no entry to control. A stranger writing the first
            // media to a listless prim is stored and answered 200 exactly as
            // the owner is — the self-review's evidence row for the parity
            // the code comment records.
            UpdateCase(
                "stranger-listless-store",
                null,
                Array.Empty<int>(),
                "",
                Agent,
                new[] { Entry("https://first.example/0"), null, Entry("https://third.example/2") }),
            UpdateCase(
                "stored-entry-empty-url-first-version",
                new[] { Entry("https://a.example/0") },
                new[] { 0 },
                "",
                Owner,
                new[] { Entry("https://b.example/0") }),
            UpdateCase(
                "short-version-throws",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                "x-mv:12",
                Owner,
                new[] { Entry("https://new.example/0") }),
            UpdateCase(
                "nonnumeric-version-throws",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                "x-mv:abcdefghij/x",
                Owner,
                new[] { Entry("https://new.example/0") }),
            UpdateCase(
                "foreign-prefix-version-rewritten",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                // A five-character prefix whose ten characters at offset 5
                // parse: the version increments and the column is rewritten
                // as `x-mv:` whatever the prefix was.
                "abcde0000000007/x",
                Owner,
                new[] { Entry("https://new.example/0") }),
            UpdateCase(
                "version-wraps-at-max",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                "x-mv:2147483647/x",
                Owner,
                new[] { Entry("https://new.example/0") }),
            UpdateCase(
                "version-min-slices-to-parse",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                "x-mv:-2147483648/x",
                Owner,
                new[] { Entry("https://new.example/0") }),
            UpdateCase(
                "too-many-faces",
                new[] { Entry("https://stored.example/0"), null },
                new[] { 0 },
                "x-mv:0000000002/old",
                Owner,
                Enumerable.Range(0, 7).Select(i => Entry($"https://seven.example/{i}")).ToArray()),
            UpdateCase(
                "request-shorter-than-stored",
                new[]
                {
                    Entry("https://a.example/0"),
                    Entry("https://b.example/1"),
                    Entry("https://c.example/2"),
                    Entry("https://d.example/3"),
                },
                new[] { 0, 1 },
                "x-mv:0000000002/old",
                Owner,
                new[] { Entry("https://x.example/0"), Entry("https://y.example/1") }),
            UpdateCase(
                "missing-data-key",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                "x-mv:0000000003/old",
                Owner,
                null,
                omitDataKey: true),
            UpdateCase(
                "empty-data-array",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                "x-mv:0000000003/old",
                Owner,
                Array.Empty<MediaEntry>()),
            UpdateCase(
                "absent-part",
                new[] { Entry("https://stored.example/0") },
                new[] { 0 },
                "x-mv:0000000003/old",
                Owner,
                new[] { Entry("https://new.example/0") },
                prim: Absent),
        };
        RequireDistinctParts(cases);
        return cases;
    }

    /// <summary>
    /// One update observation. <paramref name="faceMedia"/> is the request's
    /// face list — a null entry in it is the wire's cleared face, and an empty
    /// array is the wire's shape for a null <c>FaceMedia</c>.
    /// <paramref name="omitDataKey"/> builds the map without the data key at
    /// all, and <paramref name="prim"/> names a part other than the one the
    /// scene holds.
    /// </summary>
    static JsonObject UpdateCase(
        string label,
        MediaEntry[] media,
        int[] flags,
        string url,
        UUID caller,
        MediaEntry[] faceMedia,
        bool omitDataKey = false,
        UUID? prim = null)
    {
        var (scene, part, inputFlags) = WriteSetup(label, media, flags, url);
        JsonNode inputEntries = DescribeAll(media);
        var (_, server, caps) = EnabledModule(scene, caller);
        UUID named = prim ?? part.UUID;
        string xml;
        if (omitDataKey)
        {
            // The shape `ObjectMediaUpdate.Deserialize` reads to a null
            // `FaceMedia` whose `.Length` at 369 throws.
            var map = new OSDMap();
            map["verb"] = OSD.FromString("UPDATE");
            map["object_id"] = OSD.FromUUID(named);
            xml = OSDParser.SerializeLLSDXmlString(map);
        }
        else
        {
            xml = OSDParser.SerializeLLSDXmlString(
                new ObjectMediaUpdate { PrimID = named, FaceMedia = faceMedia }.Serialize());
        }
        var response = Post(server, CapPath(label, caps, "ObjectMedia"), xml);
        return WriteRow(label, caller, part, inputEntries, url, inputFlags, xml, response, named);
    }

    /// <summary>
    /// The navigate's observations (Q609): <c>HandleObjectMediaNavigateMessage</c>
    /// (460–541) through the capability the pin registers, with the request
    /// bytes the pin's own <c>ObjectMediaNavigateMessage.Serialize</c> writes.
    /// The set covers the gate's three answers — a bit that answers, no bit,
    /// and the owner bit from a stranger — the null list and the null entry
    /// the handler answers before writing, the whitelist's four shapes (the
    /// schemeless prefix that allows, the host wildcard, the foreign host
    /// that refuses, and the scheme-prefixed entry the schemeless comparison
    /// matches nothing against), the null list its enabled flag still reads,
    /// the face bounds, the keys the message can omit (the indexer's undef
    /// the deserializer coerces), the empty URL the pin writes, and an
    /// absent part.
    /// </summary>
    static JsonArray Navigates()
    {
        var cases = new JsonArray
        {
            NavigateCase(
                "anyone-bit-stranger",
                new[] { Interact(4, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://nav.example/1",
                0),
            NavigateCase(
                "owner-bit-owner",
                new[] { Interact(1, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Owner,
                "https://nav.example/2",
                0),
            NavigateCase(
                "owner-bit-stranger",
                new[] { Interact(1, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://nav.example/3",
                0),
            NavigateCase(
                "no-bits",
                new[] { Interact(0, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Owner,
                "https://nav.example/4",
                0),
            NavigateCase(
                "null-entry-face",
                new[] { Entry("https://stored.example/a"), null },
                new[] { 0, 1 },
                "x-mv:0000000002/old",
                Agent,
                "https://nav.example/5",
                1),
            NavigateCase(
                "no-list",
                null,
                Array.Empty<int>(),
                "x-mv:0000000002/old",
                Agent,
                "https://nav.example/6",
                0),
            NavigateCase(
                "whitelist-allow",
                new[] { Whitelisted(new[] { "ok.example/*" }) },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://ok.example/page",
                0),
            NavigateCase(
                "whitelist-host-wildcard",
                new[] { Whitelisted(new[] { "*example" }) },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://ok.example/page",
                0),
            NavigateCase(
                "whitelist-deny",
                new[] { Whitelisted(new[] { "other.example/*" }) },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://ok.example/page",
                0),
            // The scheme quirk, recorded because the matching compares the
            // schemeless `Authority + AbsolutePath` against the entry as
            // written: a scheme-prefixed entry matches nothing, so the
            // viewer's own URL is refused here and allowed by `whitelist-allow`
            // without the scheme (588–625).
            NavigateCase(
                "whitelist-scheme-entry-matches-nothing",
                new[] { Whitelisted(new[] { "https://ok.example/*" }) },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://ok.example/page",
                0),
            NavigateCase(
                "whitelist-enabled-null-list",
                new[] { WhitelistEnabledNullList() },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://ok.example/page",
                0),
            NavigateCase(
                "face-past-sides",
                new[] { Interact(4, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://nav.example/7",
                7),
            NavigateCase(
                "negative-face",
                new[] { Interact(4, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://nav.example/8",
                -1),
            NavigateCase(
                "missing-keys",
                new[] { Interact(4, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "",
                0,
                missingKeys: true),
            NavigateCase(
                "empty-url",
                new[] { Interact(4, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "",
                0),
            NavigateCase(
                "absent-part",
                new[] { Interact(4, "https://stored.example/a") },
                new[] { 0 },
                "x-mv:0000000002/old",
                Agent,
                "https://nav.example/9",
                0,
                prim: Absent),
        };
        RequireDistinctParts(cases);
        return cases;
    }

    /// <summary>
    /// One navigate observation. <paramref name="missingKeys"/> posts the
    /// empty map instead: the deserializer's indexer reads undef for every
    /// key, the URL the empty string, the part <c>UUID.Zero</c> and the face
    /// 0 — the same coercions the Rust reader makes.
    /// </summary>
    static JsonObject NavigateCase(
        string label,
        MediaEntry[] media,
        int[] flags,
        string url,
        UUID caller,
        string navUrl,
        int face,
        bool missingKeys = false,
        UUID? prim = null)
    {
        var (scene, part, inputFlags) = WriteSetup(label, media, flags, url);
        JsonNode inputEntries = DescribeAll(media);
        var (_, server, caps) = EnabledModule(scene, caller);
        UUID named = prim ?? part.UUID;
        string xml = missingKeys
            ? OSDParser.SerializeLLSDXmlString(new OSDMap())
            : OSDParser.SerializeLLSDXmlString(
                new ObjectMediaNavigateMessage { URL = navUrl, PrimID = named, Face = face }
                    .Serialize());
        var response = Post(server, CapPath(label, caps, "ObjectMediaNavigate"), xml);
        var row = WriteRow(label, caller, part, inputEntries, url, inputFlags, xml, response, named);
        row["nav_url"] = navUrl;
        row["face"] = face;
        return row;
    }

    /// <summary>
    /// The script door's observations (Q609): <c>SetMediaEntry</c> (177–206)
    /// and <c>ClearMediaEntry</c> (208–211) called directly, as the script
    /// engine calls them. The door runs no permission check — the script
    /// engine's own gate is not this door's — and its version takes
    /// <c>UUID.Zero</c> whatever the caller. A face the side count refuses
    /// throws out of the door to its caller; the row records the throw and
    /// the state the throw left.
    /// </summary>
    static JsonArray ScriptSets()
    {
        var cases = new JsonArray
        {
            ScriptCase(
                "set-on-listless",
                null,
                Array.Empty<int>(),
                "",
                "set",
                2,
                Entry("https://set.example/2")),
            ScriptCase(
                "clear-on-listless",
                null,
                Array.Empty<int>(),
                "",
                "clear",
                2,
                null),
            ScriptCase(
                "set-on-existing",
                new[] { Entry("https://a.example/0"), null },
                new[] { 0 },
                "x-mv:0000000003/old",
                "set",
                1,
                Entry("https://b.example/1")),
            ScriptCase(
                "clear-existing",
                new[] { Entry("https://a.example/0"), Entry("https://c.example/1") },
                new[] { 0, 1 },
                "x-mv:0000000005/old",
                "clear",
                0,
                null),
            ScriptCase(
                "set-version-wrap",
                new[] { Entry("https://a.example/0") },
                new[] { 0 },
                "x-mv:2147483647/x",
                "set",
                0,
                Entry("https://b.example/0")),
            ScriptCase(
                "set-face-past-sides",
                new[] { Entry("https://a.example/0") },
                new[] { 0 },
                "x-mv:0000000001/old",
                "set",
                7,
                Entry("https://b.example/7")),
            ScriptCase(
                "set-negative-face",
                new[] { Entry("https://a.example/0") },
                new[] { 0 },
                "x-mv:0000000001/old",
                "set",
                -1,
                Entry("https://b.example/-1")),
        };
        RequireDistinctParts(cases);
        return cases;
    }

    static JsonObject ScriptCase(
        string label,
        MediaEntry[] media,
        int[] flags,
        string url,
        string call,
        int face,
        MediaEntry entry)
    {
        var (scene, part, inputFlags) = WriteSetup(label, media, flags, url);
        JsonNode inputEntries = DescribeAll(media);
        var source = new IniConfigSource();
        source.AddConfig("MediaOnAPrim").Set("Enabled", "true");
        var module = new MoapModule();
        module.Initialise(source);
        module.AddRegion(scene);
        module.RegionLoaded(scene);
        string threw = null;
        string message = null;
        try
        {
            if (call == "set")
                module.SetMediaEntry(part, face, entry);
            else
                module.ClearMediaEntry(part, face);
        }
        catch (Exception ex)
        {
            // Every exception type is recorded rather than filtered, so a pin
            // that threw something other than the face check's argument
            // exception shows up here as itself.
            threw = ex.GetType().FullName;
            message = ex.Message;
        }
        MediaEntry[] after = part.Shape.Media == null ? null : part.Shape.Media.ToArray();
        var faces = new JsonArray();
        if (after != null)
        {
            foreach (MediaEntry stored in after)
                faces.Add(Describe(stored));
        }
        return new JsonObject
        {
            ["label"] = label,
            ["call"] = call,
            ["face"] = face,
            ["entry"] = entry == null ? null : Describe(entry),
            ["part"] = part.UUID.ToString(),
            ["input_entries"] = inputEntries,
            ["url"] = url,
            ["sides"] = part.GetNumberOfSides(),
            ["input_flags"] = inputFlags,
            ["threw"] = threw,
            ["message"] = message,
            ["stored_media_after"] = after == null ? null : faces,
            ["url_after"] = part.MediaUrl,
            ["media_flags_read_back"] = FlagsReadBack(part),
        };
    }

    /// <summary>
    /// The part every write observation starts from: one box group with the
    /// label's UUID, the recorded media list, texture flags and URL, and the
    /// masks that give its owner Modify and no one else any. The pin's
    /// <c>AggregatePerms</c> runs lazily on the first effective-permission
    /// read, so setting the masks before the add is enough.
    /// </summary>
    static (Scene scene, SceneObjectPart part, JsonArray inputFlags) WriteSetup(
        string label, MediaEntry[] media, int[] flags, string url)
    {
        var scene = NewScene();
        var group = NewGroup(label);
        var part = group.RootPart;
        // The framework's mask, the one `AggregatePerms` reads through its
        // alias: `All` gives the owner Modify and leaves everyone with
        // Transfer only, so the gates' two answers are the masks' two.
        part.OwnerMask = (uint)OpenSim.Framework.PermissionMask.All;
        part.BaseMask = (uint)OpenSim.Framework.PermissionMask.All;
        if (media != null)
        {
            var list = new PrimitiveBaseShape.MediaList();
            foreach (MediaEntry entry in media)
                list.Add(entry);
            part.Shape.Media = list;
        }
        var textures = part.Shape.Textures;
        var input = new JsonArray();
        for (int face = 0; face < part.GetNumberOfSides(); face++)
        {
            Primitive.TextureEntryFace faceEntry =
                textures.GetFace((uint)face) ?? textures.CreateFace((uint)face);
            bool flagged = Array.IndexOf(flags, face) >= 0;
            faceEntry.MediaFlags = flagged;
            input.Add(flagged);
        }
        part.Shape.Textures = textures;
        part.MediaUrl = url;
        bool added = scene.AddNewSceneObject(group, false, false);
        if (!added)
            throw new InvalidOperationException(label + ": the group was not added to the scene");
        return (scene, part, input);
    }

    /// <summary>
    /// The row every cap write observation shares: the caller and the part's
    /// owner and masks the replay reproduces, the request as recorded, the
    /// answer, and the stored list, flags and version after the call. The
    /// content type is the pin's HTTP layer default, read from the assembly
    /// as the get rows read it.
    /// </summary>
    static JsonObject WriteRow(
        string label,
        UUID caller,
        SceneObjectPart part,
        JsonNode inputEntries,
        string url,
        JsonArray inputFlags,
        string xml,
        TestOSHttpResponse response,
        UUID named)
    {
        MediaEntry[] after = part.Shape.Media == null ? null : part.Shape.Media.ToArray();
        var faces = new JsonArray();
        if (after != null)
        {
            foreach (MediaEntry entry in after)
                faces.Add(Describe(entry));
        }
        return new JsonObject
        {
            ["label"] = label,
            ["caller"] = caller.ToString(),
            ["owner"] = part.OwnerID.ToString(),
            ["owner_mask"] = part.OwnerMask,
            ["base_mask"] = part.BaseMask,
            ["part"] = part.UUID.ToString(),
            ["prim"] = named.ToString(),
            ["request"] = xml,
            ["input_entries"] = inputEntries,
            ["url"] = url,
            ["sides"] = part.GetNumberOfSides(),
            ["input_flags"] = inputFlags,
            ["status"] = response.StatusCode,
            ["content_type"] = response.ContentType
                ?? (string)DefaultContentTypeField.GetValue(null),
            ["body"] = response.RawBuffer == null ? null : Encoding.UTF8.GetString(response.RawBuffer),
            ["body_sha256"] = response.RawBuffer == null
                ? null
                : Convert.ToHexString(SHA256.HashData(response.RawBuffer)).ToLowerInvariant(),
            ["stored_media_after"] = after == null ? null : faces,
            ["url_after"] = part.MediaUrl,
            ["media_flags_read_back"] = FlagsReadBack(part),
        };
    }

    static JsonArray FlagsReadBack(SceneObjectPart part)
    {
        var readBack = new JsonArray();
        for (int face = 0; face < part.GetNumberOfSides(); face++)
        {
            Primitive.TextureEntryFace faceEntry = part.Shape.Textures.GetFace((uint)face);
            readBack.Add(faceEntry != null && faceEntry.MediaFlags);
        }
        return readBack;
    }

    /// <summary>
    /// The local path one capability name registered, or the named failure
    /// the get rows already make of the same table.
    /// </summary>
    static string CapPath(string label, OpenSim.Framework.Capabilities.Caps caps, string name)
    {
        IDictionary paths = caps.CapsHandlers.GetCapsLocalPaths();
        object granted = paths.Contains(name) ? paths[name] : null;
        return granted as string
            ?? throw new InvalidOperationException(label + $": the pin registered no {name} path");
    }

    static TestOSHttpResponse Post(OracleServer server, string path, string xml)
    {
        ISimpleStreamHandler handler = server.Find(path)
            ?? throw new InvalidOperationException(path + ": the path is not on the listener");
        byte[] body = Encoding.UTF8.GetBytes(xml);
        var response = new TestOSHttpResponse();
        handler.Handle(new PostedBody("POST", path, IPAddress.Loopback, new MemoryStream(body)), response);
        return response;
    }

    static void RequireDistinctParts(JsonArray cases)
    {
        var parts = cases.Select(row => row!["part"]!.GetValue<string>()).ToList();
        if (parts.Count != parts.Distinct().Count())
            throw new InvalidOperationException("two rows in one section drew the same part UUID");
    }

    static MediaEntry Interact(int perms, string url) => new()
    {
        CurrentURL = url,
        HomeURL = url,
        InteractPermissions = (MediaPermission)perms,
    };

    static MediaEntry Whitelisted(string[] list) => new()
    {
        CurrentURL = "https://ok.example/start",
        HomeURL = "https://ok.example/start",
        InteractPermissions = (MediaPermission)4,
        EnableWhiteList = true,
        WhiteList = list,
    };

    static MediaEntry WhitelistEnabledNullList() => new()
    {
        CurrentURL = "https://stored.example/a",
        InteractPermissions = (MediaPermission)4,
        EnableWhiteList = true,
        WhiteList = null,
    };

    /// <summary>
    /// The enabled module on one scene, registered for the caps as <paramref name="caller"/>
    /// so the handlers' agent is the caller, plus the permissions the update
    /// and the navigate gates run through. <c>DefaultPermissionsModule.AddRegion</c>
    /// subscribes its <c>CanControlPrimMedia</c>/<c>CanInteractWithPrimMedia</c>
    /// to the scene's permissions facade and resolves <c>MoapModule</c> through
    /// the interface MoapModule's own <c>AddRegion</c> registered, so MoapModule
    /// is wired first. The default config enforces:
    /// <c>serverside_object_permissions</c> defaults true, and the admin, friend
    /// and group paths all answer false with no grid services behind them, so
    /// the gates run on the part's masks and the entry's bits.
    /// </summary>
    static (MoapModule module, OracleServer server, OpenSim.Framework.Capabilities.Caps caps)
        EnabledModule(Scene scene, UUID caller)
    {
        var source = new IniConfigSource();
        source.AddConfig("MediaOnAPrim").Set("Enabled", "true");
        var module = new MoapModule();
        module.Initialise(source);
        module.AddRegion(scene);
        module.RegionLoaded(scene);
        var permissions = new DefaultPermissionsModule();
        permissions.Initialise(new IniConfigSource());
        permissions.AddRegion(scene);
        var server = new OracleServer();
        var caps = new OpenSim.Framework.Capabilities.Caps(
            server, "127.0.0.1", 9000, "/CAPS/oracle/", caller, "Oracle");
        scene.EventManager.TriggerOnRegisterCaps(caller, caps);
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