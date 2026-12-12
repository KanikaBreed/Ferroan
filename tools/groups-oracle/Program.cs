// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// One IGroupsData call against a database Tranquillity already migrated.
// stdout is one JSON object. The connection string stays in the environment.

using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using OpenMetaverse;
using OpenSim.Data;

const int MaxPayload = 1024 * 1024;

// The service and memberships modes drive the real connector handler over a
// loopback HTTP server; the store modes below drive one IGroupsData call per
// process.
if (args.Length == 5 && args[1] is "generate" or "verify"
    && ushort.TryParse(args[3], out var servicePort) && servicePort != 0
    && args[0] is "service" or "memberships")
{
    try
    {
        return args[0] == "service"
            ? GroupsServiceCases.Run(args[1], args[2], servicePort, args[4])
            : GroupsServiceCases.RunMemberships(args[1], args[2], servicePort, args[4]);
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }
}

// The membership recording mode (Q745) takes its own arguments and never
// reads stdin; the operation contract below is unchanged.
if (args.Length >= 1 && args[0] == "membership")
    return MembershipCases.Run(args);

if (args.Length != 1 || !IsOperation(args[0]))
{
    Console.Error.WriteLine("usage: GroupsOracle <operation> (one JSON object on stdin, one JSON object on stdout)");
    Console.Error.WriteLine("       GroupsOracle service generate|verify <pin> <port> <fixture>");
    Console.Error.WriteLine("       GroupsOracle memberships generate|verify <pin> <port> <directory>");
    return 2;
}

string ado = Environment.GetEnvironmentVariable("FERROAN_GROUPS_ADO") ?? "";
string realm = Environment.GetEnvironmentVariable("FERROAN_GROUPS_REALM");
if (string.IsNullOrEmpty(realm))
    realm = "os_groups";
// The plugin the calls run against: the SQLite store (Q33a), the MySQL store
// (Q33b) or the PostgreSQL store (Q33c). Unset answers SQLite, as before the
// MySQL and PostgreSQL references existed; anything else is a configuration
// mistake, not a silent default.
string backend = Environment.GetEnvironmentVariable("FERROAN_GROUPS_BACKEND") ?? "";
if (backend.Length == 0)
    backend = "sqlite";
if (backend != "sqlite" && backend != "mysql" && backend != "postgres")
{
    Console.Error.WriteLine("FERROAN_GROUPS_BACKEND must be sqlite, mysql or postgres");
    return 2;
}
if (ado.Length == 0)
{
    Console.Error.WriteLine("FERROAN_GROUPS_ADO is required");
    return 2;
}

