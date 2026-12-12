// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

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
// `dump-mysql` is the same dump over MySqlConnector, the driver the pinned
// MySQL plugin opens, scoped to the ids the run owns: the MySQL cross-read runs
// on the shared server the other database cross-reads use, so a whole-table
// dump could carry another writer's rows and this one records values with the
// CLR type the driver materialises, which is what decides the plugin's hard
// casts there.
//
// `conv` runs the conversions SQLiteUserProfilesData.cs performs on the values
// it reads, so the Rust port is checked against .NET's grammar and not against
// a reading of it.
//
// `mysql-fill` replays one MySQL classified fill statement at a time under its
// own guard, because GetClassifiedInfo's catch swallows the exception that
// stops the fill and the plugin's return value cannot show which statement
// stopped it; the record names the statement, the cell's CLR type and the
// exception.
//
// stdout is one JSON object. The connection string stays in the environment.

using System.Data.SQLite;
using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using MySqlConnector;
using OpenMetaverse;
using OpenSim.Data;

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

    /// The longest id one owned-id list entry may carry. The ids are UUIDs the
    /// cross-read generates, 36 characters; the bound is the input's own, not
    /// the data's.
    const int MaxOwnedIdChars = 64;

    /// The column each table is scoped by in the MySQL dump: the key a test's
    /// rows carry their owner in, which is the column the store writes and the
    /// cleanup deletes by.
    static readonly Dictionary<string, string> ScopeKeys = new()
    {
        ["classifieds"] = "creatoruuid",
        ["userdata"] = "UserId",
        ["usernotes"] = "useruuid",
        ["userpicks"] = "creatoruuid",
        ["userprofile"] = "useruuid",
        ["usersettings"] = "useruuid",
    };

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

    /// The six tables the pinned MySQL plugin reads and writes, over
    /// MySqlConnector, scoped to the ids the run owns. Every value is recorded
    /// with the CLR type the driver materialises it as, which is what decides
    /// the plugin's hard `(string)` and `(int)` casts there, and with the same
    /// bounds [`Dump`] keeps.
    public static JsonObject DumpMysql(string ado, List<string> owned)
    {
        var root = new JsonObject();
        using var connection = new MySqlConnection(ado);
        connection.Open();

        foreach (string table in Tables)
        {
            var entry = new JsonObject();
            root[table] = entry;

            if (!MySqlTableExists(connection, table))
            {
                entry["missing"] = true;
                continue;
            }

            if (!MySqlTryColumns(connection, table, out List<string> names))
            {
                entry["missing"] = true;
                continue;
            }

            entry["columns"] = new JsonArray(names.Select(name => (JsonNode)JsonValue.Create(name)).ToArray());

            // One statement per table, scoped by the owner column with one
            // bound parameter per owned id, so neither the ids nor the column
            // names are ever spliced into the statement text.
            string scope = ScopeKeys[table];
            var placeholders = new List<string>();
            using var scopeCommand = connection.CreateCommand();
            var scopeSql = new StringBuilder(
                $"SELECT {string.Join(", ", names.Select(MySqlQuote))} FROM {MySqlQuote(table)} WHERE {MySqlQuote(scope)} IN (");
            for (int index = 0; index < owned.Count; index++)
            {
                if (index > 0)
                    scopeSql.Append(", ");
                scopeSql.Append("?Id").Append(index.ToString(CultureInfo.InvariantCulture));
                scopeCommand.Parameters.AddWithValue($"?Id{index}", owned[index]);
            }
            scopeSql.Append($") LIMIT {MaxRows + 1}");
            scopeCommand.CommandText = scopeSql.ToString();

            using var reader = scopeCommand.ExecuteReader();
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

                var row = new JsonObject();
                var clr = new JsonObject();
                for (int index = 0; index < names.Count; index++)
                {
                    object cell = reader.GetValue(index);
                    row[names[index]] = Value(cell);
                    clr[names[index]] = cell == null || cell is DBNull
                        ? "null"
                        : cell.GetType().FullName;
                }

                row["$clr"] = clr;
                rows.Add(row);
                kept++;
            }

            entry["rows"] = rows;
            entry["truncated_rows"] = truncated;
        }

        return root;
    }

    /// The owned ids one MySQL dump scopes by, read from the probe body
    /// `{"owned": [ids]}`. Every entry is a non-empty string of at most
    /// [`MaxOwnedIdChars`] characters and the list is at most [`MaxInputs`]
    /// entries; anything else is refused, because the ids arrive on stdin like
    /// every other probe body.
    public static List<string> ReadOwnedIds(string text)
    {
        JsonNode body = JsonNode.Parse(text)
            ?? throw new InvalidOperationException("the mysql dump wants {\"owned\": [ids]}");
        if (body is not JsonObject objectBody || objectBody["owned"] is not JsonArray array)
            throw new InvalidOperationException("the mysql dump wants {\"owned\": [ids]}");

        var owned = new List<string>();
        foreach (JsonNode node in array)
        {
            if (owned.Count == MaxInputs)
                throw new InvalidOperationException("the owned id list passed its bound");
            string id = node is JsonValue value
                ? value.GetValue<string>()
                : throw new InvalidOperationException("every owned id is a string");
            if (id.Length == 0 || id.Length > MaxOwnedIdChars)
                throw new InvalidOperationException(
                    "every owned id is a non-empty string of at most "
                        + MaxOwnedIdChars.ToString(CultureInfo.InvariantCulture) + " characters");
            owned.Add(id);
        }
        if (owned.Count == 0)
            throw new InvalidOperationException("the mysql dump wants at least one owned id");
        return owned;
    }

    /// The one id a fill probe reads, from the body `{"id": "..."}`. The bounds
    /// are an owned id's: the id arrives on stdin like every other probe body.
    public static string ReadId(string text)
    {
        JsonNode body = JsonNode.Parse(text)
            ?? throw new InvalidOperationException("the fill probe wants {\"id\": ...}");
        if (body is not JsonObject objectBody || objectBody["id"] is not JsonValue value)
            throw new InvalidOperationException("the fill probe wants {\"id\": ...}");
        string id = value.GetValue<string>();
        if (id.Length == 0 || id.Length > MaxOwnedIdChars)
            throw new InvalidOperationException(
                "the id is a non-empty string of at most "
                    + MaxOwnedIdChars.ToString(CultureInfo.InvariantCulture) + " characters");
        return id;
    }

    static bool MySqlTableExists(MySqlConnection connection, string table)
    {
        using var command = connection.CreateCommand();
        command.CommandText =
            "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?Name";
        command.Parameters.AddWithValue("?Name", table);
        return Convert.ToInt64(command.ExecuteScalar(), CultureInfo.InvariantCulture) > 0;
    }

    static bool MySqlTryColumns(
        MySqlConnection connection,
        string table,
        out List<string> names)
    {
        names = new List<string>();
        using var command = connection.CreateCommand();
        command.CommandText = $"SELECT * FROM {MySqlQuote(table)} LIMIT 0";
        using var reader = command.ExecuteReader();
        for (int index = 0; index < reader.FieldCount && names.Count < MaxColumns; index++)
            names.Add(reader.GetName(index));

        return true;
    }

    static string MySqlQuote(string name) => "`" + name.Replace("`", "``") + "`";

    /// Replays the classified fill of MySQLUserProfilesData.GetClassifiedInfo
    /// (the pin's lines 284 to 297) one statement at a time, so a fill that
    /// stops names the statement that stopped it, the exception it raised, and
    /// the CLR type the cell materialised as before any conversion. The probe
    /// is measurement, not the port: the cross-read still compares against the
    /// plugin's own get, and this answers what the plugin's catch swallows.
    public static JsonObject FillProbe(string ado, string id)
    {
        var record = new JsonObject();
        using var connection = new MySqlConnection(ado);
        connection.Open();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT * FROM classifieds WHERE classifieduuid = ?AdId";
        command.Parameters.AddWithValue("?AdId", id);
        using var reader = command.ExecuteReader();

        bool hasRow;
        try
        {
            hasRow = reader.Read();
            record["read"] = new JsonObject { ["ok"] = true, ["value"] = hasRow };
        }
        catch (Exception error)
        {
            record["read"] = Fail(error);
            hasRow = false;
        }

        if (!hasRow)
            return record;

        StepUuid(record, "CreatorId", "creatoruuid", reader);
        StepUuid(record, "ParcelId", "parceluuid", reader);
        StepUuid(record, "SnapshotId", "snapshotuuid", reader);
        StepInt(record, "CreationDate", "creationdate", reader);
        StepInt(record, "ExpirationDate", "expirationdate", reader);
        StepInt(record, "ParentEstate", "parentestate", reader);
        StepFlags(record, reader);
        StepInt(record, "Category", "category", reader);
        StepPrice(record, reader);
        StepText(record, "Name", "name", reader);
        StepText(record, "Description", "description", reader);
        StepText(record, "SimName", "simname", reader);
        StepText(record, "GlobalPos", "posglobal", reader);
        StepText(record, "ParcelName", "parcelname", reader);
        return record;
    }

    /// One FromDB assignment: the cell's type, what UUID.TryParse makes of the
    /// text, and what DBGuid.FromDB returns, each under its own guard, so a
    /// throw in one is not hidden by the other.
    static void StepUuid(JsonObject record, string field, string column, MySqlDataReader reader)
    {
        var step = new JsonObject();
        record[field] = step;
        step["try_parse"] = Guard(() =>
        {
            string text = (string)reader[column];
            UUID value = UUID.Zero;
            bool ok = UUID.TryParse(text, out value);
            return new JsonObject { ["ok"] = ok, ["value"] = ok ? value.ToString() : null };
        });
        step["from_db"] = Guard(() => new JsonObject
        {
            ["ok"] = true,
            ["value"] = DBGuid.FromDB(reader[column]).ToString(),
        });
    }

    static void StepInt(JsonObject record, string field, string column, MySqlDataReader reader)
        => record[field] = Guard(() => new JsonObject
        {
            ["cell"] = CellType(reader[column]),
            ["value"] = Convert.ToInt32(reader[column]),
        });

    static void StepFlags(JsonObject record, MySqlDataReader reader)
        => record["Flags"] = Guard(() => new JsonObject
        {
            ["cell"] = CellType(reader["classifiedflags"]),
            ["value"] = (byte)reader.GetUInt32("classifiedflags"),
        });

    static void StepPrice(JsonObject record, MySqlDataReader reader)
        => record["Price"] = Guard(() => new JsonObject
        {
            ["cell"] = CellType(reader["priceforlisting"]),
            ["value"] = reader.GetInt16("priceforlisting"),
        });

    static void StepText(JsonObject record, string field, string column, MySqlDataReader reader)
        => record[field] = Guard(() => new JsonObject
        {
            ["cell"] = CellType(reader[column]),
            ["value"] = reader.GetString(column),
        });

    static string CellType(object cell) =>
        cell == null || cell is DBNull ? "null" : cell.GetType().FullName;

    static JsonObject Fail(Exception error) => new JsonObject
    {
        ["ok"] = false,
        ["error"] = error.GetType().Name,
        ["message"] = error.Message,
    };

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