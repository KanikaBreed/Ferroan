// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// One IXInventoryData call against a database Tranquillity already migrated,
// one length cut the pinned store code performs, or the whole POST /xinventory
// suite the pinned service and connector handler answer. The store operations
// write one JSON object to stdout and keep the connection string in the
// environment; the `service` mode writes the fixture and keys are the
// XInventoryStore column names, so a reply reads like the row it came from.
//
// FERROAN_INVENTORY_BACKEND names the plugin: sqlite (SQLiteXInventoryData, the
// default), mysql (MySQLXInventoryData) or postgres (PGSQLXInventoryData). A
// request whose "guard" is true answers the exception a plugin call throws
// instead of exiting 1, so the statements PostgreSQL refuses are recorded as
// data (TB274).

using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Data.MySQL;
using OpenSim.Data.SQLite;
using OpenSim.Framework;

const int MaxPayload = 1024 * 1024;

const string Operations = "get-folder|get-folders|get-items|store-folder|store-item|"
    + "delete-folder|delete-folders|delete-item|delete-items|move-item|move-folder|"
    + "get-active-gestures|get-asset-permissions|gesture-asset-type|cut";

// The suite mode: `service generate|verify <pin> <port> <fixture>`, which runs
// the pinned XInventoryService and XInventoryConnectorPostHandler on a
// loopback server and records or checks every reply, or `service probe <pin>
// <port> <fixture>`, which records nothing and prints what the store and the
// service answer to reads followed by writes at a growing number of reads.
if (args.Length == 5
    && args[0] == "service"
    && args[1] is ("generate" or "verify" or "probe")
    && ushort.TryParse(args[3], out var servicePort)
    && servicePort != 0)
{
    try
    {
        return InventoryServiceCases.Run(args[1], args[2], servicePort, args[4]);
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }
}

if (args.Length != 1 || !IsOperation(args[0]))
{
    Console.Error.WriteLine($"usage: InventoryOracle <{Operations}>|service generate|verify|probe <pin> <port> <fixture>");
    return 2;
}

string ado = Environment.GetEnvironmentVariable("FERROAN_INVENTORY_ADO") ?? "";
if (ado.Length == 0)
{
    Console.Error.WriteLine("FERROAN_INVENTORY_ADO is required");
    return 2;
}

try
{
    string text = ReadPayload();
    if (text.Length > MaxPayload)
        throw new InvalidOperationException("json is larger than 1 MiB");
    JsonNode body = JsonNode.Parse(text) ?? throw new InvalidOperationException("empty json");

    switch (args[0])
    {
        case "cut":
            Write(Cut(body));
            break;
        case "gesture-asset-type":
            Write(new JsonObject { ["asset_type"] = (int)AssetType.Gesture });
            break;
        case "parse":
            Write(Parse(body));
            break;
        default:
            Write(Guarded(body) ? Guard(ado, args[0], body) : Call(Open(ado), args[0], body));
            break;
    }
}
catch (Exception error)
{
    Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
    return 1;
}

return 0;

static bool IsOperation(string name)
{
    return name is "get-folder" or "get-folders" or "get-items" or "store-folder" or "store-item"
        or "delete-folder" or "delete-folders" or "delete-item" or "delete-items" or "move-item"
        or "move-folder" or "get-active-gestures" or "get-asset-permissions" or "gesture-asset-type"
        or "cut" or "parse";
}

/// The plugin `FERROAN_INVENTORY_BACKEND` names. The pinned plugins ignore the
/// realm they are given and name `inventoryfolders` and `inventoryitems`
/// themselves (`SQLiteXInventoryData.cs` 47-55, `PGSQLXInventoryData.cs`
/// 44-48), so the value passed here only reads as the store. MySQL is built
/// with the empty realm `XInventoryService.cs` 99 gives it, and its folder
/// handler runs the `InventoryStore` migration when it is built
/// (`MySQLGenericTableHandler.cs` 70-81), so a MySQL database that has no
/// inventory tables gets them there.
static IXInventoryData Open(string ado)
{
    return Backend() switch
    {
        "sqlite" => new SQLiteXInventoryData(ado, "XInventoryStore"),
        "mysql" => new MySQLXInventoryData(ado, string.Empty),
        "postgres" => new OpenSim.Data.PGSQL.PGSQLXInventoryData(ado, "InventoryStore"),
        _ => throw new InvalidOperationException("backend must be sqlite, mysql or postgres"),
    };
}