try
{
    // The bound gates the copy: read at most MaxPayload + 1 bytes from the
    // stream, so an oversized payload is refused before the whole string
    // exists, and the bound is bytes, not characters.
    byte[] buffer = new byte[MaxPayload + 1];
    int read = 0;
    using (var input = Console.OpenStandardInput())
    {
        while (read < buffer.Length)
        {
            int n = input.Read(buffer, read, buffer.Length - read);
            if (n <= 0)
                break;
            read += n;
        }
    }
    if (read > MaxPayload)
        throw new InvalidOperationException("json is larger than 1 MiB");
    string text = System.Text.Encoding.UTF8.GetString(buffer, 0, read);
    JsonNode body = JsonNode.Parse(text) ?? throw new InvalidOperationException("empty json");
    IGroupsData plugin = OpenPlugin(ado, realm);
    switch (args[0])
    {
        case "migrate":
            // Constructing the groups handler runs the os_groups_Store
            // migration, so this operation only proves the database accepts
            // it. The connection string stays in the environment.
            Write(new JsonObject { ["done"] = true });
            break;
        case "store-group":
            Write(new JsonObject { ["stored"] = plugin.StoreGroup(ToGroup(body)) });
            break;
        case "retrieve-group":
            Write(new JsonObject { ["group"] = GroupJson(plugin.RetrieveGroup(UUID.Parse(Text(body, "group_id")))) });
            break;
        case "retrieve-group-name":
            Write(new JsonObject { ["group"] = GroupJson(plugin.RetrieveGroup(Text(body, "name"))) });
            break;
        case "retrieve-groups":
            Write(new JsonObject { ["groups"] = ListJson(plugin.RetrieveGroups(Text(body, "pattern")), GroupJson) });
            break;
        case "delete-group":
            Write(new JsonObject { ["deleted"] = plugin.DeleteGroup(UUID.Parse(Text(body, "group_id"))) });
            break;
        case "groups-count":
            Write(new JsonObject { ["count"] = plugin.GroupsCount() });
            break;
        case "store-member":
            Write(new JsonObject { ["stored"] = plugin.StoreMember(ToMember(body)) });
            break;
        case "retrieve-member":
            Write(new JsonObject { ["member"] = MemberJson(plugin.RetrieveMember(UUID.Parse(Text(body, "group_id")), Text(body, "principal_id"))) });
            break;
        case "retrieve-members":
            Write(new JsonObject { ["members"] = ListJson(plugin.RetrieveMembers(UUID.Parse(Text(body, "group_id"))), MemberJson) });
            break;
        case "retrieve-memberships":
            Write(new JsonObject { ["memberships"] = ListJson(plugin.RetrieveMemberships(Text(body, "principal_id")), MemberJson) });
            break;
        case "delete-member":
            Write(new JsonObject { ["deleted"] = plugin.DeleteMember(UUID.Parse(Text(body, "group_id")), Text(body, "principal_id")) });
            break;
        case "member-count":
            Write(new JsonObject { ["count"] = plugin.MemberCount(UUID.Parse(Text(body, "group_id"))) });
            break;
        case "store-role":
            Write(new JsonObject { ["stored"] = plugin.StoreRole(ToRole(body)) });
            break;
        case "retrieve-role":
            Write(new JsonObject { ["role"] = RoleJson(plugin.RetrieveRole(UUID.Parse(Text(body, "group_id")), UUID.Parse(Text(body, "role_id")))) });
            break;
        case "retrieve-roles":
            Write(new JsonObject { ["roles"] = ListJson(plugin.RetrieveRoles(UUID.Parse(Text(body, "group_id"))), RoleJson) });
            break;
        case "delete-role":
            Write(new JsonObject { ["deleted"] = plugin.DeleteRole(UUID.Parse(Text(body, "group_id")), UUID.Parse(Text(body, "role_id"))) });
            break;
        case "role-count":
            Write(new JsonObject { ["count"] = plugin.RoleCount(UUID.Parse(Text(body, "group_id"))) });
            break;
        case "retrieve-roles-members":
            Write(new JsonObject { ["roles"] = ListJson(plugin.RetrieveRolesMembers(UUID.Parse(Text(body, "group_id"))), RoleMemberJson) });
            break;
        case "retrieve-role-members":
            Write(new JsonObject { ["roles"] = ListJson(plugin.RetrieveRoleMembers(UUID.Parse(Text(body, "group_id")), UUID.Parse(Text(body, "role_id"))), RoleMemberJson) });
            break;
        case "retrieve-member-roles":
            Write(new JsonObject { ["roles"] = ListJson(plugin.RetrieveMemberRoles(UUID.Parse(Text(body, "group_id")), Text(body, "principal_id")), RoleMemberJson) });
            break;
        case "retrieve-role-member":
            Write(new JsonObject { ["role"] = RoleMemberJson(plugin.RetrieveRoleMember(UUID.Parse(Text(body, "group_id")), UUID.Parse(Text(body, "role_id")), Text(body, "principal_id"))) });
            break;
        case "role-member-count":
            Write(new JsonObject { ["count"] = plugin.RoleMemberCount(UUID.Parse(Text(body, "group_id")), UUID.Parse(Text(body, "role_id"))) });
            break;
        case "store-role-member":
            Write(new JsonObject { ["stored"] = plugin.StoreRoleMember(ToRoleMember(body)) });
            break;
        case "delete-role-member":
            Write(new JsonObject { ["deleted"] = plugin.DeleteRoleMember(ToRoleMember(body)) });
            break;
        case "delete-member-all-roles":
            Write(new JsonObject { ["deleted"] = plugin.DeleteMemberAllRoles(UUID.Parse(Text(body, "group_id")), Text(body, "principal_id")) });
            break;
        case "store-principal":
            Write(new JsonObject { ["stored"] = plugin.StorePrincipal(ToPrincipal(body)) });
            break;
        case "retrieve-principal":
            Write(new JsonObject { ["principal"] = PrincipalJson(plugin.RetrievePrincipal(Text(body, "principal_id"))) });
            break;
        case "delete-principal":
            Write(new JsonObject { ["deleted"] = plugin.DeletePrincipal(Text(body, "principal_id")) });
            break;
        case "store-invitation":
            Write(new JsonObject { ["stored"] = plugin.StoreInvitation(ToInvitation(body)) });
            break;
        case "retrieve-invitation":
            Write(new JsonObject { ["invitation"] = InvitationJson(plugin.RetrieveInvitation(UUID.Parse(Text(body, "invite_id")))) });
            break;
        case "retrieve-invitation-of":
            Write(new JsonObject { ["invitation"] = InvitationJson(plugin.RetrieveInvitation(UUID.Parse(Text(body, "group_id")), Text(body, "principal_id"))) });
            break;
        case "delete-invite":
            Write(new JsonObject { ["deleted"] = plugin.DeleteInvite(UUID.Parse(Text(body, "invite_id"))) });
            break;
        case "delete-old-invites":
            plugin.DeleteOldInvites();
            Write(new JsonObject { ["done"] = true });
            break;
        case "store-notice":
            Write(new JsonObject { ["stored"] = plugin.StoreNotice(ToNotice(body)) });
            break;
        case "retrieve-notice":
            Write(new JsonObject { ["notice"] = NoticeJson(plugin.RetrieveNotice(UUID.Parse(Text(body, "notice_id")))) });
            break;
        case "retrieve-notices":
            Write(new JsonObject { ["notices"] = ListJson(plugin.RetrieveNotices(UUID.Parse(Text(body, "group_id"))), NoticeJson) });
            break;
        case "delete-notice":
            Write(new JsonObject { ["deleted"] = plugin.DeleteNotice(UUID.Parse(Text(body, "notice_id"))) });
            break;
        case "delete-old-notices":
            plugin.DeleteOldNotices();
            Write(new JsonObject { ["done"] = true });
            break;
        case "retrieve-principal-group-membership":
            Write(new JsonObject { ["membership"] = MemberJson(plugin.RetrievePrincipalGroupMembership(Text(body, "principal_id"), UUID.Parse(Text(body, "group_id")))) });
            break;
        case "retrieve-principal-group-memberships":
            Write(new JsonObject { ["memberships"] = ListJson(plugin.RetrievePrincipalGroupMemberships(Text(body, "principal_id")), MemberJson) });
            break;
        case "retrieve-bans":
            Write(new JsonObject { ["bans"] = ListJson(plugin.RetrieveBans(UUID.Parse(Text(body, "group_id"))), BanJson) });
            break;
        case "retrieve-ban":
            Write(new JsonObject { ["ban"] = BanJson(plugin.RetrieveBan(UUID.Parse(Text(body, "group_id")), Text(body, "principal_id"))) });
            break;
        case "store-ban":
            Write(new JsonObject { ["stored"] = plugin.StoreBan(ToBan(body)) });
            break;
        case "delete-ban":
            Write(new JsonObject { ["deleted"] = plugin.DeleteBan(UUID.Parse(Text(body, "group_id")), Text(body, "principal_id")) });
            break;
        case "retrieve-groups-by-id":
            Write(new JsonObject { ["groups"] = ListJson(plugin.RetrieveGroupsByID(Ids(body, "group_ids")), GroupJson) });
            break;
        case "retrieve-roles-of-groups":
            Write(new JsonObject { ["roles"] = ListJson(plugin.RetrieveRolesOfGroups(Ids(body, "group_ids")), RoleJson) });
            break;
        case "retrieve-principal-roles":
            Write(new JsonObject { ["roles"] = ListJson(plugin.RetrievePrincipalRoles(Text(body, "principal_id")), RoleMemberJson) });
            break;
        default:
            Console.Error.WriteLine("unknown groups operation");
            return 2;
    }
}
catch (Exception error)
{
    Console.Error.WriteLine(Scrub(error.ToString()));
    return 1;
}

