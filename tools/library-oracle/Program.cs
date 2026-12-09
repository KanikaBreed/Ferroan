// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Library oracle for the Ferroan library tree (Q28f).
//
// Runs the pinned LibraryService — the in-process service Robust's login
// loads (Source/OpenSim.Services.InventoryService/LibraryService.cs;
// LLLoginService.cs 278-284) — over the shipped
// AppData/inventory/Libraries.xml, and records what the row compares:
// GetAllFolders (LibraryService.cs:273) and GetMultipleItems (:304). It
// writes fixtures/library/tree.json in `record` mode; ordinary
// `cargo xtask check` does not run it. See README.md.
//
//   LibraryOracle record <pin> <libraries.xml> <fixture-out.json>
//   LibraryOracle verify <pin> <libraries.xml> <fixture.json>
//   LibraryOracle dump <pin> <libraries.xml>
//
// The recording carries the whole tree in the pin's order, a digest of the
// order-sensitive canonical form, and representative literal cases. The
// Rust side replays the fixture (crates/ferroan-services/tests/
// library_tree.rs) and, under `cargo xtask library compare`, matches the
// pin's live answer folder by folder and item by item.

using System.Globalization;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Services.InventoryService;

static class LibraryOracle
{
    /// The canonical form the digest covers; the Rust side carries the same
    /// version string and refuses a fixture recorded under another form.
    const string Form = "library-tree-v1";

    const string ControlSuffix =
        "Source/OpenSim.Services.InventoryService/AppData/inventory/Libraries.xml";

    // The values the Robust ini carries (GridServer.ini.example
    // [LibraryService], and the live harness's robust_ini); the pin's
    // constructor default is the same name (LibraryService.cs:88).
    const string LibraryName = "OpenSim Library";

    const string RootFolderId = "00000112-000f-0000-0000-000100bba000";

    // The representative folders the fixture spells out: the root (whose
    // version the RootVersion section sets), the three-deep Scripts chain,
    // the Settings group with its four children, and the two big library
    // folders. A pin move that drops one of these ids fails the run loudly
    // instead of silently shrinking the fixture.
    static readonly string[] CaseFolderIds =
    {
        RootFolderId,
        "f0908f10-b9bf-11dc-95ff-0800200c9a66", // Animations Library
        "00000112-000f-0000-0000-000100bba001", // Textures Library
        "30000112-000f-0000-0000-000100bba002", // Scripts Library
        "30000112-001f-0000-0000-000100bba000", // Scripts/Examples
        "30000112-001f-0000-0000-000100bba001", // Examples/OpenSim Specific
        "00000112-000f-0000-0000-000100bba025", // Settings Library
        "25000112-000f-0000-0000-000100bba025", // Settings/Water
        "25100112-000f-0000-0000-000100bba025", // Settings/Skies
        "25200112-000f-0000-0000-000100bba025", // Settings/Days
        "bb567e1a-12cf-4ffc-9bcd-cd55c72d27e7", // Settings/Textures
    };

    // The folders whose first item the fixture spells out, in this order.
    // A folder without items contributes no case.
    static readonly string[] CaseItemFolderIds =
    {
        "f0908f10-b9bf-11dc-95ff-0800200c9a66", // Animations Library
        "00000112-000f-0000-0000-000100bba001", // Textures Library
        "30000112-000f-0000-0000-000100bba002", // Scripts Library
        "30000112-001f-0000-0000-000100bba000", // Scripts/Examples
        "00000112-000f-0000-0000-000100bba025", // Settings Library
        "bb567e1a-12cf-4ffc-9bcd-cd55c72d27e7", // Settings/Textures
    };