static string Backend() =>
    Environment.GetEnvironmentVariable("FERROAN_INVENTORY_BACKEND") ?? "sqlite";

/// Whether the request asks a refused statement to be answered as data.
static bool Guarded(JsonNode body) => body["guard"]?.GetValueKind() == JsonValueKind.True;

/// One operation whose exception becomes the reply instead of an exit status.
///
/// PostgreSQL refuses the statements of `PGSQLXInventoryData.cs` that name a
/// mixed-case column without quotes (TB274), and what escapes is what the
/// pin's callers get: `XInventoryService.GetActiveGestures` (787-800) and
/// `GetAssetPermissions` (802-805) have no catch of their own, so the exception
/// reaches the login's `catch (Exception e)` at `LLLoginService.cs` 691-696,
/// which logs it, logs the agent out and answers `InternalError`. The reply
/// therefore carries the exception that caller sees, with its SQL state.
static JsonObject Guard(string ado, string op, JsonNode body)
{
    try
    {
        JsonObject reply = Call(Open(ado), op, body);
        reply["ok"] = true;
        return reply;
    }
    catch (Npgsql.PostgresException error)
    {
        return Refused(op, Scrub(error.GetType().Name + ": " + error.Message), error.SqlState);
    }
    catch (Exception error)
    {
        return Refused(op, Scrub(error.GetType().Name + ": " + error.Message), null);
    }
}

static JsonObject Refused(string op, string error, string sqlState)
{
    var reply = new JsonObject { ["ok"] = false, ["operation"] = op, ["error"] = error };
    if (sqlState != null)
        reply["sqlstate"] = sqlState;
    return reply;
}

static JsonObject Call(IXInventoryData plugin, string op, JsonNode body)
{
    switch (op)
    {
        case "get-folder":
            return FolderRows(plugin.GetFolder(Text(body, "field"), Text(body, "val")));
        case "get-folders":
            return FolderRows(plugin.GetFolders(Fields(body, "fields"), Fields(body, "vals")));
        case "get-items":
            return ItemRows(plugin.GetItems(Fields(body, "fields"), Fields(body, "vals")));
        case "store-folder":
        {
            var folder = new XInventoryFolder();
            ReadFolder(body["folder"], folder);
            bool stored = plugin.StoreFolder(folder);
            return new JsonObject
            {
                ["stored"] = stored,
                ["folderName_units"] = folder.folderName?.Length ?? -1,
                ["folderName_utf8_hex"] = Hex(folder.folderName)
            };
        }
        case "store-item":
        {
            var item = new XInventoryItem();
            ReadItem(body["item"], item);
            bool stored = plugin.StoreItem(item);
            return new JsonObject
            {
                ["stored"] = stored,
                ["inventoryName_units"] = item.inventoryName?.Length ?? -1,
                ["inventoryName_utf8_hex"] = Hex(item.inventoryName),
                ["inventoryDescription_units"] = item.inventoryDescription?.Length ?? -1,
                ["inventoryDescription_utf8_hex"] = Hex(item.inventoryDescription)
            };
        }
        case "delete-folder":
            return new JsonObject { ["deleted"] = plugin.DeleteFolders(Text(body, "field"), Text(body, "val")) };
        case "delete-folders":
            return new JsonObject { ["deleted"] = plugin.DeleteFolders(Fields(body, "fields"), Fields(body, "vals")) };
        case "delete-item":
            return new JsonObject { ["deleted"] = plugin.DeleteItems(Text(body, "field"), Text(body, "val")) };
        case "delete-items":
            return new JsonObject { ["deleted"] = plugin.DeleteItems(Fields(body, "fields"), Fields(body, "vals")) };
        case "move-item":
            return new JsonObject { ["moved"] = plugin.MoveItem(Text(body, "id"), Text(body, "new_parent")) };
        case "move-folder":
            return new JsonObject { ["moved"] = plugin.MoveFolder(Text(body, "id"), Text(body, "new_parent")) };
        case "get-active-gestures":
            return ItemRows(plugin.GetActiveGestures(Id(body, "principal_id")));
        case "get-asset-permissions":
            return new JsonObject
            {
                ["permissions"] = plugin.GetAssetPermissions(Id(body, "principal_id"), Id(body, "asset_id"))
            };
        default:
            throw new InvalidOperationException("unknown inventory operation");
    }
}

