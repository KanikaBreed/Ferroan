// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The Q643 capture: the ten read capability handlers over one case's service
// data, plus the service replies the Rust side is served for the same case.
//
// Two halves per row, and both come from the pin. The handler half runs the
// pin's own handler class over the pin's own module, answered by a stub
// service holding the case's data, and records the bytes, the status, the
// content type and any throw. The wire half runs the pin's own
// `ExperienceServicesConnector` against the pin's own served post handler over
// that same stub, and records the form and the reply bytes, so the Rust side
// is served bytes the pin wrote and posts a form the pin wrote.
//
// The ids are Q641's and Q642's, so the four captures describe one grid.

using OpenMetaverse;
using OpenSim.Services.Connectors;
using OpenSim.Services.Interfaces;

namespace Ferroan.ExperienceCapsOracle;

/// <summary>One recorded row: the data, the request, and what the pin answered.</summary>
sealed class Case
{
    public string Label = "";
    public string Cap = "";
    public string Method = "GET";
    /// <summary>The raw query string, without its leading `?`, as `Url.Query` spells it.</summary>
    public string Query = "";
    public UUID Agent = Rows.AgentA;
    /// <summary>Whether the scene holds a presence for the agent, which is what the module's group reads gate on (532, 560, 592, 618).</summary>
    public bool Presence = true;
    /// <summary>Whether `OnNewClient` filled the module's permission cache.</summary>
    public bool CacheSeen = true;
    public Dictionary<UUID, ulong> Powers = new();
    public Dictionary<UUID, bool> Permissions = new();
    public UUID[] Allowed = [];
    public UUID[] Key = [];
    public UUID[] Blocked = [];
    public UUID[] Owned = [];
    public UUID[] GroupExperiences = [];
    public ExperienceInfo[] Infos = [];
    public ExperienceInfo[] Found = [];
    /// <summary>The search text a `FindExperienceByName` row posts, decoded from its query.</summary>
    public string Search = string.Empty;
    /// <summary>
    /// The service reads this cap makes, as calls on the pinned connector, each
    /// tagged with the shape it records: `pin` for a call the pin's own module
    /// makes, `coalesced` for the one read the Rust side makes where the pin
    /// makes several (deviation 4), and `gated` for a read the pin's scene
    /// presence gate closes and the Rust side's does not (deviation 8). Filled
    /// from the row's own final state by `Rows.Seal`; empty for the caps that
    /// read no service.
    /// </summary>
    public List<(Action<ExperienceServicesConnector> Call, string Shape)> Wire = [];
}

static class Rows
{
    // Q641's and Q642's ids, so the four captures describe one grid.
    public static readonly UUID AgentA = UUID.Parse("11111111-1111-4111-8111-111111111111");
    public static readonly UUID AgentB = UUID.Parse("22222222-2222-4222-8222-222222222222");
    public static readonly UUID GroupA = UUID.Parse("33333333-3333-4333-8333-333333333333");
    public static readonly UUID GroupB = UUID.Parse("44444444-4444-4444-8444-444444444444");
    public static readonly UUID Logo = UUID.Parse("55555555-5555-4555-8555-555555555555");
    public static readonly UUID First = UUID.Parse("66666666-6666-4666-8666-666666666666");
    public static readonly UUID Second = UUID.Parse("77777777-7777-4777-8777-777777777777");
    public static readonly UUID Third = UUID.Parse("88888888-8888-4888-8888-888888888888");

    /// <summary>The path every handler is run under, so a recorded page URL is reproducible.</summary>
    public const string CapPath = "/caps/00000000-0000-4000-8000-000000000643";

    /// <summary>
    /// The two power bits, read out of the pin's `UtopiaSkye.OpenMetaverse`
    /// 1.2.9 assembly through the enum the module itself casts
    /// (`ExperienceModule.cs` 537, 565, 595, 621), not transcribed: a pin that
    /// moved a bit moves the record with it.
    /// </summary>
    public static readonly ulong Admin = (ulong)GroupPowers.ExperienceAdmin;
    public static readonly ulong Creator = (ulong)GroupPowers.ExperienceCreator;