    static int Main(string[] args)
    {
        if (args.Length is < 3 or > 4)
        {
            Console.Error.WriteLine(
                "usage: LibraryOracle record|verify <pin> <libraries.xml> <fixture.json>"
                + " | dump <pin> <libraries.xml>");
            return 2;
        }
        string mode = args[0];
        if (mode is not ("record" or "verify" or "dump"))
        {
            Console.Error.WriteLine($"unknown mode {mode}");
            return 2;
        }
        int wanted = mode == "dump" ? 3 : 4;
        if (args.Length != wanted)
        {
            Console.Error.WriteLine($"{mode} takes {wanted - 1} arguments after the mode");
            return 2;
        }
        string pin = args[1];
        if (pin.Length != 40 || !pin.All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine($"{pin} is not a 40-character revision");
            return 2;
        }
        // The reference root binds to one absolute path before anything is
        // read (the object-say-oracle lesson): a relative path resolves
        // against whatever working directory the caller happened to use.
        if (!Path.IsPathRooted(args[2]))
        {
            Console.Error.WriteLine("the library path must be absolute");
            return 2;
        }
        string libraries = Path.GetFullPath(args[2]);
        if (!libraries.Replace('\\', '/').EndsWith("/" + ControlSuffix, StringComparison.Ordinal))
        {
            Console.Error.WriteLine($"{libraries} is not the shipped control file ({ControlSuffix})");
            return 2;
        }
        if (!File.Exists(libraries))
        {
            Console.Error.WriteLine($"{libraries} does not exist");
            return 1;
        }
        try
        {
            JsonObject recording = Record(pin, libraries);
            switch (mode)
            {
                case "dump":
                    Console.WriteLine(recording.ToJsonString());
                    return 0;
                case "record":
                    JsonObject fixture = Fixture(recording);
                    File.WriteAllText(
                        args[3],
                        fixture.ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
                    Console.WriteLine(
                        $"library oracle: wrote {args[3]} (folders {recording["counts"]?["folders"]}, "
                        + $"items {recording["counts"]?["items"]}, digest {recording["digest"]})");
                    return 0;
                default:
                    return Verify(args[3], recording);
            }
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"library oracle: {error}");
            return 1;
        }
    }

    /// One run constructs `LibraryService` once: the tree lives in the
    /// service's statics (`libraryFolders`, `m_items`, `m_LibraryRootFolder`)
    /// and a second construction would re-add the root and throw.
    static JsonObject Record(string pin, string libraries)
    {
        string runtime = RuntimeInformation.FrameworkDescription;
        string nini = typeof(XmlConfigSource).Assembly.GetName().Version?.ToString() ?? "?";
        if (nini != "0.9.2.16")
        {
            throw new InvalidOperationException($"nini {nini}; this oracle records 0.9.2.16");
        }
        // The 1.2.9 package's assembly carries version 1.2.0.0, the same
        // string the nini-oracle fixture records.
        string openmetaverse = typeof(UUID).Assembly.GetName().Version?.ToString() ?? "?";
        if (!openmetaverse.StartsWith("1.2.0", StringComparison.Ordinal))
        {
            throw new InvalidOperationException(
                $"openmetaverse {openmetaverse}; this oracle records the 1.2.9 package");
        }

        var config = new IniConfigSource();
        IConfig section = config.AddConfig("LibraryService");
        section.Set("LibraryName", LibraryName);
        section.Set("DefaultLibrary", libraries);
        var service = new LibraryService(config);

        // GetAllFolders returns a fresh dictionary: the root first, then
        // TraverseFolder's order. An add-only .NET dictionary enumerates in
        // insertion order, so the enumeration below is the pin's answer
        // order; the Rust side reproduces the traversal, not the file order.
        Dictionary<UUID, InventoryFolderImpl> folders = service.GetAllFolders();
        var records = new List<FolderRecord>();
        foreach (KeyValuePair<UUID, InventoryFolderImpl> pair in folders)
        {
            InventoryFolderImpl folder = pair.Value;
            var children = new List<UUID>();
            foreach (InventoryFolderImpl child in folder.RequestListOfFolderImpls())
            {
                children.Add(child.ID);
            }
            var items = new List<UUID>();
            foreach (KeyValuePair<UUID, InventoryItemBase> item in folder.Items)
            {
                items.Add(item.Key);
            }
            records.Add(new FolderRecord(
                folder.ID, folder.ParentID, folder.Name ?? string.Empty, folder.Type,
                folder.Version, folder.Owner, children, items));
        }

        // The item ids, collected in the folder order above; GetMultipleItems
        // answers a found id per requested position and null when nothing is
        // found, so every collected id must come back.
        var ids = new List<UUID>();
        foreach (FolderRecord record in records)
        {
            ids.AddRange(record.Items);
        }
        InventoryItemBase[] answers = service.GetMultipleItems(ids.ToArray());
        if (answers == null || answers.Length != ids.Count)
        {
            throw new InvalidOperationException(
                $"GetMultipleItems answered {answers?.Length ?? 0} of {ids.Count} collected ids");
        }
        var itemRecords = new List<ItemRecord>();
        foreach (InventoryItemBase item in answers)
        {
            itemRecords.Add(new ItemRecord(
                item.ID, item.AssetID, item.Folder, item.Name ?? string.Empty,
                item.Description ?? string.Empty, item.AssetType, item.InvType,
                item.CurrentPermissions, item.NextPermissions, item.EveryOnePermissions,
                item.BasePermissions, item.GroupPermissions, item.Flags, item.GroupID,
                item.GroupOwned, item.SalePrice, item.SaleType, item.CreatorId ?? string.Empty,
                item.Owner));
        }
        if (itemRecords.Count == 0)
        {
            throw new InvalidOperationException("the shipped library carries no items");
        }

        JsonArray probes = Probes(service, ids, itemRecords[0]);
        string canonical = Canonical(records, itemRecords);
        string digest = Convert.ToHexString(
            SHA256.HashData(Encoding.UTF8.GetBytes(canonical))).ToLowerInvariant();

        return new JsonObject
        {
            ["form"] = Form,
            ["pin"] = pin,
            ["runtime"] = runtime,
            ["nini"] = nini,
            ["openmetaverse"] = openmetaverse,
            ["control"] = ControlSuffix,
            ["library_name"] = LibraryName,
            ["digest"] = digest,
            ["counts"] = new JsonObject
            {
                ["folders"] = records.Count,
                ["items"] = itemRecords.Count,
            },
            ["folders"] = FolderArray(records),
            ["items"] = ItemArray(itemRecords),
            ["probes"] = probes,
        };
    }