/// The two cuts the pinned store performs, run by the pinned code itself:
/// `Substring(0, 64)` for a folder name and `Util.TruncateUtf16` for an item
/// name and description. The UTF-8 hex is what reaches the database, because a
/// lone high surrogate the first cut leaves is stored as U+FFFD.
static JsonObject Cut(JsonNode body)
{
    string text = Text(body, "text");
    string kind = Text(body, "kind");
    string cut;
    switch (kind)
    {
        case "substring-64":
            cut = text.Length > 64 ? text.Substring(0, 64) : text;
            break;
        case "truncate-64":
            cut = Util.TruncateUtf16(text, 64);
            break;
        case "truncate-128":
            cut = Util.TruncateUtf16(text, 128);
            break;
        default:
            throw new InvalidOperationException("unknown cut kind");
    }
    return new JsonObject
    {
        ["kind"] = kind,
        ["text_units"] = text.Length,
        ["cut_units"] = cut.Length,
        ["cut_utf8_hex"] = Hex(cut)
    };
}

/// The two parses `PGSQLManager.CreateParameterValue` applies to an `integer`
/// and a `smallint` field-list value (213-217 and 208-212), both with the
/// default `NumberStyles.Integer`.
///
/// `CreateParameterValue` itself cannot be called from here: it is `internal`
/// and `OpenSim.Data.PGSQL` carries no `InternalsVisibleTo`. These are the same
/// two BCL calls it makes, on the same runtime the pin runs on, and the reply
/// carries what each input answers so the Rust table is compared against the
/// runtime and not only against a record of it. A failed parse leaves the `out`
/// parameter at 0, which is the number the pin binds, so the reply carries both
/// the number and whether it parsed: `0` and `21x` answer the same 0 and are
/// not the same input.
static JsonObject Parse(JsonNode body)
{
    var rows = new JsonArray();
    foreach (string text in Fields(body, "texts"))
    {
        bool isInt = int.TryParse(text, out int intValue);
        bool isShort = short.TryParse(text, out short shortValue);
        rows.Add(new JsonObject
        {
            ["text"] = text,
            ["hex"] = Hex(text),
            ["int"] = intValue,
            ["int_parsed"] = isInt,
            ["short"] = shortValue,
            ["short_parsed"] = isShort
        });
    }
    return new JsonObject { ["count"] = rows.Count, ["rows"] = rows };
}

static JsonObject FolderRows(XInventoryFolder[] rows) => Rows(rows, Folder);

static JsonObject ItemRows(XInventoryItem[] rows) => Rows(rows, Item);

static JsonObject Rows<T>(T[] rows, Func<T, JsonObject> each)
{
    var array = new JsonArray();
    if (rows != null)
    {
        foreach (T row in rows)
            array.Add(each(row));
    }
    return new JsonObject { ["rows"] = array, ["count"] = rows?.Length ?? 0 };
}

static JsonObject Folder(XInventoryFolder row) => new()
{
    ["folderName"] = row.folderName,
    ["type"] = row.type,
    ["version"] = row.version,
    ["folderID"] = row.folderID.ToString(),
    ["agentID"] = row.agentID.ToString(),
    ["parentFolderID"] = row.parentFolderID.ToString()
};

static JsonObject Item(XInventoryItem row) => new()
{
    ["assetID"] = row.assetID.ToString(),
    ["assetType"] = row.assetType,
    ["inventoryName"] = row.inventoryName,
    ["inventoryDescription"] = row.inventoryDescription,
    ["inventoryNextPermissions"] = row.inventoryNextPermissions,
    ["inventoryCurrentPermissions"] = row.inventoryCurrentPermissions,
    ["invType"] = row.invType,
    ["creatorID"] = row.creatorID,
    ["inventoryBasePermissions"] = row.inventoryBasePermissions,
    ["inventoryEveryOnePermissions"] = row.inventoryEveryOnePermissions,
    ["salePrice"] = row.salePrice,
    ["saleType"] = row.saleType,
    ["creationDate"] = row.creationDate,
    ["groupID"] = row.groupID.ToString(),
    ["groupOwned"] = row.groupOwned,
    ["flags"] = row.flags,
    ["inventoryID"] = row.inventoryID.ToString(),
    ["avatarID"] = row.avatarID.ToString(),
    ["parentFolderID"] = row.parentFolderID.ToString(),
    ["inventoryGroupPermissions"] = row.inventoryGroupPermissions,
    ["experienceID"] = row.experienceID.ToString()
};