    /// <summary>The fourteen names `RegisterCaps` 131-165 registers, in its order.</summary>
    public static readonly string[] Registered =
    [
        "GetExperiences",
        "GetAdminExperiences",
        "GetCreatorExperiences",
        "AgentExperiences",
        "GetExperienceInfo",
        "IsExperienceAdmin",
        "IsExperienceContributor",
        "RegionExperiences",
        "UpdateExperience",
        "GetMetadata",
        "GroupExperiences",
        "FindExperienceByName",
        "ExperienceQuery",
        "ExperiencePreferences",
    ];

    /// <summary>One experience, with every field the map formats set.</summary>
    public static ExperienceInfo Info(
        UUID publicId,
        UUID owner,
        string name,
        string description,
        UUID group,
        string marketplace,
        int maturity,
        int properties,
        string slurl) => new()
    {
        public_id = publicId,
        owner_id = owner,
        name = name,
        description = description,
        group_id = group,
        logo = Logo,
        marketplace = marketplace,
        slurl = slurl,
        properties = properties,
        maturity = maturity,
    };

    /// <summary>
    /// The plain experience the paging and info rows are built from: owned by
    /// <see cref="AgentB"/>, in <see cref="GroupA"/>, no marketplace, so the
    /// map's `<string />` arm is the one recorded.
    /// </summary>
    public static ExperienceInfo Plain(UUID id, string name) =>
        Info(id, AgentB, name, "the " + name + " description", GroupA, string.Empty, 1, 7,
            "http://maps.secondlife.com/secondlife/Fixture/128/128/22");

    /// <summary>
    /// An experience whose name, description and slurl carry markup and an
    /// ampersand, and whose marketplace is set. The pin escapes none of the
    /// three text fields (823-835) and wraps a set marketplace in
    /// `<string>{0}</string>` (820), so both arms are recorded.
    /// </summary>
    public static ExperienceInfo Markup() =>
        Info(Third, AgentA, "Te<a>st & \"co\"", "a < b & c > d", GroupB, "market|place", 3, 9,
            "http://maps.secondlife.com/secondlife/F?a=1&b=2");

    private static Case Named(string label, string cap, string query) => new()
    {
        Label = label,
        Cap = cap,
        Query = query,
    };

