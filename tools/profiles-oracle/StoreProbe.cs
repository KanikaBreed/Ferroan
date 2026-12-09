// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Two probes the Rust store is compared against, both read by running .NET at
// the pin rather than by reading a source that is not in the pin.
//
// `dump` reads the six UserProfiles tables through System.Data.SQLite, the
// driver the pinned plugin opens, and reports every value with the storage
// class SQLite gives it. IProfilesData cannot show a usersettings row at all on
// SQLite, because GetUserPreferences throws before it reads one, and it cannot
// show whether toppick holds the integer 0 or the text "0", which is the whole
// of the SQLite pick defect: a stored 1 and a stored 0 both parse to false.
//
// `conv` runs the conversions SQLiteUserProfilesData.cs performs on the values
// it reads, so the Rust port is checked against .NET's grammar and not against
// a reading of it.
//
// stdout is one JSON object. The connection string stays in the environment.

using System.Data.SQLite;
using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using OpenMetaverse;

static class StoreProbe
{
    /// The six tables the pin's SQLite migration creates.
    static readonly string[] Tables =
    {
        "classifieds", "userdata", "usernotes", "userpicks", "userprofile", "usersettings",
    };

    /// Bounds on what one dump keeps. A database is outside input here too.
    const int MaxRows = 64;
    const int MaxColumns = 32;
    const int MaxTextBytes = 4096;
    const int MaxInputs = 256;

    public static JsonObject Dump(string ado)
    {
        var root = new JsonObject();
        using var connection = new SQLiteConnection(ado);
        connection.Open();

        foreach (string table in Tables)
        {
            var entry = new JsonObject();
            root[table] = entry;

            if (!TryColumns(connection, table, out List<string> names))
            {
                entry["missing"] = true;
                continue;
            }

            entry["columns"] = new JsonArray(names.Select(name => (JsonNode)JsonValue.Create(name)).ToArray());

            // One statement carries the value and SQLite's own storage class of
            // every column, so a text "0" and an integer 0 stay apart.
            var selects = new List<string>();
            foreach (string name in names)
            {
                selects.Add(Qualified(name));
                selects.Add($"typeof({Qualified(name)})");
            }

            string sql =
                $"SELECT {string.Join(", ", selects)} FROM {Qualified(table)} LIMIT {MaxRows + 1}";
            using var command = connection.CreateCommand();
            command.CommandText = sql;
            using var reader = command.ExecuteReader();

            var rows = new JsonArray();
            bool truncated = false;
            int kept = 0;
            while (reader.Read())
            {
                if (kept == MaxRows)
                {
                    truncated = true;
                    break;
                }

                // The statement lists each column and then its typeof(), so the
                // value of column i is at 2i and its storage class at 2i + 1.
                var row = new JsonObject();
                var types = new JsonObject();
                var clr = new JsonObject();
                for (int index = 0; index < names.Count; index++)
                {
                    object cell = reader.GetValue(2 * index);
                    row[names[index]] = Value(cell);
                    types[names[index]] = reader.GetString(2 * index + 1);
                    // The CLR type the driver materialises decides whether the
                    // plugin's hard `(string)` and `(int)` casts throw, which is
                    // a different question from SQLite's storage class.
                    clr[names[index]] = cell == null || cell is DBNull
                        ? "null"
                        : cell.GetType().FullName;
                }

                row["$types"] = types;
                row["$clr"] = clr;
                rows.Add(row);
                kept++;
            }

            entry["rows"] = rows;
            entry["truncated_rows"] = truncated;
        }

        return root;
    }

