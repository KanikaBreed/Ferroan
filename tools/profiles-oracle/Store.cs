// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One IProfilesData call against a database Tranquillity already migrated, so
// the Rust store can be compared with the pinned plugin row by row. The
// connection string stays in the environment.

using System.Reflection;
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
                ["fields"] = Members(properties),
            };
            var prefs = new UserPreferences { UserId = id };
            result = string.Empty;
            got = plugin.GetUserPreferences(ref prefs, ref result);
            row["preferences"] = new JsonObject
            {
                ["found"] = got,
                ["result"] = result,
                ["member"] = Json(OSD.SerializeMembers(prefs)),
                ["fields"] = Members(prefs),
            };
            // Two targets: one the write script left a note for, and one it
            // deleted. The second answers true with the caller's null Notes,
            // which is the one field the member form leaves out.
            foreach ((string key, string name) in
                     new[] { ("target", "notes"), ("target_two", "notes_two") })
            {
                string target = Text(body, key);
                if (target.Length == 0) continue;
                var note = new UserProfileNotes { UserId = id, TargetId = UUID.Parse(target) };
                got = plugin.GetAvatarNotes(ref note);
                row[name] = new JsonObject
                {
                    ["found"] = got,
                    ["member"] = Json(OSD.SerializeMembers(note)),
                    ["fields"] = Members(note),
                };
            }
        }
        string pick = Text(body, "pick");
        if (pick.Length > 0 && creator.Length > 0)
        {
            UserProfilePick found = plugin.GetPickInfo(UUID.Parse(creator), UUID.Parse(pick));
            row["pick_info"] = found == null
                ? new JsonObject { ["found"] = false }
                : new JsonObject
                {
                    ["found"] = true,
                    ["member"] = Json(OSD.SerializeMembers(found)),
                    ["fields"] = Members(found),
                };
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
                ["fields"] = Members(app),
            };
        }
        // GetClassifiedInfo fills the caller's instance in place and always
        // answers true, so the baseline it starts from is part of the answer.
        // Two ads: one whose price fits an i16 and fills completely, and one
        // past it, where the fill stops at the conversion and the model keeps
        // the field initialisers for everything after.
        foreach (string key in new[] { "classified_info", "classified_info_two" })
        {
            string info = Text(body, key);
            if (info.Length > 0)
                row[key] = ClassifiedInfo(plugin, info);
        }
        return row;
    }

    static JsonObject ClassifiedInfo(IProfilesData plugin, string id)
    {
        var ad = new UserClassifiedAdd { ClassifiedId = UUID.Parse(id) };
        string result = string.Empty;
        bool got = plugin.GetClassifiedInfo(ref ad, ref result);
        return new JsonObject
        {
            ["found"] = got,
            ["result"] = result,
            ["member"] = Json(OSD.SerializeMembers(ad)),
            ["fields"] = Members(ad),
        };
    }

    public static JsonObject Write(IProfilesData plugin, JsonNode body)
    {
        var row = new JsonObject();
        if (body["classified"] is JsonObject classified)
        {
            var ad = Fill(classified, new UserClassifiedAdd());
            string result = string.Empty;
            row["classified_updated"] = plugin.UpdateClassifiedRecord(ad, ref result);
            row["result"] = result;
        }
        // A second record of each kind, so one run exercises a full classified
        // and one that overflows, two picks and one that is deleted, and a note
        // that is written and one that takes the delete path.
        if (body["classified_two"] is JsonObject classifiedTwo)
        {
            var ad = Fill(classifiedTwo, new UserClassifiedAdd());
            string result = string.Empty;
            row["classified_two_updated"] = plugin.UpdateClassifiedRecord(ad, ref result);
            row["result"] = result;
        }
        if (body["pick"] is JsonObject pick)
        {
            var model = Fill(pick, new UserProfilePick());
            row["pick_updated"] = plugin.UpdatePicksRecord(model);
        }
        if (body["pick_two"] is JsonObject pickTwo)
        {
            var model = Fill(pickTwo, new UserProfilePick());
            row["pick_two_updated"] = plugin.UpdatePicksRecord(model);
        }
        if (body["note"] is JsonObject note)
        {
            var model = Fill(note, new UserProfileNotes());
            string result = string.Empty;
            row["note_updated"] = plugin.UpdateAvatarNotes(ref model, ref result);
            row["result"] = result;
            row["note_after"] = Json(OSD.SerializeMembers(model));
        }
        if (body["note_two"] is JsonObject noteTwo)
        {
            var model = Fill(noteTwo, new UserProfileNotes());
            string result = string.Empty;
            row["note_two_updated"] = plugin.UpdateAvatarNotes(ref model, ref result);
            row["result"] = result;
            row["note_two_after"] = Json(OSD.SerializeMembers(model));
        }
        if (body["properties"] is JsonObject properties)
        {
            var model = Fill(properties, new UserProfileProperties());
            string result = string.Empty;
            row["properties_updated"] = plugin.UpdateAvatarProperties(ref model, ref result);
            row["result"] = result;
        }
        if (body["interests"] is JsonObject interests)
        {
            var model = Fill(interests, new UserProfileProperties());
            string result = string.Empty;
            row["interests_updated"] = plugin.UpdateAvatarInterests(model, ref result);
            row["result"] = result;
        }
        if (body["preferences"] is JsonObject prefs)
        {
            var model = Fill(prefs, new UserPreferences());
            string result = string.Empty;
            row["preferences_updated"] = plugin.UpdateUserPreferences(ref model, ref result);
            row["result"] = result;
            row["preferences_after"] = Json(OSD.SerializeMembers(model));
        }
        if (body["set_app_data"] is JsonObject appData)
        {
            var model = Fill(appData, new UserAppData());
            string result = string.Empty;
            row["app_data_set"] = plugin.SetUserAppData(model, ref result);
            row["result"] = result;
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

    /// <summary>
    /// Fill a model instance from a JSON object the way the pinned service does.
    /// <c>DeserializeMembers</c> takes the instance by reference and may hand
    /// back a different one, so the caller must use the returned value.
    /// </summary>
    static T Fill<T>(JsonObject node, T model) where T : class
    {
        object boxed = model;
        OSD.DeserializeMembers(ref boxed, ToMap(node));
        return (T)boxed;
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

    /// Every public field of a model class with its value, in the declaration
    /// order the class gives. `OSD.SerializeMembers` leaves out a member whose
    /// value is false, 0, the empty string, the zero UUID or undef, so it cannot
    /// show which of those a field holds; the cross-read compares this instead,
    /// and the wire form stays with P1.11d and P1.11e. A field the class leaves
    /// null, which is only `UserProfileNotes.Notes`, is left out here as well.
    static JsonObject Members(object model)
    {
        var row = new JsonObject();
        foreach (FieldInfo field in model.GetType().GetFields(BindingFlags.Public | BindingFlags.Instance))
        {
            object value = field.GetValue(model);
            // A field the class leaves null is left out, as the serializer
            // leaves it out; only UserProfileNotes.Notes is ever null.
            if (value == null) continue;
            JsonNode node = value switch
            {
                string text => text,
                bool flag => flag,
                int number => number,
                byte number => number,
                UUID id => id.ToString(),
                _ => value.ToString(),
            };
            row[field.Name] = node;
        }
        return row;
    }
}