    /// The `GetMultipleItems` answers the row's method must give beyond the
    /// whole-tree collection: empty, absent and root ids, the filter of
    /// unknown ids, the request order, and the constructor defaults
    /// `ReadItemFromConfig` never writes. `CreationDate` is the wall clock
    /// at construction (InventoryItemBase.cs:391), so it is recorded as a
    /// near-now boolean, never as a value.
    static JsonArray Probes(LibraryService service, List<UUID> ids, ItemRecord first)
    {
        var probes = new JsonArray();
        probes.Add(ProbeIds(service, "multiple_items_empty", Array.Empty<UUID>()));
        probes.Add(ProbeIds(service, "multiple_items_zero", new[] { UUID.Zero }));
        probes.Add(ProbeIds(service, "multiple_items_root", new[] { UUID.Parse(RootFolderId) }));
        UUID absent = UUID.Parse("ffffffff-ffff-ffff-ffff-ffffffffffff");
        probes.Add(ProbeIds(service, "multiple_items_filter", new[] { UUID.Zero, ids[0], absent }));
        probes.Add(ProbeIds(
            service, "multiple_items_order", new[] { ids[ids.Count - 1], ids[0] }));
        InventoryItemBase item = service.GetItem(first.Id);
        if (item == null)
        {
            throw new InvalidOperationException($"GetItem missed {first.Id}");
        }
        probes.Add(new JsonObject
        {
            ["name"] = "item_defaults",
            ["item"] = first.Id.ToString(),
            ["experience_id"] = item.ExperienceID.ToString(),
            ["creator_data"] = item.CreatorData ?? string.Empty,
            ["sale_price"] = item.SalePrice,
            ["sale_type"] = (int)item.SaleType,
            ["group_id"] = item.GroupID.ToString(),
            ["group_owned"] = item.GroupOwned,
            ["creation_date_near_now"] =
                Math.Abs(item.CreationDate - Util.UnixTimeSinceEpoch()) < 300,
        });
        return probes;
    }

    static JsonObject ProbeIds(LibraryService service, string name, UUID[] ids)
    {
        InventoryItemBase[] answers = service.GetMultipleItems(ids);
        JsonNode returned = null;
        if (answers != null)
        {
            var nodes = new JsonArray();
            foreach (InventoryItemBase item in answers)
            {
                nodes.Add(item.ID.ToString());
            }
            returned = nodes;
        }
        var request = new JsonArray();
        foreach (UUID id in ids)
        {
            request.Add(id.ToString());
        }
        return new JsonObject { ["name"] = name, ["ids"] = request, ["returned"] = returned };
    }