return 0;

static bool IsOperation(string name) => name is
    "migrate"
    or "store-group" or "retrieve-group" or "retrieve-group-name" or "retrieve-groups"
    or "delete-group" or "groups-count"
    or "store-member" or "retrieve-member" or "retrieve-members" or "retrieve-memberships"
    or "delete-member" or "member-count"
    or "store-role" or "retrieve-role" or "retrieve-roles" or "delete-role" or "role-count"
    or "retrieve-roles-members" or "retrieve-role-members" or "retrieve-member-roles"
    or "retrieve-role-member" or "role-member-count" or "store-role-member" or "delete-role-member"
    or "delete-member-all-roles"
    or "store-principal" or "retrieve-principal" or "delete-principal"
    or "store-invitation" or "retrieve-invitation" or "retrieve-invitation-of" or "delete-invite"
    or "delete-old-invites"
    or "store-notice" or "retrieve-notice" or "retrieve-notices" or "delete-notice"
    or "delete-old-notices"
    or "retrieve-principal-group-membership" or "retrieve-principal-group-memberships"
    or "retrieve-bans" or "retrieve-ban" or "store-ban" or "delete-ban"
    or "retrieve-groups-by-id" or "retrieve-roles-of-groups" or "retrieve-principal-roles";

// The store the connection string belongs to. `FERROAN_GROUPS_BACKEND` names
// it and defaults to SQLite, so an unset variable keeps the Q33a behavior.
// The three plugins read the same eight tables with different statements, so
// every case below drives the method of the store it names.