    /// <summary>The handler rows, in the order `RegisterCaps` registers them.</summary>
    public static List<Case> All()
    {
        var rows = new List<Case>();

        // GetExperiences (1448-1510): the connect-time cache's split, and an
        // agent the cache never saw as a row of its own, because
        // `GetAllowedExperiences` 406-421 answers an empty array for one and the
        // split of whatever it holds for the other.
        rows.Add(Permissions(new Dictionary<UUID, bool> { [First] = true, [Second] = true },
            "permissions allowed only"));
        rows.Add(Permissions(new Dictionary<UUID, bool> { [First] = false },
            "permissions blocked only"));
        rows.Add(Permissions(
            new Dictionary<UUID, bool> { [First] = true, [Second] = false, [Third] = true },
            "permissions both"));
        rows.Add(Permissions(new(), "permissions entry empty"));
        Case neverSeen = Permissions(new Dictionary<UUID, bool> { [First] = true },
            "permissions agent never seen");
        neverSeen.CacheSeen = false;
        rows.Add(neverSeen);

        // The admin and creator joins (524-550, 552-578): owned only, the group
        // bit, the union's order, two groups with one bit between them, an owned
        // id a group also returns, and a powers map with no presence behind it.
        // Every row whose groups are selected also holds experiences, so a port
        // that selected no group at all answers a different array and not the
        // same empty one.
        rows.Add(Joined("GetAdminExperiences", "admin owned only",
            owned: [First, Second], groups: []));
        rows.Add(Joined("GetAdminExperiences", "admin group bit",
            owned: [], groups: [(GroupA, Admin)], groupExperiences: [Second]));
        rows.Add(Joined("GetAdminExperiences", "admin union order",
            owned: [First, Second], groups: [(GroupA, Admin)], groupExperiences: [Second, Third]));
        rows.Add(Joined("GetAdminExperiences", "admin two groups one bit",
            owned: [], groups: [(GroupA, Admin), (GroupB, Admin | Creator)],
            groupExperiences: [Second, Third]));
        rows.Add(Joined("GetAdminExperiences", "admin owned also in group",
            owned: [First], groups: [(GroupA, Admin)], groupExperiences: [First]));
        Case noPresence = Joined("GetAdminExperiences", "admin powers without presence",
            owned: [First], groups: [(GroupA, Admin)], groupExperiences: [Second]);
        noPresence.Presence = false;
        rows.Add(noPresence);

        rows.Add(Joined("GetCreatorExperiences", "creator owned only",
            owned: [First], groups: []));
        rows.Add(Joined("GetCreatorExperiences", "creator group bit",
            owned: [Second], groups: [(GroupA, Creator)], groupExperiences: [Third]));
        // One row per bit on one agent: a port that tested one bit for both
        // caps answers the same list twice and differs here, in the bytes and
        // in the second form this row does not post.
        rows.Add(Joined("GetCreatorExperiences", "creator not the admin bit",
            owned: [], groups: [(GroupA, Admin)]));

        // GetExperienceInfo (1286-1349): a present id, a missing one, a repeated
        // key (read through `GetValues`, so an array), a malformed one (the
        // static `UUID.Parse` throws), no key at all — which throws, because
        // `GetValues` answers null and the handler's `foreach` walks it — and
        // three ids in one request, which is the one read the Rust side makes
        // where the pin makes three (deviation 4).
        rows.Add(Info2("info present", "public_id=" + First,
            [Plain(First, "First"), Plain(Second, "Second")]));
        rows.Add(Info2("info missing id", "public_id=" + Third, [Plain(First, "First")]));
        rows.Add(Info2("info repeated key", "public_id=" + Second + "&public_id=" + First,
            [Plain(First, "First"), Plain(Second, "Second")]));
        rows.Add(Info2("info malformed id", "public_id=not-a-uuid", [Plain(First, "First")]));
        rows.Add(Info2("info no key", "", [Plain(First, "First")]));
        rows.Add(Info2("info three ids",
            "public_id=" + First + "&public_id=" + Second + "&public_id=" + Third,
            [Plain(First, "First"), Plain(Second, "Second"), Markup()]));

        // IsExperienceAdmin (1173-1207) over IsExperienceAdmin 580-604, and
        // IsExperienceContributor (1135-1171) over 606-630. The handler reads
        // `experience_id` from the `Query` hashtable (1195-1201), not
        // `public_id`, so every row here spells that key.
        rows.Add(Status("IsExperienceAdmin", "is-admin owner", "experience_id=" + First,
            owner: AgentA, group: UUID.Zero));
        rows.Add(Status("IsExperienceAdmin", "is-admin power holder", "experience_id=" + First,
            owner: AgentB, group: GroupA, powers: [(GroupA, Admin)]));
        rows.Add(Status("IsExperienceAdmin", "is-admin non holder", "experience_id=" + First,
            owner: AgentB, group: GroupA, powers: [(GroupA, Creator)]));
        rows.Add(Status("IsExperienceAdmin", "is-admin unresolved", "experience_id=" + Third,
            owner: AgentB, group: GroupA));
        rows.Add(Status("IsExperienceAdmin", "is-admin absent key", "",
            owner: AgentA, group: UUID.Zero));
        rows.Add(Status("IsExperienceAdmin", "is-admin malformed id", "experience_id=nope",
            owner: AgentA, group: UUID.Zero));
        Case zeroAgent = Status("IsExperienceAdmin", "is-admin zero agent",
            "experience_id=" + First, owner: AgentA, group: UUID.Zero);
        zeroAgent.Agent = UUID.Zero;
        rows.Add(zeroAgent);
        Case adminNoPresence = Status("IsExperienceAdmin", "is-admin powers without presence",
            "experience_id=" + First, owner: AgentB, group: GroupA, powers: [(GroupA, Admin)]);
        adminNoPresence.Presence = false;
        rows.Add(adminNoPresence);

        rows.Add(Status("IsExperienceContributor", "is-contributor owner",
            "experience_id=" + First, owner: AgentA, group: UUID.Zero));
        rows.Add(Status("IsExperienceContributor", "is-contributor power holder",
            "experience_id=" + First, owner: AgentB, group: GroupA, powers: [(GroupA, Creator)]));
        rows.Add(Status("IsExperienceContributor", "is-contributor admin bit is not",
            "experience_id=" + First, owner: AgentB, group: GroupA, powers: [(GroupA, Admin)]));

        // RegionExperiences (1209-1284): the estate's three lists set, and the
        // empty estate the cap answers until Q720 and Q722 carry them.
        rows.Add(Estate("region estate set", [First], [Second], [Third]));
        rows.Add(Estate("region estate empty", [], [], []));

        // GroupExperiences (909-948) and TB392: the group id is read from the
        // empty query key, which `BuildQueryHashtable` never puts in `Query`, so
        // three query shapes that name a group all answer the empty array. A
        // port that read the group id answered the first two differently.
        rows.Add(Grouped("group bare term", GroupA.ToString()));
        rows.Add(Grouped("group equals key", "=" + GroupA));
        rows.Add(Grouped("group named key", "group_id=" + GroupA));

        // FindExperienceByName (771-861): the paging window, both page buttons,
        // the escaped query and the default page size. The query values are
        // written the way a browser writes them, so the decoded search text and
        // the encoded form both reach the pin.
        rows.Add(Find("find no results", "query=Fixture", "Fixture", []));
        rows.Add(Find("find page one", "query=Fixture&page=1&page_size=2", "Fixture", Three()));
        rows.Add(Find("find page zero", "query=Fixture&page=0&page_size=2", "Fixture", Three()));
        rows.Add(Find("find negative page", "query=Fixture&page=-1&page_size=2", "Fixture", Three()));
        rows.Add(Find("find page past the end", "query=Fixture&page=9&page_size=2", "Fixture",
            [Plain(First, "First"), Plain(Second, "Second")]));
        // Both page sizes that must fall back to 30 carry three matches, so the
        // fallback is visible: 801-804 parse `page_size` and reset it on a
        // failure *or* a value that is not positive, and a window of two over
        // three matches would answer the same two maps either way.
        rows.Add(Find("find zero page size", "query=Fixture&page=1&page_size=0", "Fixture",
            Three()));
        rows.Add(Find("find nonnumeric page size", "query=Fixture&page=1&page_size=two", "Fixture",
            Three()));
        rows.Add(Find("find repeated page size", "query=Fixture&page=1&page_size=1&page_size=2",
            "Fixture", Three()));
        // The two directions the page and page-size parse turns on, which the
        // ordinary rows cannot show: `%00` reaches `int.TryParse` as a NUL,
        // which .NET accepts at the end and after whitespace and `str::trim()`
        // does not strip at all, and `%C2%85` reaches it as U+0085 NEL, which
        // is Unicode whitespace and not one of the six .NET strips. 801-804's
        // parse is the repository's pin-exact one for both, and the three rows
        // answer three different windows.
        rows.Add(Find("find page trailing nul", "query=Fixture&page=2%00&page_size=2", "Fixture",
            Three()));
        rows.Add(Find("find page unicode whitespace", "query=Fixture&page=2%C2%85&page_size=2",
            "Fixture", Three()));
        rows.Add(Find("find page size trailing nul", "query=Fixture&page=1&page_size=2%00",
            "Fixture", Three()));
        rows.Add(Find("find escaped query", "query=a+b%26c%3Dd", "a b&c=d", [Markup()]));
        rows.Add(Find("find default page size", "query=Fixture", "Fixture", Three()));

        // ExperienceQuery (871-907): the documented no-op.
        rows.Add(Queried("query one id", "experiences=" + First));
        rows.Add(Queried("query three ids", "experiences=" + First + "," + Second + "," + Third));
        rows.Add(Queried("query spaces between", "experiences=" + First + ", " + Second));
        rows.Add(Queried("query malformed part", "experiences=" + First + ",nope," + Third));
        rows.Add(Queried("query empty value", "experiences="));
        rows.Add(Queried("query absent key", ""));

        Seal(rows);
        return rows;
    }

