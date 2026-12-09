// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The wire names and OSD types OSD.SerializeMembers and OSD.DeserializeMembers
// give the six UserProfiles model classes. OpenMetaverse is a NuGet package
// with no source in the pin, so this is the only way to read that behaviour
// other than by running it. stdout is one JSON object.

using System.Text.Json.Nodes;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Framework;

static class MemberCases
{
    const string Id = "11111111-1111-4111-8111-111111111111";
    const string Other = "22222222-2222-4222-8222-222222222222";

    public static int Run()
    {
        var rows = new JsonArray();

        var ad = new UserClassifiedAdd
        {
            ClassifiedId = UUID.Parse(Id),
            CreatorId = UUID.Parse(Other),
            CreationDate = 1_700_000_000,
            ExpirationDate = 1_700_604_800,
            Category = 3,
            Name = "A shop",
            Description = "Tea",
            ParcelId = UUID.Parse(Other),
            ParentEstate = 7,
            SnapshotId = UUID.Parse(Id),
            SimName = "Sim",
            GlobalPos = "<1,2,3>",
            ParcelName = "Parcel",
            Flags = 6,
            Price = 250,
        };
        rows.Add(Member("UserClassifiedAdd", ad));

        var pick = new UserProfilePick
        {
            PickId = UUID.Parse(Id),
            CreatorId = UUID.Parse(Other),
            TopPick = true,
            Name = "Pick",
            OriginalName = "Old",
            Desc = "Desc",
            ParcelId = UUID.Parse(Other),
            SnapshotId = UUID.Parse(Id),
            ParcelName = "Parcel",
            SimName = "Sim",
            GlobalPos = "<4,5,6>",
            Gatekeeper = "gate",
            SortOrder = 2,
            Enabled = true,
        };
        rows.Add(Member("UserProfilePick", pick));

        var note = new UserProfileNotes
        {
            UserId = UUID.Parse(Id),
            TargetId = UUID.Parse(Other),
            Notes = "note",
        };
        rows.Add(Member("UserProfileNotes", note));

        var props = new UserProfileProperties
        {
            UserId = UUID.Parse(Id),
            PartnerId = UUID.Parse(Other),
            PublishProfile = true,
            PublishMature = false,
            WebUrl = "https://example.invalid",
            WantToMask = 5,
            WantToText = "want",
            SkillsMask = 9,
            SkillsText = "skills",
            Language = "en",
            ImageId = UUID.Parse(Id),
            AboutText = "about",
            FirstLifeImageId = UUID.Parse(Other),
            FirstLifeText = "first",
        };
        rows.Add(Member("UserProfileProperties", props));

        var prefs = new UserPreferences
        {
            UserId = UUID.Parse(Id),
            IMViaEmail = true,
            Visible = false,
            EMail = "Someone@Example.invalid",
        };
        rows.Add(Member("UserPreferences", prefs));

        var app = new UserAppData
        {
            TagId = "tag",
            DataKey = "key",
            UserId = Id,
            DataVal = "value",
        };
        rows.Add(Member("UserAppData", app));

        // The defaults a fresh instance carries, which the replies show when a
        // field was never set.
        rows.Add(Member("UserClassifiedAdd defaults", new UserClassifiedAdd()));
        rows.Add(Member("UserProfilePick defaults", new UserProfilePick()));
        rows.Add(Member("UserProfileNotes defaults", new UserProfileNotes()));
        rows.Add(Member("UserProfileProperties defaults", new UserProfileProperties()));
        rows.Add(Member("UserPreferences defaults", new UserPreferences()));
        rows.Add(Member("UserAppData defaults", new UserAppData()));

        Console.WriteLine(new JsonObject { ["members"] = rows }.ToJsonString());
        return 0;
    }

    static JsonObject Member(string label, object value)
    {
        var serialized = OSD.SerializeMembers(value);
        var row = new JsonObject
        {
            ["label"] = label,
            ["serialized"] = Json(serialized),
            ["types"] = Types(serialized),
        };

        // Round trip: deserialize the same map into a fresh instance of the
        // same type and serialize it again. A field the reflection path skips
        // shows up as a difference between the two.
        object copy = Activator.CreateInstance(value.GetType());
        OSD.DeserializeMembers(ref copy, serialized);
        row["round_trip"] = Json(OSD.SerializeMembers(copy));
        row["same"] = row["round_trip"].GetValue<string>() == row["serialized"].GetValue<string>();
        return row;
    }

    static JsonObject Types(OSDMap map)
    {
        var types = new JsonObject();
        foreach (KeyValuePair<string, OSD> pair in map)
            types[pair.Key] = pair.Value.Type.ToString();
        return types;
    }

    static string Json(OSD value) => OSDParser.SerializeJsonString(value);
}