    /// The committed fixture: the header, the digest, the counts and the
    /// representative cases — not the whole tree, which the digest covers.
    static JsonObject Fixture(JsonObject recording)
    {
        var byId = new Dictionary<string, JsonObject>();
        foreach (JsonNode node in recording["folders"]!.AsArray())
        {
            byId[node!["id"]!.GetValue<string>()] = node.AsObject();
        }
        var caseFolders = new JsonArray();
        foreach (string id in CaseFolderIds)
        {
            if (!byId.TryGetValue(id, out JsonObject folder))
            {
                throw new InvalidOperationException(
                    $"case folder {id} is not in the tree; the pin moved, regenerate on purpose");
            }
            caseFolders.Add(folder.DeepClone());
        }
        var itemById = new Dictionary<string, JsonObject>();
        foreach (JsonNode node in recording["items"]!.AsArray())
        {
            itemById[node!["id"]!.GetValue<string>()] = node.AsObject();
        }
        var caseItems = new JsonArray();
        foreach (string folderId in CaseItemFolderIds)
        {
            JsonObject folder = byId[folderId];
            JsonArray items = folder["items"]!.AsArray();
            if (items.Count == 0)
            {
                continue;
            }
            string itemId = items[0]!.GetValue<string>();
            caseItems.Add(itemById[itemId].DeepClone());
        }
        return new JsonObject
        {
            ["form"] = recording["form"]!.DeepClone(),
            ["pin"] = recording["pin"]!.DeepClone(),
            ["runtime"] = recording["runtime"]!.DeepClone(),
            ["nini"] = recording["nini"]!.DeepClone(),
            ["openmetaverse"] = recording["openmetaverse"]!.DeepClone(),
            ["control"] = recording["control"]!.DeepClone(),
            ["library_name"] = recording["library_name"]!.DeepClone(),
            ["digest"] = recording["digest"]!.DeepClone(),
            ["counts"] = recording["counts"]!.DeepClone(),
            ["cases"] = new JsonObject
            {
                ["folders"] = caseFolders,
                ["items"] = caseItems,
                ["probes"] = recording["probes"]!.DeepClone(),
            },
        };
    }

    /// `verify` compares the semantic fields by their serialized text: the
    /// recorded stack and the pin are for drift visibility, but a runtime or
    /// package change that moved the tree would change the digest and fail
    /// here.
    static int Verify(string fixturePath, JsonObject recording)
    {
        if (!File.Exists(fixturePath))
        {
            Console.Error.WriteLine(
                $"library oracle: {fixturePath} does not exist; run generate first");
            return 1;
        }
        JsonNode committed = JsonNode.Parse(File.ReadAllText(fixturePath))
            ?? throw new InvalidOperationException($"{fixturePath} is empty");
        JsonObject fresh = Fixture(recording);
        var problems = new List<string>();
        foreach (string field in new[]
        {
            "form", "pin", "control", "library_name", "digest", "counts", "cases",
        })
        {
            string freshText = fresh[field]!.ToJsonString();
            string committedText = committed[field]?.ToJsonString();
            if (committedText == null || freshText != committedText)
            {
                problems.Add(field);
            }
        }
        if (problems.Count > 0)
        {
            Console.Error.WriteLine(
                $"library oracle: verify mismatch in {string.Join(", ", problems)}");
            return 1;
        }
        Console.WriteLine(
            $"library oracle: verify match (digest {recording["digest"]}, "
            + $"folders {recording["counts"]?["folders"]}, items {recording["counts"]?["items"]})");
        return 0;
    }

    static JsonArray FolderArray(List<FolderRecord> records)
    {
        var nodes = new JsonArray();
        foreach (FolderRecord record in records)
        {
            var children = new JsonArray();
            foreach (UUID child in record.Children)
            {
                children.Add(child.ToString());
            }
            var items = new JsonArray();
            foreach (UUID item in record.Items)
            {
                items.Add(item.ToString());
            }
            nodes.Add(new JsonObject
            {
                ["id"] = record.Id.ToString(),
                ["parent"] = record.Parent.ToString(),
                ["name"] = record.Name,
                ["type"] = (int)record.Type,
                ["version"] = (int)record.Version,
                ["owner"] = record.Owner.ToString(),
                ["children"] = children,
                ["items"] = items,
            });
        }
        return nodes;
    }

