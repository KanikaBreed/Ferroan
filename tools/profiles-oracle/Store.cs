// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One IProfilesData call against a database Tranquillity already migrated, so
// the Rust store can be compared with the pinned plugin row by row. The
// connection string stays in the environment.

using System.Text.Json.Nodes;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Data;
using OpenSim.Framework;

static class Store
{
    public static IProfilesData Open(string backend, string ado) => backend switch
    {
        "sqlite" => new OpenSim.Data.SQLite.SQLiteUserProfilesData(ado),
        "mysql" => new OpenSim.Data.MySQL.UserProfilesData(ado),
        "postgres" => new OpenSim.Data.PGSQL.UserProfilesData(ado),
        _ => throw new InvalidOperationException("backend must be sqlite, mysql or postgres"),
    };

    /// <summary>
    /// Every table this service reads, for one identity. The point is the row
    /// the plugin left behind, not the reply the handler built: a handler can
    /// answer "success" over a write that never landed.
    /// </summary>
    public static JsonObject Read(IProfilesData plugin, JsonNode body)
    {
        var row = new JsonObject();
        string creator = Text(body, "creator");
        if (creator.Length > 0)
        {
            UUID id = UUID.Parse(creator);
            row["classifieds"] = Array(plugin.GetClassifiedRecords(id));
            row["picks"] = Array(plugin.GetAvatarPicks(id));
            row["image_assets"] = Array(plugin.GetUserImageAssets(id));
        }
        string user = Text(body, "user");
        if (user.Length > 0)
        {
            UUID id = UUID.Parse(user);
            var properties = new UserProfileProperties { UserId = id };
            string result = string.Empty;
            bool got = plugin.GetAvatarProperties(ref properties, ref result);
            row["properties"] = new JsonObject
            {
                ["found"] = got,
                ["result"] = result,
                ["member"] = Json(OSD.SerializeMembers(properties)),
            };
            var prefs = new UserPreferences { UserId = id };
            result = string.Empty;
            got = plugin.GetUserPreferences(ref prefs, ref result);
            row["preferences"] = new JsonObject
            {
                ["found"] = got,
                ["result"] = result,
                ["member"] = Json(OSD.SerializeMembers(prefs)),
            };
            string target = Text(body, "target");
            if (target.Length > 0)
            {
                var note = new UserProfileNotes { UserId = id, TargetId = UUID.Parse(target) };
                got = plugin.GetAvatarNotes(ref note);
                row["notes"] = new JsonObject { ["found"] = got, ["member"] = Json(OSD.SerializeMembers(note)) };
            }
        }
        string pick = Text(body, "pick");
        if (pick.Length > 0 && creator.Length > 0)
        {
            UserProfilePick found = plugin.GetPickInfo(UUID.Parse(creator), UUID.Parse(pick));
            row["pick_info"] = found == null
                ? new JsonObject { ["found"] = false }
                : new JsonObject { ["found"] = true, ["member"] = Json(OSD.SerializeMembers(found)) };
        }
        string tag = Text(body, "tag");
        if (tag.Length > 0 && user.Length > 0)
        {
            var app = new UserAppData { UserId = user, TagId = tag };
            string result = string.Empty;
            bool got = plugin.GetUserAppData(ref app, ref result);
            row["app_data"] = new JsonObject
            {
                ["found"] = got,
                ["result"] = result,
                ["member"] = Json(OSD.SerializeMembers(app)),
            };
        }
        return row;
    }