    /// <summary>Three experiences, so a paging window is visible in the bytes.</summary>
    private static ExperienceInfo[] Three() =>
        [Plain(First, "First"), Plain(Second, "Second"), Markup()];

    private static Case Permissions(Dictionary<UUID, bool> permissions, string label)
    {
        Case row = Named(label, "GetExperiences", string.Empty);
        row.Permissions = permissions;
        return row;
    }

    private static Case Joined(string cap, string label, UUID[] owned,
        (UUID Group, ulong Powers)[] groups, UUID[] groupExperiences = null)
    {
        Case row = Named(label, cap, string.Empty);
        row.Owned = owned;
        row.GroupExperiences = groupExperiences ?? [];
        foreach ((UUID group, ulong powers) in groups)
        {
            row.Powers[group] = powers;
        }
        return row;
    }

    private static Case Info2(string label, string query, ExperienceInfo[] infos)
    {
        Case row = Named(label, "GetExperienceInfo", query);
        row.Infos = infos;
        return row;
    }

    private static Case Status(string cap, string label, string query, UUID owner, UUID group,
        (UUID Group, ulong Powers)[] powers = null)
    {
        Case row = Named(label, cap, query);
        row.Infos = [Info(First, owner, "First", "the first description", group, string.Empty, 1, 7,
            "http://maps.secondlife.com/secondlife/Fixture/1/2/3")];
        foreach ((UUID g, ulong p) in powers ?? [])
        {
            row.Powers[g] = p;
        }
        return row;
    }