static IGroupsData OpenPlugin(string ado, string realm) => Backend() switch
{
    "sqlite" => new OpenSim.Data.SQLite.SQLiteGroupsData(ado, realm),
    "mysql" => new OpenSim.Data.MySQL.MySQLGroupsData(ado, realm),
    "postgres" => new OpenSim.Data.PGSQL.PGSQLGroupsData(ado, realm),
    _ => throw new InvalidOperationException($"unknown FERROAN_GROUPS_BACKEND '{Backend()}'"),
};

static string Backend()
{
    string value = Environment.GetEnvironmentVariable("FERROAN_GROUPS_BACKEND") ?? "";
    return value.Length == 0 ? "sqlite" : value;
}

// The row printers. A null row answers JSON null, as the plugin does, and a
// null array (the two combination lookups on the SQLite store) answers null
// too, never an empty array.

static JsonObject GroupJson(GroupData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["group_id"] = row.GroupID.ToString(),
        ["data"] = DictJson(row.Data)
    };
}

static JsonObject MemberJson(MembershipData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["group_id"] = row.GroupID.ToString(),
        ["principal_id"] = row.PrincipalID,
        ["data"] = DictJson(row.Data)
    };
}

static JsonObject BanJson(BanData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["group_id"] = row.GroupID.ToString(),
        ["principal_id"] = row.PrincipalID,
        ["data"] = DictJson(row.Data)
    };
}

static JsonObject RoleJson(RoleData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["group_id"] = row.GroupID.ToString(),
        ["role_id"] = row.RoleID.ToString(),
        ["data"] = DictJson(row.Data)
    };
}

static JsonObject RoleMemberJson(RoleMembershipData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["group_id"] = row.GroupID.ToString(),
        ["role_id"] = row.RoleID.ToString(),
        ["principal_id"] = row.PrincipalID
    };
}

static JsonObject PrincipalJson(PrincipalData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["principal_id"] = row.PrincipalID,
        ["active_group_id"] = row.ActiveGroupID.ToString()
    };
}