static void ReadFolder(JsonNode node, XInventoryFolder folder)
{
    if (node == null)
        throw new InvalidOperationException("folder is missing");
    folder.folderName = Has(node, "folderName") ? Text(node, "folderName") : null;
    folder.type = Int(node, "type");
    folder.version = Int(node, "version");
    folder.folderID = Id(node, "folderID");
    folder.agentID = Id(node, "agentID");
    folder.parentFolderID = Id(node, "parentFolderID");
}

static void ReadItem(JsonNode node, XInventoryItem item)
{
    if (node == null)
        throw new InvalidOperationException("item is missing");
    item.assetID = Id(node, "assetID");
    item.assetType = Int(node, "assetType");
    item.inventoryName = Has(node, "inventoryName") ? Text(node, "inventoryName") : null;
    item.inventoryDescription = Has(node, "inventoryDescription") ? Text(node, "inventoryDescription") : null;
    item.inventoryNextPermissions = Int(node, "inventoryNextPermissions");
    item.inventoryCurrentPermissions = Int(node, "inventoryCurrentPermissions");
    item.invType = Int(node, "invType");
    item.creatorID = Has(node, "creatorID") ? Text(node, "creatorID") : null;
    item.inventoryBasePermissions = Int(node, "inventoryBasePermissions");
    item.inventoryEveryOnePermissions = Int(node, "inventoryEveryOnePermissions");
    item.salePrice = Int(node, "salePrice");
    item.saleType = Int(node, "saleType");
    item.creationDate = Int(node, "creationDate");
    item.groupID = Id(node, "groupID");
    item.groupOwned = Int(node, "groupOwned");
    item.flags = Int(node, "flags");
    item.inventoryID = Id(node, "inventoryID");
    item.avatarID = Id(node, "avatarID");
    item.parentFolderID = Id(node, "parentFolderID");
    item.inventoryGroupPermissions = Int(node, "inventoryGroupPermissions");
    item.experienceID = Id(node, "experienceID");
}

static bool Has(JsonNode node, string name) => node[name] != null && node[name].GetValueKind() != JsonValueKind.Null;

static string Text(JsonNode node, string name) => Has(node, name) ? node[name].GetValue<string>() : "";

static int Int(JsonNode node, string name) => Has(node, name) ? node[name].GetValue<int>() : 0;

static UUID Id(JsonNode node, string name) => Has(node, name) ? UUID.Parse(Text(node, name)) : UUID.Zero;

/// Read stdin, stopping one character past `MaxPayload`.
///
/// The cap has to bound what the oracle allocates and not only what it keeps,
/// so the read stops at the cap and the check in `Main` refuses the payload
/// rather than measuring a string that was already copied in full. The other
/// oracles read the stream whole and then measure it.
static string ReadPayload()
{
    char[] buffer = new char[MaxPayload + 1];
    int read = 0;
    while (read < buffer.Length)
    {
        int taken = Console.In.Read(buffer, read, buffer.Length - read);
        if (taken <= 0)
        {
            break;
        }
        read += taken;
    }
    return new string(buffer, 0, read);
}

static string[] Fields(JsonNode node, string name)
{
    if (node[name] is not JsonArray array)
        return [];
    var values = new string[array.Count];
    for (int i = 0; i < array.Count; i++)
        values[i] = array[i]?.GetValue<string>() ?? "";
    return values;
}

static string Hex(string text) => text == null ? "" : Convert.ToHexString(Encoding.UTF8.GetBytes(text));

static void Write(JsonNode node) => Console.WriteLine(node.ToJsonString());

static string Scrub(string text) =>
    Regex.Replace(text, "(?i)(password\\s*=\\s*)([^;\\s'\"]+)", "$1***");