    /// The conversions the SQLite plugin performs on the columns it reads.
    public static JsonArray Conversions(JsonArray inputs)
    {
        var rows = new JsonArray();
        int seen = 0;
        foreach (JsonNode node in inputs)
        {
            if (seen == MaxInputs)
                break;
            seen++;

            string text = node.GetValue<string>();
            var row = new JsonObject { ["input"] = text };

            row["bool_try_parse"] = Guard(() =>
            {
                bool ok = bool.TryParse(text, out bool value);
                return new JsonObject { ["ok"] = ok, ["value"] = value };
            });

            row["int_try_parse"] = Guard(() =>
            {
                bool ok = int.TryParse(text, out int value);
                return new JsonObject { ["ok"] = ok, ["value"] = value };
            });

            row["uuid_try_parse"] = Guard(() =>
            {
                UUID value = UUID.Zero;
                bool ok = UUID.TryParse(text, out value);
                return new JsonObject { ["ok"] = ok, ["value"] = ok ? value.ToString() : null };
            });

            row["new_uuid"] = Guard(() => new JsonObject
            {
                ["ok"] = true,
                ["value"] = new UUID(text).ToString(),
            });

            row["convert_to_int32"] = Guard(() => new JsonObject
            {
                ["ok"] = true,
                ["value"] = Convert.ToInt32(text, CultureInfo.InvariantCulture),
            });

            row["convert_to_int16"] = Guard(() => new JsonObject
            {
                ["ok"] = true,
                ["value"] = Convert.ToInt16(text, CultureInfo.InvariantCulture),
            });

            row["convert_to_uint32"] = Guard(() => new JsonObject
            {
                ["ok"] = true,
                ["value"] = Convert.ToUInt32(text, CultureInfo.InvariantCulture),
            });

            rows.Add(row);
        }

        return rows;
    }

    static JsonObject Guard(Func<JsonObject> body)
    {
        try
        {
            return body();
        }
        catch (Exception error)
        {
            return new JsonObject
            {
                ["ok"] = false,
                ["error"] = error.GetType().Name,
                ["message"] = error.Message,
            };
        }
    }

    static bool TryColumns(
        SQLiteConnection connection,
        string table,
        out List<string> names)
    {
        names = new List<string>();
        if (!TableExists(connection, table))
            return false;

        using var command = connection.CreateCommand();
        command.CommandText = $"SELECT * FROM {Qualified(table)} LIMIT 0";
        using var reader = command.ExecuteReader();
        for (int index = 0; index < reader.FieldCount && names.Count < MaxColumns; index++)
            names.Add(reader.GetName(index));

        return true;
    }

    static bool TableExists(SQLiteConnection connection, string table)
    {
        using var command = connection.CreateCommand();
        command.CommandText =
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = :Name";
        command.Parameters.AddWithValue(":Name", table);
        return Convert.ToInt64(command.ExecuteScalar(), CultureInfo.InvariantCulture) > 0;
    }

    static string Qualified(string name) => "\"" + name.Replace("\"", "\"\"") + "\"";

    /// One stored value as JSON. A number stays a number and text stays text, so
    /// the comparison cannot collapse the two. Text longer than MaxTextBytes is
    /// cut back to a character boundary inside the bound and says so.
    static JsonNode Value(object value)
    {
        switch (value)
        {
            case null or DBNull:
                // A JSON null would be dropped by the object indexer, and a
                // column that holds SQL NULL is part of what the dump records.
                return new JsonObject { ["$null"] = true };
            case string text:
                return Text(text);
            case long or int or double or float or bool:
                // The driver's own numeric and boolean spelling, not a formatted
                // one, so a round trip through JSON keeps the value.
                return JsonSerializer.SerializeToNode(value);
            case byte[] blob:
                return new JsonObject { ["$blob"] = Convert.ToBase64String(blob) };
            default:
                return new JsonObject
                {
                    ["$type"] = value.GetType().FullName,
                    ["$text"] = value.ToString(),
                };
        }
    }

    static JsonNode Text(string text)
    {
        int bytes = Encoding.UTF8.GetByteCount(text);
        if (bytes <= MaxTextBytes)
            return JsonSerializer.SerializeToNode(text);

        // Cut whole characters until the bound holds, so the remainder is still
        // valid text and the recorded byte count is the original's. The prefix
        // byte count is monotonic in `end`, so the largest prefix that fits is
        // found by bisection: measuring a shrinking prefix one character at a
        // time is quadratic in the cell's length, and `dump` reads whatever file
        // the ADO string names.
        int low = 0;
        int high = text.Length;
        while (low < high)
        {
            int mid = low + (high - low + 1) / 2;
            if (Encoding.UTF8.GetByteCount(text.AsSpan(0, mid)) <= MaxTextBytes)
                low = mid;
            else
                high = mid - 1;
        }
        int end = low;
        return new JsonObject
        {
            ["$text"] = text.AsSpan(0, end).ToString(),
            ["$bytes"] = bytes,
            ["$truncated"] = true,
        };
    }
}