    public static JsonObject Write(IProfilesData plugin, JsonNode body)
    {
        var row = new JsonObject();
        if (body["classified"] is JsonObject classified)
        {
            var ad = new UserClassifiedAdd();
            object boxed = ad;
            OSD.DeserializeMembers(ref boxed, ToMap(classified));
            ad = (UserClassifiedAdd)boxed;
            string result = string.Empty;
            row["classified_updated"] = plugin.UpdateClassifiedRecord(ad, ref result);
            row["result"] = result;
        }
        if (body["pick"] is JsonObject pick)
        {
            var model = new UserProfilePick();
            object boxed = model;
            OSD.DeserializeMembers(ref boxed, ToMap(pick));
            model = (UserProfilePick)boxed;
            row["pick_updated"] = plugin.UpdatePicksRecord(model);
        }
        if (body["note"] is JsonObject note)
        {
            var model = new UserProfileNotes();
            object boxed = model;
            OSD.DeserializeMembers(ref boxed, ToMap(note));
            model = (UserProfileNotes)boxed;
            string result = string.Empty;
            row["note_updated"] = plugin.UpdateAvatarNotes(ref model, ref result);
            row["result"] = result;
            row["note_after"] = Json(OSD.SerializeMembers(model));
        }
        if (body["properties"] is JsonObject properties)
        {
            var model = new UserProfileProperties();
            object boxed = model;
            OSD.DeserializeMembers(ref boxed, ToMap(properties));
            model = (UserProfileProperties)boxed;
            string result = string.Empty;
            row["properties_updated"] = plugin.UpdateAvatarProperties(ref model, ref result);
            row["result"] = result;
        }
        if (body["interests"] is JsonObject interests)
        {
            var model = new UserProfileProperties();
            object boxed = model;
            OSD.DeserializeMembers(ref boxed, ToMap(interests));
            model = (UserProfileProperties)boxed;
            string result = string.Empty;
            row["interests_updated"] = plugin.UpdateAvatarInterests(model, ref result);
            row["result"] = result;
        }
        if (body["preferences"] is JsonObject prefs)
        {
            var model = new UserPreferences();
            object boxed = model;
            OSD.DeserializeMembers(ref boxed, ToMap(prefs));
            model = (UserPreferences)boxed;
            string result = string.Empty;
            row["preferences_updated"] = plugin.UpdateUserPreferences(ref model, ref result);
            row["result"] = result;
            row["preferences_after"] = Json(OSD.SerializeMembers(model));
        }
        if (body["delete_classified"] is JsonValue deleted)
        {
            row["classified_deleted"] = plugin.DeleteClassifiedRecord(UUID.Parse(deleted.GetValue<string>()));
        }
        if (body["delete_pick"] is JsonValue removed)
        {
            row["pick_deleted"] = plugin.DeletePicksRecord(UUID.Parse(removed.GetValue<string>()));
        }
        return row;
    }

    static JsonObject Array(OSD value)
    {
        var row = new JsonObject();
        if (value is OSDArray array)
        {
            var rows = new JsonArray();
            foreach (OSD entry in array)
                rows.Add(Json(entry));
            row["rows"] = rows;
        }
        else
        {
            row["rows"] = new JsonArray();
            row["type"] = value?.Type.ToString() ?? "null";
        }
        return row;
    }

    static OSDMap ToMap(JsonObject node)
    {
        var map = new OSDMap();
        foreach (KeyValuePair<string, JsonNode> pair in node)
            map[pair.Key] = FromJson(pair.Value);
        return map;
    }

    static OSD FromJson(JsonNode node) => node switch
    {
        JsonObject obj => (OSD)ToMap(obj),
        JsonArray array => FromArray(array),
        null => OSD.FromString(string.Empty),
        _ => FromScalar(node.ToString()),
    };

    static OSDArray FromArray(JsonArray array)
    {
        var rows = new OSDArray();
        foreach (JsonNode node in array)
            rows.Add(FromJson(node));
        return rows;
    }

    static OSD FromScalar(string text)
    {
        if (bool.TryParse(text, out bool flag))
            return OSD.FromBoolean(flag);
        if (long.TryParse(text, out long number) && number is >= int.MinValue and <= int.MaxValue)
            return OSD.FromInteger((int)number);
        return OSD.FromString(text);
    }

    static string Text(JsonNode body, string name)
    {
        JsonNode value = body[name];
        return value == null ? string.Empty : value.GetValue<string>();
    }

    static string Json(OSD value) => OSDParser.SerializeJsonString(value);
}