static JsonObject InvitationJson(InvitationData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["invite_id"] = row.InviteID.ToString(),
        ["group_id"] = row.GroupID.ToString(),
        ["role_id"] = row.RoleID.ToString(),
        ["principal_id"] = row.PrincipalID,
        ["data"] = DictJson(row.Data)
    };
}

static JsonObject NoticeJson(NoticeData row)
{
    if (row == null)
        return null;
    return new JsonObject
    {
        ["group_id"] = row.GroupID.ToString(),
        ["notice_id"] = row.NoticeID.ToString(),
        ["data"] = DictJson(row.Data)
    };
}

static JsonObject DictJson(Dictionary<string, string> data)
{
    var fields = new JsonObject();
    if (data != null)
    {
        foreach (KeyValuePair<string, string> pair in data)
            fields[pair.Key] = pair.Value ?? "";
    }
    return fields;
}

static JsonNode ListJson<T>(T[] rows, Func<T, JsonObject> map)
{
    if (rows == null)
        return null;
    var array = new JsonArray();
    foreach (T row in rows)
        array.Add(map(row));
    return array;
}

// The row builders. Ids parse strictly: a spelling `UUID.Parse` rejects fails
// the call rather than becoming nil, so a test can never write through a
// silently mangled id.

static GroupData ToGroup(JsonNode body) => new()
{
    GroupID = UUID.Parse(Text(body, "group_id")),
    Data = ToDict(body["data"])
};

static MembershipData ToMember(JsonNode body) => new()
{
    GroupID = UUID.Parse(Text(body, "group_id")),
    PrincipalID = Text(body, "principal_id"),
    Data = ToDict(body["data"])
};

static BanData ToBan(JsonNode body) => new()
{
    GroupID = UUID.Parse(Text(body, "group_id")),
    PrincipalID = Text(body, "principal_id"),
    Data = ToDict(body["data"])
};

static RoleData ToRole(JsonNode body) => new()
{
    GroupID = UUID.Parse(Text(body, "group_id")),
    RoleID = UUID.Parse(Text(body, "role_id")),
    Data = ToDict(body["data"])
};

static RoleMembershipData ToRoleMember(JsonNode body) => new()
{
    GroupID = UUID.Parse(Text(body, "group_id")),
    RoleID = UUID.Parse(Text(body, "role_id")),
    PrincipalID = Text(body, "principal_id")
};

static PrincipalData ToPrincipal(JsonNode body) => new()
{
    PrincipalID = Text(body, "principal_id"),
    ActiveGroupID = UUID.Parse(Text(body, "active_group_id"))
};

static InvitationData ToInvitation(JsonNode body) => new()
{
    InviteID = UUID.Parse(Text(body, "invite_id")),
    GroupID = UUID.Parse(Text(body, "group_id")),
    RoleID = UUID.Parse(Text(body, "role_id")),
    PrincipalID = Text(body, "principal_id"),
    Data = ToDict(body["data"])
};

static NoticeData ToNotice(JsonNode body) => new()
{
    GroupID = UUID.Parse(Text(body, "group_id")),
    NoticeID = UUID.Parse(Text(body, "notice_id")),
    Data = ToDict(body["data"])
};

static Dictionary<string, string> ToDict(JsonNode node)
{
    var dict = new Dictionary<string, string>();
    if (node is JsonObject fields)
    {
        foreach (KeyValuePair<string, JsonNode> pair in fields)
            dict[pair.Key] = pair.Value == null ? "" : pair.Value.GetValue<string>();
    }
    return dict;
}

static UUID[] Ids(JsonNode body, string name)
{
    if (body[name] is not JsonArray array)
        return Array.Empty<UUID>();
    var ids = new UUID[array.Count];
    for (int i = 0; i < array.Count; i++)
        ids[i] = UUID.Parse(array[i].GetValue<string>());
    return ids;
}

static string Text(JsonNode body, string name)
{
    return body[name].GetValue<string>();
}

static void Write(JsonNode node)
{
    Console.WriteLine(node.ToJsonString());
}

static string Scrub(string text)
{
    return Regex.Replace(text, "(?i)(password\\s*=\\s*)([^;\\s'\"]+)", "$1***");
}