    private static Case Estate(string label, UUID[] allowed, UUID[] key, UUID[] blocked)
    {
        Case row = Named(label, "RegionExperiences", string.Empty);
        row.Allowed = allowed;
        row.Key = key;
        row.Blocked = blocked;
        return row;
    }

    private static Case Grouped(string label, string query) => Named(label, "GroupExperiences", query);

    private static Case Find(string label, string query, string search, ExperienceInfo[] found)
    {
        Case row = Named(label, "FindExperienceByName", query);
        row.Search = search;
        row.Found = found;
        return row;
    }

    private static Case Queried(string label, string query) => Named(label, "ExperienceQuery", query);

    /// <summary>
    /// The service reads each row makes, from the row's own final state and in
    /// the order the pin's module makes them. Kept out of the builders above so
    /// the list follows the row as it stands after its last field is set: the
    /// presence gate at 532, 560, 592 and 618 is one of those fields, and a row
    /// with no presence posts no group read however many powers its client
    /// holds.
    /// </summary>
    private static void Seal(List<Case> rows)
    {
        foreach (Case row in rows)
        {
            switch (row.Cap)
            {
                case "GetExperiences":
                {
                    UUID agent = row.Agent;
                    row.Wire.Add((connector => connector.FetchExperiencePermissions(agent), "pin"));
                    break;
                }
                case "GetAdminExperiences":
                case "GetCreatorExperiences":
                {
                    ulong bit = row.Cap == "GetAdminExperiences" ? Admin : Creator;
                    UUID agent = row.Agent;
                    row.Wire.Add((connector => connector.GetAgentExperiences(agent), "pin"));
                    UUID[] held = [.. row.Powers
                        .Where(pair => (pair.Value & bit) != 0)
                        .Select(pair => pair.Key)];
                    if (held.Length > 0)
                    {
                        UUID[] groups = held;
                        // The pin's gate is a scene presence (532, 560): with
                        // none it answers the owned ids alone and never posts
                        // this read, which `pin_calls` and the body record. This
                        // side holds no presence to gate on (deviation 8), so the
                        // row records the read it does make — the pinned
                        // connector's own form and the pinned served handler's own
                        // reply for the groups the row's powers select — and marks
                        // it `gated`, so the replay can keep it apart from a read
                        // the pin itself made.
                        row.Wire.Add((connector => connector.GetExperiencesForGroups(groups),
                            row.Presence ? "pin" : "gated"));
                    }
                    break;
                }
                case "GetExperienceInfo":
                {
                    // The pin resolves each id through `GetExperienceInfo(id,
                    // fetch: false)` — the interface's `false` default at
                    // IExperienceModule.cs 20, reached from 1318 — so a cold
                    // cache answers one service read per id. The row records
                    // those, and beside them the one read the Rust side makes:
                    // the same connector call over the whole list, which is the
                    // form and the reply bytes the replay is served. Deviation 4.
                    UUID[] ids = [.. QueryIds(row.Query, "public_id")];
                    foreach (UUID id in ids)
                    {
                        UUID single = id;
                        row.Wire.Add((connector => connector.GetExperienceInfos([single]), "pin"));
                    }
                    // A term the static parse rejects throws at 1316 before any
                    // read, so that row records no coalesced read either. Every
                    // other row records the one read this side makes, the empty
                    // list an absent key gives included: the pin throws there
                    // and this side reads, which is TB393.
                    if (QueryTerms(row.Query, "public_id").Count() == ids.Length)
                    {
                        row.Wire.Add((connector => connector.GetExperienceInfos(ids), "coalesced"));
                    }
                    break;
                }
                case "IsExperienceAdmin":
                case "IsExperienceContributor":
                {
                    // `GetExperienceInfo(id, fetch: true)` (582, 608) bypasses
                    // the cache, so every row here is one read whether or not a
                    // sibling row already filled the cache.
                    UUID[] ids = [.. QueryIds(row.Query, "experience_id")];
                    if (ids.Length > 0)
                    {
                        UUID single = ids[0];
                        row.Wire.Add((connector => connector.GetExperienceInfos([single]), "pin"));
                    }
                    break;
                }
                case "FindExperienceByName":
                {
                    string search = row.Search;
                    row.Wire.Add((connector => connector.FindExperiencesByName(search), "pin"));
                    break;
                }
            }
        }
    }

    /// <summary>
    /// The values a query names under one key, in the order the request spells
    /// them and with the repeats kept, because the pin reads them through
    /// `GetValues` (1305-1315) and answers one map per value.
    /// </summary>
    private static IEnumerable<UUID> QueryIds(string query, string key)
    {
        foreach (string term in QueryTerms(query, key))
        {
            if (UUID.TryParse(term, out UUID id))
            {
                yield return id;
            }
        }
    }

    /// <summary>
    /// The raw values a query names under one key, parseable or not. The
    /// difference between the two counts is what tells a request whose id the
    /// static `UUID.Parse` (1316) rejects — which throws before any service
    /// read — from a request that names none at all.
    /// </summary>
    private static IEnumerable<string> QueryTerms(string query, string key)
    {
        foreach (string term in query.Split('&'))
        {
            int equals = term.IndexOf('=');
            if (equals >= 0 && term[..equals] == key)
            {
                yield return term[(equals + 1)..];
            }
        }
    }
}