    static JsonArray ItemArray(List<ItemRecord> records)
    {
        var nodes = new JsonArray();
        foreach (ItemRecord record in records)
        {
            nodes.Add(new JsonObject
            {
                ["id"] = record.Id.ToString(),
                ["asset_id"] = record.AssetID.ToString(),
                ["folder"] = record.Folder.ToString(),
                ["name"] = record.Name,
                ["description"] = record.Description,
                ["asset_type"] = record.AssetType,
                ["inv_type"] = record.InvType,
                ["current_permissions"] = (long)record.CurrentPermissions,
                ["next_permissions"] = (long)record.NextPermissions,
                ["everyone_permissions"] = (long)record.EveryOnePermissions,
                ["base_permissions"] = (long)record.BasePermissions,
                ["group_permissions"] = (long)record.GroupPermissions,
                ["flags"] = (long)record.Flags,
                ["group_id"] = record.GroupID.ToString(),
                ["group_owned"] = record.GroupOwned,
                ["sale_price"] = record.SalePrice,
                ["sale_type"] = (int)record.SaleType,
                ["creator_id"] = record.CreatorId,
                ["owner"] = record.Owner.ToString(),
            });
        }
        return nodes;
    }

    /// The canonical form the digest covers, shared byte for byte with the
    /// Rust side (crates/ferroan-services/tests/library_tree.rs):
    ///
    /// - one `folder|...` line per folder in the `GetAllFolders` order, then
    ///   one `item|...` line per item in the collection order;
    /// - fields `|`-separated, lines `\n`-separated, no trailing newline,
    ///   UTF-8, SHA-256 in lowercase hex;
    /// - ids and UUIDs lowercase hyphenated, numbers decimal invariant;
    /// - `name` and `description` escaped: `\` to `\\`, `|` to `\p`, newline
    ///   to `\n`, carriage return to `\r`, tab to `\t`, in that order;
    /// - `CreationDate` is left out: both sides initialise it to the wall
    ///   clock at construction and the two runs cannot agree on it.
    static string Canonical(List<FolderRecord> folders, List<ItemRecord> items)
    {
        var lines = new List<string>(folders.Count + items.Count);
        foreach (FolderRecord folder in folders)
        {
            lines.Add(string.Join('|',
                "folder",
                folder.Id.ToString(),
                folder.Parent.ToString(),
                Escape(folder.Name),
                folder.Type.ToString(CultureInfo.InvariantCulture),
                folder.Version.ToString(CultureInfo.InvariantCulture),
                folder.Owner.ToString(),
                string.Join(',', folder.Children.Select(child => child.ToString())),
                string.Join(',', folder.Items.Select(item => item.ToString()))));
        }
        foreach (ItemRecord item in items)
        {
            lines.Add(string.Join('|',
                "item",
                item.Id.ToString(),
                item.AssetID.ToString(),
                item.Folder.ToString(),
                Escape(item.Name),
                Escape(item.Description),
                item.AssetType.ToString(CultureInfo.InvariantCulture),
                item.InvType.ToString(CultureInfo.InvariantCulture),
                item.CurrentPermissions.ToString(CultureInfo.InvariantCulture),
                item.NextPermissions.ToString(CultureInfo.InvariantCulture),
                item.EveryOnePermissions.ToString(CultureInfo.InvariantCulture),
                item.BasePermissions.ToString(CultureInfo.InvariantCulture),
                item.GroupPermissions.ToString(CultureInfo.InvariantCulture),
                item.Flags.ToString(CultureInfo.InvariantCulture),
                item.GroupID.ToString(),
                item.GroupOwned ? "true" : "false",
                item.SalePrice.ToString(CultureInfo.InvariantCulture),
                item.SaleType.ToString(CultureInfo.InvariantCulture),
                item.CreatorId,
                item.Owner.ToString()));
        }
        return string.Join('\n', lines);
    }

    static string Escape(string text) => text
        .Replace("\\", "\\\\")
        .Replace("|", "\\p")
        .Replace("\n", "\\n")
        .Replace("\r", "\\r")
        .Replace("\t", "\\t");

    sealed record FolderRecord(
        UUID Id,
        UUID Parent,
        string Name,
        short Type,
        ushort Version,
        UUID Owner,
        List<UUID> Children,
        List<UUID> Items);

    sealed record ItemRecord(
        UUID Id,
        UUID AssetID,
        UUID Folder,
        string Name,
        string Description,
        int AssetType,
        int InvType,
        uint CurrentPermissions,
        uint NextPermissions,
        uint EveryOnePermissions,
        uint BasePermissions,
        uint GroupPermissions,
        uint Flags,
        UUID GroupID,
        bool GroupOwned,
        int SalePrice,
        byte SaleType,
        string CreatorId,
        UUID Owner);
}