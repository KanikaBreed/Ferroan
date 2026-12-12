// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Data;
using System.Data.Common;
using System.Data.SQLite;
using System.Reflection;
using System.Text.Json;
using System.Text.Json.Nodes;
using MySqlConnector;
using Npgsql;
using OpenMetaverse;
using OpenMetaverse.StructuredData;
using OpenSim.Data.MySQL;
using OpenSim.Data.PGSQL;
using OpenSim.Data.SQLite;
using OpenSim.Framework;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.Framework.Scenes.Serialization;
using OpenSim.Region.PhysicsModules.SharedBase;

const string Region = "11111111-1111-1111-1111-111111111111";
const string OtherRegion = "22222222-2222-2222-2222-222222222222";
const string Owner = "00000000-0000-0000-0000-000000000001";
const string LastOwner = "00000000-0000-0000-0000-000000000002";
const string GroupOwner = "00000000-0000-0000-0000-000000000003";
const string Creator = "00000000-0000-0000-0000-000000000004";
const string Rezzer = "00000000-0000-0000-0000-000000000005";
const string Sound = "00000000-0000-0000-0000-0000000000aa";
const string CollisionSound = "00000000-0000-0000-0000-0000000000bb";

const string PrimA = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa1";
const string RootB = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb1";
const string ChildB3 = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb3";
const string ChildB2 = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb2";
const string RootC = "cccccccc-cccc-cccc-cccc-ccccccccccc1";
const string ChildC2 = "cccccccc-cccc-cccc-cccc-ccccccccccc2";
const string ChildC3 = "cccccccc-cccc-cccc-cccc-ccccccccccc3";
const string PrimD = "dddddddd-dddd-dddd-dddd-ddddddddddd1";
const string PrimF = "ffffffff-ffff-ffff-ffff-fffffffffff1";
const string NullPrim = "99999999-9999-9999-9999-999999999991";
const string Orphan = "99999999-9999-9999-9999-999999999992";
const string OrphanFollower = "99999999-9999-9999-9999-999999999993";
const string OrphanClaimant = "99999999-9999-9999-9999-999999999994";
const string MissingParent = "abababab-abab-abab-abab-abababababab";
const string RewriteGroup = "88888888-8888-8888-8888-888888888880";
const string RewriteRoot = "88888888-8888-8888-8888-888888888881";
const string RewriteChild = "88888888-8888-8888-8888-888888888882";

if (args.Length == 0)
{
    Console.Error.WriteLine("usage: regionstore-oracle seed <db> | prim-seed <db> <region-uuid> <owner-uuid> | prim-load-seed <db> <region-uuid> <owner-uuid> | load <db> <region-uuid> <pin> | bulk <db> <region-uuid> <count> | mysql-seed <ado> | mysql-load <ado> <region-uuid> <pin> | postgres-seed <ado> | postgres-load <ado> <region-uuid> <pin> | settings-seed <db> | settings-load <db> <region-uuid> <pin> | settings-store <db> <region-uuid> <pin> | settings-read <db> <region-uuid> <pin> | settings-resave <db> <region-uuid> <pin> | mysql-settings-store <ado> <region-uuid> <pin> | mysql-settings-read <ado> <region-uuid> <pin> | mysql-settings-resave <ado> <region-uuid> <pin> | postgres-settings-store <ado> <region-uuid> <pin> | postgres-settings-read <ado> <region-uuid> <pin> | postgres-settings-resave <ado> <region-uuid> <pin> | serialize <db> <region-uuid> <pin> | read <xml-json> <pin> | coalesced <xml-dump> <pin> | probe <probe-json> <pin> | parcels <scratch-db> <seed-sql> <region-uuid> <pin> | terrain-load <db> <region-uuid> <pin> | mysql-terrain-load <ado> <region-uuid> <pin> | postgres-terrain-load <ado> <region-uuid> <pin> | mysql-terrain-seed <ado> <region-uuid> | postgres-terrain-seed <ado> <region-uuid> | environment-text <pin> | environment-apply <pin> | reopen-seed <mysql|postgres> <ado> <region> | reopen-load <mysql|postgres> <ado> <region> <pin> | environment-load <db> <region-uuid> <pin> | environment-store <db> <region-uuid> <pin> | environment-remove <db> <region-uuid> <pin> | mysql-environment-load <ado> <region-uuid> <pin> | mysql-environment-store <ado> <region-uuid> <pin> | mysql-environment-remove <ado> <region-uuid> <pin> | postgres-environment-load <ado> <region-uuid> <pin> | postgres-environment-store <ado> <region-uuid> <pin> | postgres-environment-remove <ado> <region-uuid> <pin> | scales <pin> | inertia <pin> | rotation-crosscheck <pin>");
    return 2;
}

try
{
    switch (args[0])
    {
        case "seed" when args.Length == 2:
            Seed(args[1]);
            return 0;
        case "load" when args.Length == 4:
            Load(args[1], args[2], args[3]);
            return 0;
        case "prim-seed" or "prim-load-seed" when args.Length == 4:
            SeedPrimUpdates(args[1], new UUID(args[2]), new UUID(args[3]), args[0] == "prim-load-seed");
            return 0;
        case "bulk" when args.Length == 4:
            Bulk(args[1], args[2], args[3]);
            return 0;
        case "mysql-seed" when args.Length == 2:
            SeedMysql(args[1]);
            return 0;
        case "mysql-load" when args.Length == 4:
            LoadMysql(args[1], args[2], args[3]);
            return 0;
        case "postgres-seed" when args.Length == 2:
            SeedPostgres(args[1]);
            return 0;
        case "postgres-load" when args.Length == 4:
            LoadPostgres(args[1], args[2], args[3]);
            return 0;
        case "parcels" when args.Length == 5:
            LoadParcels(args[1], args[2], args[3], args[4]);
            return 0;
        case "settings-seed" when args.Length == 2:
            SeedSettings(args[1]);
            return 0;
        case "settings-load" when args.Length == 4:
            LoadSettings(args[1], args[2], args[3]);
            return 0;
        case "settings-store" when args.Length == 4:
            SettingsStore(new SQLiteSimulationData(), "Data Source=" + Path.GetFullPath(args[1]) + ";Version=3;", args[2], args[3]);
            return 0;
        case "settings-read" when args.Length == 4:
            SettingsRead(new SQLiteSimulationData(), "Data Source=" + Path.GetFullPath(args[1]) + ";Version=3;", args[2], args[3]);
            return 0;
        case "settings-resave" when args.Length == 4:
            SettingsResave(new SQLiteSimulationData(), "Data Source=" + Path.GetFullPath(args[1]) + ";Version=3;", args[2], args[3]);
            return 0;
        case "mysql-settings-store" when args.Length == 4:
            SettingsStore(new MySQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "mysql-settings-read" when args.Length == 4:
            SettingsRead(new MySQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "mysql-settings-resave" when args.Length == 4:
            SettingsResave(new MySQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "postgres-settings-store" when args.Length == 4:
            SettingsStore(new PGSQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "postgres-settings-read" when args.Length == 4:
            SettingsRead(new PGSQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "postgres-settings-resave" when args.Length == 4:
            SettingsResave(new PGSQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "serialize" when args.Length == 4:
            Serialize(args[1], args[2], args[3]);
            return 0;
        case "read" when args.Length == 3:
            ReadXml(args[1], args[2]);
            return 0;
        case "coalesced" when args.Length == 3:
            CaptureCoalesced(args[1], args[2]);
            return 0;
        case "probe" when args.Length == 3:
            ProbeXml(args[1], args[2]);
            return 0;
        case "terrain-load" when args.Length == 4:
            LoadTerrainRows(args[1], args[2], args[3]);
            return 0;
        case "mysql-terrain-load" when args.Length == 4:
            DumpTerrain(new MySQLSimulationData(), args[1], args[2], args[3],
                table => RawTerrainRowDb(new MySqlConnection(args[1]), table, args[2], "?RegionUUID", "RegionUUID", "Revision", "Heightfield", new UUID(args[2]).ToString()));
            return 0;
        case "postgres-terrain-load" when args.Length == 4:
            DumpTerrain(new PGSQLSimulationData(), args[1], args[2], args[3],
                table => RawTerrainRowDb(new NpgsqlConnection(args[1]), table, args[2], ":RegionUUID", "\"RegionUUID\"", "\"Revision\"", "\"Heightfield\"", new Guid(args[2])));
            return 0;
        case "mysql-terrain-seed" when args.Length == 3:
            SeedTerrain(new MySQLSimulationData(), args[1], args[2]);
            return 0;
        case "postgres-terrain-seed" when args.Length == 3:
            SeedTerrain(new PGSQLSimulationData(), args[1], args[2]);
            return 0;
        case "environment-text" when args.Length == 2:
            WriteEnvironment(args[1], null, SampleEnvironment());
            return 0;
        case "environment-apply" when args.Length == 2:
            EnvironmentApply(args[1]);
            return 0;
        case "environment-cell" when args.Length == 2:
            EnvironmentCell(args[1]);
            return 0;
        case "reopen-seed" when args.Length == 4:
            ReopenSeed(args[1], args[2], args[3]);
            return 0;
        case "reopen-load" when args.Length == 5:
            ReopenLoad(args[1], args[2], args[3], args[4]);
            return 0;
        case "environment-load" when args.Length == 4:
            EnvironmentLoad(new SQLiteSimulationData(), "Data Source=" + Path.GetFullPath(args[1]) + ";Version=3;", args[2], args[3]);
            return 0;
        case "environment-store" when args.Length == 4:
            EnvironmentStore(new SQLiteSimulationData(), "Data Source=" + Path.GetFullPath(args[1]) + ";Version=3;", args[2], args[3]);
            return 0;
        case "environment-remove" when args.Length == 4:
            EnvironmentRemove(new SQLiteSimulationData(), "Data Source=" + Path.GetFullPath(args[1]) + ";Version=3;", args[2], args[3]);
            return 0;
        case "mysql-environment-load" when args.Length == 4:
            EnvironmentLoad(new MySQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "mysql-environment-store" when args.Length == 4:
            EnvironmentStore(new MySQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "mysql-environment-remove" when args.Length == 4:
            EnvironmentRemove(new MySQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "postgres-environment-load" when args.Length == 4:
            EnvironmentLoad(new PGSQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "postgres-environment-store" when args.Length == 4:
            EnvironmentStore(new PGSQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "postgres-environment-remove" when args.Length == 4:
            EnvironmentRemove(new PGSQLSimulationData(), args[1], args[2], args[3]);
            return 0;
        case "scales" when args.Length == 2:
            ScaleProbe.Run(args[1]);
            return 0;
        case "inertia" when args.Length == 2:
            InertiaProbe.Run(args[1]);
            return 0;
        case "rotation-crosscheck" when args.Length == 2:
            RotationCrossCheck.Run(args[1]);
            return 0;
        default:
            Console.Error.WriteLine("usage: regionstore-oracle seed <db> | prim-seed <db> <region-uuid> <owner-uuid> | prim-load-seed <db> <region-uuid> <owner-uuid> | load <db> <region-uuid> <pin> | bulk <db> <region-uuid> <count> | mysql-seed <ado> | mysql-load <ado> <region-uuid> <pin> | postgres-seed <ado> | postgres-load <ado> <region-uuid> <pin> | settings-seed <db> | settings-load <db> <region-uuid> <pin> | settings-store <db> <region-uuid> <pin> | settings-read <db> <region-uuid> <pin> | settings-resave <db> <region-uuid> <pin> | mysql-settings-store <ado> <region-uuid> <pin> | mysql-settings-read <ado> <region-uuid> <pin> | mysql-settings-resave <ado> <region-uuid> <pin> | postgres-settings-store <ado> <region-uuid> <pin> | postgres-settings-read <ado> <region-uuid> <pin> | postgres-settings-resave <ado> <region-uuid> <pin> | serialize <db> <region-uuid> <pin> | read <xml-json> <pin> | coalesced <xml-dump> <pin> | probe <probe-json> <pin> | parcels <scratch-db> <seed-sql> <region-uuid> <pin> | terrain-load <db> <region-uuid> <pin> | mysql-terrain-load <ado> <region-uuid> <pin> | postgres-terrain-load <ado> <region-uuid> <pin> | mysql-terrain-seed <ado> <region-uuid> | postgres-terrain-seed <ado> <region-uuid> | environment-text <pin> | environment-apply <pin> | reopen-seed <mysql|postgres> <ado> <region> | reopen-load <mysql|postgres> <ado> <region> <pin> | environment-load <db> <region-uuid> <pin> | environment-store <db> <region-uuid> <pin> | environment-remove <db> <region-uuid> <pin> | mysql-environment-load <ado> <region-uuid> <pin> | mysql-environment-store <ado> <region-uuid> <pin> | mysql-environment-remove <ado> <region-uuid> <pin> | postgres-environment-load <ado> <region-uuid> <pin> | postgres-environment-store <ado> <region-uuid> <pin> | postgres-environment-remove <ado> <region-uuid> <pin> | scales <pin> | inertia <pin> | rotation-crosscheck <pin>");
            return 2;
    }
}
catch (Exception error)
{
    Console.Error.WriteLine(error.GetType().Name + ": " + error.Message);
    return 1;
}

static void Bulk(string path, string region, string countText)
{
    if (!UUID.TryParse(region, out UUID _))
        throw new ArgumentException("region id is not a UUID");
    if (!int.TryParse(countText, out int count) || count < 1 || count > 100_000)
        throw new ArgumentException("count must be from 1 to 100000");
    string full = Path.GetFullPath(path);
    Directory.CreateDirectory(Path.GetDirectoryName(full)!);
    if (File.Exists(full))
        File.Delete(full);
    string connection = "Data Source=" + full + ";Version=3;";
    SQLiteSimulationData store = new SQLiteSimulationData();
    try
    {
        store.Initialise(connection);
    }
    finally
    {
        store.Dispose();
    }

    using SQLiteConnection db = new SQLiteConnection(connection);
    db.Open();
    using SQLiteTransaction tx = db.BeginTransaction();
    for (int index = 0; index < count; index++)
    {
        string id = index.ToString("x8") + "-0000-4000-8000-000000000000";
        BasePrim(id, region, id, "prim").Insert(db, "prims");
    }
    tx.Commit();
}

// Exercise SQLiteSimulationData.StoreObject at Pin8 c401bceecd. Only synthetic
// objects enter this database. The live C# region opens a disposable copy.
static void SeedPrimUpdates(string path, UUID region, UUID owner, bool loadScene)
{
    if (File.Exists(path))
        throw new IOException("prim-seed needs a fresh database");
    UUID Id(int n) => new UUID($"65000000-0000-4000-8000-{n:x12}");
    SceneObjectPart Part(int n, string name, PrimitiveBaseShape shape, Vector3 position, Vector3 offset)
    {
        return new SceneObjectPart(owner, shape, position, Quaternion.Identity, offset)
        {
            UUID = Id(n), Name = name, CreationDate = 1700000000, PseudoCRC = 6500 + n
        };
    }

    Vector3 position = new Vector3(130, 128, 40);
    PrimitiveBaseShape box = PrimitiveBaseShape.Default;
    var textures = new Primitive.TextureEntry(Id(21));
    textures.CreateFace(1).MaterialID = Id(22);
    box.Textures = textures;
    SceneObjectPart root = Part(1, "box", box, position, Vector3.Zero);
    root.Text = "Pin8 box";
    root.Color = 0xd04080ff;
    root.MediaUrl = "https://example.invalid/prim";
    root.Sound = Id(23);
    root.SoundFlags = 1;
    root.SoundGain = 0.25;
    root.SoundRadius = 12;
    root.ParticleSystem = new Primitive.ParticleSystem { BurstPartCount = 3, PartMaxAge = 2, Texture = Id(24) }.GetBytes();
    root.TextureAnimation = new byte[] { 1, 0, 2, 2, 0, 0, 0, 0, 0, 0, 128, 64, 0, 0, 128, 63 };
    SceneObjectGroup group = new SceneObjectGroup(root);

    PrimitiveBaseShape mesh = PrimitiveBaseShape.CreateMesh(2, Id(25));
    mesh.SetScale(0.75f);
    mesh.ProfileBegin = mesh.ProfileHollow = 1;
    mesh.PathScaleY = 100;
    mesh.RenderMaterials = new Primitive.RenderMaterials {
        entries = new[] { new Primitive.RenderMaterials.RenderMaterialEntry { te_index = 1, id = Id(26) } }
    };
    var child = Part(2, "mesh", mesh, position, new Vector3(1, 2, 0.5f));
    child.RotationOffset = Quaternion.CreateFromAxisAngle(Vector3.UnitZ, 0.5f);
    group.AddPart(child);

    PrimitiveBaseShape tree = PrimitiveBaseShape.Default;
    tree.PCode = (byte)PCode.Tree;
    tree.State = 4;
    tree.SetScale(2);
    var vegetation = new SceneObjectGroup(Part(3, "tree", tree, new Vector3(134, 128, 40), Vector3.Zero));
    SceneObjectGroup RotatedVegetation(int n, PCode code)
    {
        var shape = PrimitiveBaseShape.Default;
        shape.PCode = (byte)code;
        shape.State = 3;
        var part = Part(n, code.ToString(), shape, new Vector3(132 + n, 128, 40), Vector3.Zero);
        part.RotationOffset = Quaternion.CreateFromAxisAngle(Vector3.UnitX, 0.75f);
        return new SceneObjectGroup(part);
    }
    var effects = PrimitiveBaseShape.Default;
    effects.PathTwist = -19;
    effects.PathTwistBegin = 7;
    effects.PathRadiusOffset = -11;
    effects.PathTaperX = -13;
    effects.PathTaperY = -17;
    effects.PathSkew = -23;
    effects.FlexiEntry = true;
    effects.FlexiSoftness = 2;
    effects.FlexiTension = 2.5f;
    effects.FlexiDrag = 1.5f;
    effects.FlexiGravity = -3;
    effects.FlexiWind = 0.5f;
    effects.FlexiForceX = 0.75f;
    effects.LightEntry = true;
    effects.LightColorR = 0.25f;
    effects.LightColorG = 0.5f;
    effects.LightColorB = 0.75f;
    effects.LightIntensity = 0.6f;
    effects.LightRadius = 8;
    effects.LightFalloff = 0.5f;
    effects.LightCutoff = 1.25f;
    effects.ProjectionEntry = true;
    effects.ProjectionTextureUUID = Id(27);
    effects.ProjectionFOV = 1.5f;
    effects.ProjectionFocus = -0.25f;
    effects.ProjectionAmbiance = 0.5f;
    effects.ReflectionProbe = new Primitive.ReflectionProbe { Ambiance = 0.75f, ClipDistance = 3.5f, Flags = 1 };
    var emitter = Part(6, "particle emitter", effects, new Vector3(138, 128, 40), Vector3.Zero);
    emitter.RotationOffset = Quaternion.CreateFromAxisAngle(Vector3.UnitY, -0.75f);
    emitter.Material = (byte)OpenMetaverse.Material.Glass;
    emitter.ClickAction = (byte)OpenMetaverse.ClickAction.Sit;
    emitter.Text = "Lumière 雪";
    emitter.Color = 0xff4080bb;
    emitter.ParticleSystem = new Primitive.ParticleSystem { BurstPartCount = 5, PartMaxAge = 4, Texture = Id(28) }.GetBytes();
    var speaker = Part(7, "looping sound", PrimitiveBaseShape.Default, new Vector3(139, 128, 40), Vector3.Zero);
    speaker.Sound = Id(29);
    speaker.SoundFlags = 1;
    speaker.SoundGain = 0.375;

    var animatedMesh = PrimitiveBaseShape.CreateMesh(1, Id(30));
    animatedMesh.SetScale(0.5f);
    animatedMesh.AnimeshEnabled = true;
    var animated = Part(8, "extended mesh flags", animatedMesh, new Vector3(140, 128, 40), Vector3.Zero);

    string connection = "Data Source=" + Path.GetFullPath(path) + ";Version=3;";
    var store = new SQLiteSimulationData();
    try
    {
        store.Initialise(connection);
        store.StoreObject(group, region);
        store.StoreObject(vegetation, region);
        store.StoreObject(RotatedVegetation(4, PCode.Grass), region);
        store.StoreObject(RotatedVegetation(5, PCode.NewTree), region);
        store.StoreObject(new SceneObjectGroup(emitter), region);
        store.StoreObject(new SceneObjectGroup(speaker), region);
        store.StoreObject(new SceneObjectGroup(animated), region);
        if (loadScene)
        {
            // 8 capture parts plus 246 linked pairs. StoreObject persists both
            // prim and shape rows; every local ID is allocated on scene load.
            for (int n = 9; n <= 500; n += 2)
            {
                int pair = (n - 9) / 2;
                var pos = new Vector3(112 + 2 * (pair % 16), 112 + 2 * (pair / 16), 40 + pair % 5);
                var shape = pair % 2 == 0 ? PrimitiveBaseShape.CreateBox() : PrimitiveBaseShape.CreateSphere();
                shape.Textures = new Primitive.TextureEntry(Id(1000 + n));
                shape.SetScale(0.5f + (pair % 4) * 0.125f);
                var parent = Part(n, "load root", shape, pos, Vector3.Zero);
                if (pair % 2 == 1)
                    parent.RotationOffset = new Quaternion(0, 0, 1, 0);
                var pairGroup = new SceneObjectGroup(parent);
                var cylinder = PrimitiveBaseShape.CreateCylinder();
                cylinder.SetScale(0.25f + (pair % 3) * 0.125f);
                cylinder.Textures = new Primitive.TextureEntry(Id(1001 + n));
                var linked = Part(n + 1, "load child", cylinder, pos, new Vector3(0.75f, (pair % 3) * 0.25f, 0.5f));
                linked.RotationOffset = new Quaternion(1, 0, 0, 0);
                pairGroup.AddPart(linked);
                store.StoreObject(pairGroup, region);
            }
        }
    }
    finally
    {
        store.Dispose();
    }
    // Exercise the restore path before the Text and MediaUrl setters cut to
    // 254 UTF-8 bytes and Scene.LoadPrimsFromStorage clears Scripted on the root.
    using var db = new SQLiteConnection(connection);
    db.Open();
    using var update = db.CreateCommand();
    update.CommandText = "UPDATE prims SET Text=@text, MediaURL=@url, ObjectFlags=ObjectFlags | @scripted WHERE UUID=@id";
    update.Parameters.AddWithValue("@text", new string('é', 126) + "雪");
    update.Parameters.AddWithValue("@url", "https://example.invalid/".PadRight(250, 'a') + "🌐雪");
    update.Parameters.AddWithValue("@scripted", (int)PrimFlags.Scripted);
    update.Parameters.AddWithValue("@id", speaker.UUID.ToString());
    if (update.ExecuteNonQuery() != 1)
        throw new InvalidDataException("missing sound prim in capture seed");
}

static void Seed(string path)
{
    string full = Path.GetFullPath(path);
    Directory.CreateDirectory(Path.GetDirectoryName(full)!);
    if (File.Exists(full))
        File.Delete(full);
    string connection = "Data Source=" + full + ";Version=3;";
    SQLiteSimulationData store = new SQLiteSimulationData();
    try
    {
        store.Initialise(connection);
    }
    finally
    {
        store.Dispose();
    }

    using SQLiteConnection db = new SQLiteConnection(connection);
    db.Open();
    using SQLiteTransaction tx = db.BeginTransaction();
    InsertPrims(db, false);
    InsertShapes(db, false);
    InsertItems(db, false);
    tx.Commit();
}

static void SeedMysql(string ado)
{
    MySQLSimulationData store = new MySQLSimulationData();
    try
    {
        store.Initialise(ado);
    }
    finally
    {
        store.Dispose();
    }

    using MySqlConnection db = new MySqlConnection(ado);
    db.Open();
    using (MySqlCommand version = db.CreateCommand())
    {
        version.CommandText = "SELECT version FROM migrations WHERE name = 'RegionStore'";
        object found = version.ExecuteScalar();
        if (found == null || Convert.ToInt32(found) != 71)
            throw new InvalidOperationException("RegionStore version is " + found);
    }
    InsertPrims(db, true);
    InsertShapes(db, true);
    InsertItems(db, true);
    InsertNullPrim(db);
    InsertOrphan(db);
}

static void SeedPostgres(string ado)
{
    PGSQLSimulationData store = new PGSQLSimulationData();
    try
    {
        store.Initialise(ado);
    }
    finally
    {
        store.Dispose();
    }

    using NpgsqlConnection db = new NpgsqlConnection(ado);
    db.Open();
    using (NpgsqlCommand version = db.CreateCommand())
    {
        version.CommandText = "SELECT version FROM migrations WHERE name = 'RegionStore'";
        object found = version.ExecuteScalar();
        if (found == null || Convert.ToInt32(found) != 62)
            throw new InvalidOperationException("RegionStore version is " + found);
    }
    InsertPrims(db, true);
    InsertShapes(db, true);
    InsertItems(db, true);
    InsertRewriteGroup(db);
}

static void InsertRewriteGroup(NpgsqlConnection db)
{
    BasePrim(RewriteRoot, Region, RewriteGroup, "rewrite-root").Set("LinkNumber", 0).Insert(db, "prims");
    BasePrim(RewriteChild, Region, RewriteGroup, "rewrite-child").Set("LinkNumber", 4).Insert(db, "prims");
    PlainShape(RewriteRoot).Set("Shape", 0).Insert(db, "primshapes");
    PlainShape(RewriteChild).Set("Shape", 0).Insert(db, "primshapes");
}

static void InsertNullPrim(MySqlConnection db)
{
    using (MySqlCommand insert = db.CreateCommand())
    {
        insert.CommandText = "INSERT INTO prims (UUID, RegionUUID, SceneGroupID) VALUES (@id, @region, @id)";
        insert.Parameters.AddWithValue("@id", NullPrim);
        insert.Parameters.AddWithValue("@region", Region);
        insert.ExecuteNonQuery();
    }
    NullNullable(db, "prims", "UUID", NullPrim, new HashSet<string> { "UUID", "RegionUUID", "SceneGroupID" });
    using (MySqlCommand shape = db.CreateCommand())
    {
        shape.CommandText = "INSERT INTO primshapes (UUID, Shape) VALUES (@id, 0)";
        shape.Parameters.AddWithValue("@id", NullPrim);
        shape.ExecuteNonQuery();
    }
    NullNullable(db, "primshapes", "UUID", NullPrim, new HashSet<string> { "UUID", "Shape" });
}

static void InsertOrphan(MySqlConnection db)
{
    BasePrim(Orphan, Region, MissingParent, "orphan").Set("LinkNumber", 4).Insert(db, "prims");
    PlainShape(Orphan).Set("Shape", 0).Insert(db, "primshapes");
    // Names the orphan, not its absent group, as its group. Its link number
    // sorts it after the orphan, which by then is the root of a linkset with
    // no stored root.
    BasePrim(OrphanFollower, Region, Orphan, "orphan-follower").Set("LinkNumber", 5).Insert(db, "prims");
    PlainShape(OrphanFollower).Set("Shape", 0).Insert(db, "primshapes");
    // Also names the orphan as its group, but its link number sorts it before
    // the orphan, so no linkset is registered under the orphan's id yet and it
    // is made the root of a linkset keyed by that id. The orphan's own
    // promotion then registers the orphan's id as an actual root, which wins
    // over the stored group id for `orphan-follower`.
    BasePrim(OrphanClaimant, Region, Orphan, "orphan-claimant").Set("LinkNumber", 1).Insert(db, "prims");
    PlainShape(OrphanClaimant).Set("Shape", 0).Insert(db, "primshapes");
}

static void NullNullable(MySqlConnection db, string table, string key, string id, HashSet<string> keep)
{
    List<string> columns = new List<string>();
    using (MySqlCommand list = db.CreateCommand())
    {
        list.CommandText = "SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = @table AND IS_NULLABLE = 'YES'";
        list.Parameters.AddWithValue("@table", table);
        using MySqlDataReader reader = list.ExecuteReader();
        while (reader.Read())
        {
            string name = reader.GetString(0);
            if (!keep.Contains(name))
                columns.Add(name);
        }
    }
    if (columns.Count == 0)
        return;
    string assigns = string.Join(", ", columns.ConvertAll(name => "`" + name.Replace("`", "``") + "` = NULL"));
    using MySqlCommand update = db.CreateCommand();
    update.CommandText = "UPDATE `" + table + "` SET " + assigns + " WHERE `" + key + "` = @id";
    update.Parameters.AddWithValue("@id", id);
    update.ExecuteNonQuery();
}

static void InsertPrims(DbConnection db, bool mysql)
{
    Row showcase = BasePrim(PrimA, Region, PrimA, "showcase")
        .Set("Text", "hello")
        .Set("Description", "desc")
        .Set("SitName", "sit")
        .Set("TouchName", "touch")
        .Set("ObjectFlags", 0x10681)
        .Set("PositionX", 0.5)
        .Set("PositionY", 1.5)
        .Set("PositionZ", 2.5)
        .Set("GroupPositionX", 10.0)
        .Set("GroupPositionY", 20.0)
        .Set("GroupPositionZ", 30.0)
        .Set("VelocityZ", 1.0)
        .Set("RotationW", 1.0)
        .Set("SitTargetOffsetX", 1.0)
        .Set("SitTargetActive", 0)
        .Set("standtargetx", 0.5)
        .Set("sitactrange", 2.5)
        .Set("ClickAction", 3)
        .Set("PayPrice", 10)
        .Set("PayButton1", 20)
        .Set("PayButton2", 30)
        .Set("PayButton3", 40)
        .Set("PayButton4", 50)
        .Set("LoopedSound", Sound)
        .Set("LoopedSoundGain", 0.5)
        .Set("TextureAnimation", Convert.ToBase64String(new byte[] { 0x10, 0x20, 0x30 }))
        .Set("ParticleSystem", Convert.ToBase64String(new byte[] { 0x40 }))
        .Set("CameraEyeOffsetX", 1.0)
        .Set("CameraEyeOffsetY", 2.0)
        .Set("CameraEyeOffsetZ", 3.0)
        .Set("CameraAtOffsetX", 4.0)
        .Set("CameraAtOffsetY", 5.0)
        .Set("CameraAtOffsetZ", 6.0)
        .Set("ForceMouselook", 1)
        .Set("ScriptAccessPin", 1234)
        .Set("AllowedDrop", 1)
        .Set("DieAtEdge", 1)
        .Set("SalePrice", 15)
        .Set("SaleType", 2)
        .Set("Material", 7)
        .Set("CollisionSound", CollisionSound)
        .Set("CollisionSoundVolume", 0.25);
    if (!mysql)
        showcase.Set("VolumeDetect", 1);
    if (db is MySqlConnection)
    {
        showcase.Set("AllowUnsit", 0);
        showcase.Set("ScriptedSitOnly", 1);
    }
    showcase
        .Set("CreatorID", Creator + ";https://host/agent")
        .Set("MediaURL", "http://example.test/media")
        .Set("AttachedPosX", 0.5)
        .Set("DynAttrs", DynXml())
        .Set("PhysicsShapeType", 1)
        .Set("Density", 2.0)
        .Set("GravityModifier", 1.5)
        .Set("Friction", 0.25)
        .Set("Restitution", 0.125)
        .Set("KeyframeMotion", KeyframeBlob())
        .Set("PassCollisions", 1)
        .Set("PassTouches", 1)
        .Set("RotationAxisLocks", 5)
        .Set("Vehicle", "<Vehicle><TYPE>2</TYPE><LMTIME>1.5</LMTIME></Vehicle>")
        .Set("RezzerID", Rezzer)
        .Set("PhysInertia", "<PhysicsInertia><MASS>2.5</MASS><CM><X>1</X><Y>2</Y><Z>3</Z></CM></PhysicsInertia>")
        .Set("pseudocrc", 42)
        .Set("sopanims", AnimationBlob())
        .Set("linksetdata", "{\"a\":{\"Value\":\"w\",\"Password\":\"\"},\"b\":{\"Value\":\"v\",\"Password\":\"secret\"}}")
        .Set("StartStr", "rez-arg")
        .Set("LinkNumber", 7)
        .Set("ColorR", 10)
        .Set("ColorG", 20)
        .Set("ColorB", 30)
        .Set("ColorA", 40)
        .Insert(db, "prims");

    BasePrim(RootB, Region, RootB, "link-restore")
        .Set("LinkNumber", 9)
        .Set("CreatorID", Creator + ";https://host;Name;extra")
        .Insert(db, "prims");
    BasePrim(ChildB3, Region, RootB, "child-three").Set("LinkNumber", 3).Insert(db, "prims");
    Row childTwo = BasePrim(ChildB2, Region, RootB, "child-two")
        .Set("LinkNumber", 2)
        .Set("SitTargetActive", 1)
        .Set("DynAttrs", "<llsd><map></map></llsd>")
        .Set("KeyframeMotion", new byte[] { 0x01, 0x02, 0x03, 0x04 })
        .Set("Vehicle", "<Vehicle></Vehicle>")
        .Set("PhysInertia", "<PhysicsInertia></PhysicsInertia>")
        .Set("sopanims", new byte[] { 0x00 })
        .Set("linksetdata", "not-json");
    // A null pseudo-CRC skips this prim after link numbers are chosen. MySQL and
    // PostgreSQL keep a readable value so their load still includes the row.
    if (db is SQLiteConnection)
        childTwo.Set("pseudocrc", DBNull.Value);
    childTwo.Insert(db, "prims");

    BasePrim(RootC, Region, RootC, "link-table").Insert(db, "prims");
    BasePrim(ChildC2, Region, RootC, "child-first").Insert(db, "prims");
    BasePrim(ChildC3, Region, RootC, "child-second").Set("LinkNumber", 5).Insert(db, "prims");
    // SQLite leaves this prim out and continues. On MySQL the same document
    // stops the region's load, so the successful MySQL seed does not include it.
    if (!mysql)
        BasePrim("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeee1", Region, RootC, "unparsed")
            .Set("DynAttrs", "<llsd><integer>1</integer></llsd>")
            .Insert(db, "prims");

    BasePrim(PrimD, Region, PrimD, "no-shape")
        .Set("SitTargetOffsetX", 2.0)
        .Set("pseudocrc", 0)
        .Insert(db, "prims");

    // The SQLite fixture keeps a row whose id does not parse. MySQL's load
    // reads that id as text and a bad id is not part of this store's dump.
    if (!mysql)
        BasePrim("not-a-uuid", Region, "not-a-uuid", "unbuildable").Insert(db, "prims");
    BasePrim(PrimF, OtherRegion, PrimF, "other-region").Insert(db, "prims");
}

static void InsertItems(DbConnection db, bool mysql)
{
    // Stored order is not item-id order. A null description, a creator id, a
    // creator endpoint with no name, and an unparsable experience id all load.
    Row note = TaskItem(PrimA, "c0000000-0000-0000-0000-000000000003", "00000000-0000-0000-0000-0000000000c3", "00000000-0000-0000-0000-0000000000d3", "note", 7, 7)
        .Set("creationDate", 1700000103)
        .Set("creatorID", Creator)
        .Set("nextPermissions", 11)
        .Set("currentPermissions", 22)
        .Set("basePermissions", 33)
        .Set("everyonePermissions", 44)
        .Set("groupPermissions", 55)
        .Set("flags", 66)
        // "nope" is the SQLite cell. A CHAR(36) value that is not a uuid stops
        // the MySQL load, so that seed stores the zero id the load would keep.
        .Set("experienceID", mysql ? "00000000-0000-0000-0000-000000000000" : "nope");
    // A null description stops the PostgreSQL load. The successful seed stores empty text.
    if (db is NpgsqlConnection)
        note.Set("description", "");
    note.Insert(db, "primitems");
    TaskItem(PrimA, "c0000000-0000-0000-0000-000000000001", "00000000-0000-0000-0000-0000000000c1", "00000000-0000-0000-0000-0000000000d1", "script", 10, 10)
        .Set("description", "runs")
        .Set("creationDate", 1700000101)
        .Set("creatorID", Creator + ";https://profile.example/agent")
        .Set("nextPermissions", 2147483647)
        .Set("currentPermissions", 2147483647)
        .Set("basePermissions", 2147483647)
        .Set("everyonePermissions", 2147483647)
        .Set("groupPermissions", 2147483647)
        .Set("flags", 0)
        .Set("experienceID", "00000000-0000-0000-0000-000000000000")
        .Insert(db, "primitems");
    TaskItem(PrimA, "c0000000-0000-0000-0000-000000000002", "00000000-0000-0000-0000-0000000000c2", "00000000-0000-0000-0000-0000000000d2", "box", 6, 6)
        .Set("description", "worn")
        .Set("creationDate", 1700000102)
        .Set("creatorID", Creator + ";https://profile.example/agent;Ada Lovelace")
        .Set("nextPermissions", 8)
        .Set("currentPermissions", 16)
        .Set("basePermissions", 32)
        .Set("everyonePermissions", 0)
        .Set("groupPermissions", 1)
        .Set("flags", 0)
        .Set("experienceID", "abcdefab-cdef-abcd-efab-cdefabcdefab")
        .Insert(db, "primitems");
    TaskItem(ChildB2, "b2222222-2222-2222-2222-222222222222", "00000000-0000-0000-0000-0000000000b2", "00000000-0000-0000-0000-0000000000e2", "mark", 3, 3)
        .Set("description", "child")
        .Set("creationDate", 1700000104)
        .Set("creatorID", Creator + ";")
        .Set("nextPermissions", 7)
        .Set("currentPermissions", 7)
        .Set("basePermissions", 7)
        .Set("everyonePermissions", 0)
        .Set("groupPermissions", 0)
        .Set("flags", 1)
        .Set("experienceID", "00000000-0000-0000-0000-000000000000")
        .Insert(db, "primitems");
    TaskItem(PrimD, "d0000000-0000-0000-0000-000000000009", "00000000-0000-0000-0000-0000000000d9", "00000000-0000-0000-0000-0000000000e9", "blank", 7, 7)
        .Set("description", "")
        .Set("creationDate", 1700000105)
        .Set("creatorID", "")
        .Set("nextPermissions", 0)
        .Set("currentPermissions", 0)
        .Set("basePermissions", 0)
        .Set("everyonePermissions", 0)
        .Set("groupPermissions", 0)
        .Set("flags", 0)
        .Insert(db, "primitems");
    TaskItem("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeee1", "e0000000-0000-0000-0000-000000000001", "00000000-0000-0000-0000-0000000000e1", "00000000-0000-0000-0000-0000000000f1", "gone", 7, 7)
        .Set("description", "unbuilt prim")
        .Set("creationDate", 1700000106)
        .Set("creatorID", Creator)
        .Set("experienceID", "00000000-0000-0000-0000-000000000000")
        .Insert(db, "primitems");
    TaskItem(PrimF, "f0000000-0000-0000-0000-000000000001", "00000000-0000-0000-0000-0000000000f2", "00000000-0000-0000-0000-0000000000f3", "elsewhere", 7, 7)
        .Set("description", "other region")
        .Set("creationDate", 1700000107)
        .Set("creatorID", Creator)
        .Set("experienceID", "00000000-0000-0000-0000-000000000000")
        .Insert(db, "primitems");
}

static Row TaskItem(string prim, string item, string asset, string folder, string name, int inv, int assetType)
{
    return new Row()
        .Set("itemID", item)
        .Set("primID", prim)
        .Set("assetID", asset)
        .Set("parentFolderID", folder)
        .Set("invType", inv)
        .Set("assetType", assetType)
        .Set("name", name)
        .Set("ownerID", Owner)
        .Set("lastOwnerID", LastOwner)
        .Set("groupID", GroupOwner);
}

static void InsertShapes(DbConnection db, bool mysql)
{
    Row Mark(Row row)
    {
        if (mysql)
            row.Set("Shape", 0);
        return row;
    }
    Mark(ShowcaseShape(PrimA)).Insert(db, "primshapes");
    Mark(PlainShape(RootB)).Insert(db, "primshapes");
    Mark(PlainShape(ChildB3)).Insert(db, "primshapes");
    Mark(PlainShape(ChildB2)
        .Set("Media", "<OSMedia type=\"none\"></OSMedia>")
        .Set("MatOvrd", new byte[] { 0x00 }))
        .Insert(db, "primshapes");
    Mark(PlainShape(RootC)).Insert(db, "primshapes");
    Mark(PlainShape(ChildC2)).Insert(db, "primshapes");
    Mark(PlainShape(ChildC3)).Insert(db, "primshapes");
    Mark(PlainShape(PrimF)).Insert(db, "primshapes");
}

static Row BasePrim(string uuid, string region, string group, string name)
{
    return new Row()
        .Set("UUID", uuid)
        .Set("RegionUUID", region)
        .Set("CreationDate", 1700000000)
        .Set("Name", name)
        .Set("SceneGroupID", group)
        .Set("Text", "")
        .Set("Description", "")
        .Set("SitName", "")
        .Set("TouchName", "")
        .Set("CreatorID", Creator)
        .Set("OwnerID", Owner)
        .Set("GroupID", GroupOwner)
        .Set("LastOwnerID", LastOwner)
        .Set("OwnerMask", 0)
        .Set("NextOwnerMask", 0)
        .Set("GroupMask", 0)
        .Set("EveryoneMask", 0)
        .Set("BaseMask", 0)
        .Set("PositionX", 0.0)
        .Set("PositionY", 0.0)
        .Set("PositionZ", 0.0)
        .Set("GroupPositionX", 0.0)
        .Set("GroupPositionY", 0.0)
        .Set("GroupPositionZ", 0.0)
        .Set("VelocityX", 0.0)
        .Set("VelocityY", 0.0)
        .Set("VelocityZ", 0.0)
        .Set("AngularVelocityX", 0.0)
        .Set("AngularVelocityY", 0.0)
        .Set("AngularVelocityZ", 0.0)
        .Set("AccelerationX", 0.0)
        .Set("AccelerationY", 0.0)
        .Set("AccelerationZ", 0.0)
        .Set("RotationX", 0.0)
        .Set("RotationY", 0.0)
        .Set("RotationZ", 0.0)
        .Set("RotationW", 0.0)
        .Set("ObjectFlags", 0);
}

static Row ShowcaseShape(string uuid)
{
    return new Row()
        .Set("UUID", uuid)
        .Set("ScaleX", 1.0)
        .Set("ScaleY", 2.0)
        .Set("ScaleZ", 3.0)
        .Set("PCode", 9)
        .Set("PathBegin", 10)
        .Set("PathEnd", 20)
        .Set("PathScaleX", 50)
        .Set("PathScaleY", 80)
        .Set("PathShearX", 1)
        .Set("PathShearY", 2)
        .Set("PathSkew", -3)
        .Set("PathCurve", 32)
        .Set("PathRadiusOffset", 4)
        .Set("PathRevolutions", 2)
        .Set("PathTaperX", -5)
        .Set("PathTaperY", 6)
        .Set("PathTwist", 7)
        .Set("PathTwistBegin", -8)
        .Set("ProfileBegin", 9)
        .Set("ProfileEnd", 11)
        .Set("ProfileCurve", 17)
        .Set("ProfileHollow", 100)
        .Set("Texture", new byte[] { 0x11, 0x22, 0x33, 0x44 })
        .Set("ExtraParams", new byte[] { 0x00, 0xaa })
        .Set("State", 2)
        .Set("Media", MediaXml())
        .Set("LastAttachPoint", 3)
        .Set("MatOvrd", MaterialBlob());
}

static Row PlainShape(string uuid)
{
    return new Row()
        .Set("UUID", uuid)
        .Set("ScaleX", 1.0)
        .Set("ScaleY", 1.0)
        .Set("ScaleZ", 1.0)
        .Set("PCode", 9)
        .Set("PathBegin", 0)
        .Set("PathEnd", 0)
        .Set("PathScaleX", 100)
        .Set("PathScaleY", 100)
        .Set("PathShearX", 0)
        .Set("PathShearY", 0)
        .Set("PathSkew", 0)
        .Set("PathCurve", 16)
        .Set("PathRadiusOffset", 0)
        .Set("PathRevolutions", 0)
        .Set("PathTaperX", 0)
        .Set("PathTaperY", 0)
        .Set("PathTwist", 0)
        .Set("PathTwistBegin", 0)
        .Set("ProfileBegin", 0)
        .Set("ProfileEnd", 0)
        .Set("ProfileCurve", 1)
        .Set("ProfileHollow", 0)
        .Set("Texture", new byte[] { 0x01, 0x02, 0x03 })
        .Set("ExtraParams", new byte[] { 0x00 })
        .Set("State", 0)
        .Set("LastAttachPoint", 0);
}

static string DynXml()
{
    return "<llsd><map><key>kept</key><map><key>store</key><map><key>n</key><integer>7</integer></map>"
        + "<key>dropped</key><integer>1</integer></map><key>badns</key><string>nope</string></map></llsd>";
}

static string MediaXml()
{
    return "<OSMedia type=\"sl\" version=\"0.1\"><OSData><llsd><array><map>"
        + "<key>alt_image_enable</key><boolean>1</boolean>"
        + "<key>auto_loop</key><boolean>1</boolean>"
        + "<key>auto_play</key><boolean>0</boolean>"
        + "<key>auto_scale</key><boolean>1</boolean>"
        + "<key>auto_zoom</key><boolean>0</boolean>"
        + "<key>controls</key><integer>1</integer>"
        + "<key>current_url</key><string>http://current.test</string>"
        + "<key>first_click_interact</key><boolean>1</boolean>"
        + "<key>height_pixels</key><integer>480</integer>"
        + "<key>home_url</key><string>http://home.test</string>"
        + "<key>perms_control</key><integer>1</integer>"
        + "<key>perms_interact</key><integer>4</integer>"
        + "<key>whitelist</key><array><string>http://ok.test</string></array>"
        + "<key>whitelist_enable</key><boolean>1</boolean>"
        + "<key>width_pixels</key><integer>640</integer>"
        + "</map><integer>0</integer></array></llsd></OSData></OSMedia>";
}

static byte[] KeyframeBlob()
{
    using MemoryStream stream = new MemoryStream();
    using BinaryWriter writer = new BinaryWriter(stream);
    writer.Write((byte)'K');
    writer.Write((byte)'F');
    writer.Write((byte)'M');
    writer.Write((byte)'1');
    writer.Write((uint)1);
    WriteVec(writer, 1f, 2f, 3f);
    WriteVec(writer, 4f, 5f, 6f);
    WriteQuat(writer, 0f, 0f, 0f, 1f);
    writer.Write(true);
    WriteVec(writer, 7f, 8f, 9f);
    writer.Write(false);
    WriteQuat(writer, 0f, 0f, 0f, 1f);
    writer.Write(10);
    writer.Write(20);
    WriteVec(writer, 0f, 1f, 0f);
    WriteVec(writer, 1f, 0f, 0f);
    writer.Write(1);
    writer.Write(false);
    writer.Write(true);
    WriteQuat(writer, 0f, 0f, 0f, 1f);
    WriteQuat(writer, 0f, 0f, 0f, 1f);
    writer.Write(5);
    writer.Write(5);
    WriteVec(writer, 0f, 0f, 0f);
    WriteVec(writer, 0f, 0f, 0f);
    writer.Write(0);
    writer.Write(2);
    writer.Write(3);
    writer.Write(true);
    writer.Write(4);
    writer.Write(6);
    writer.Flush();
    return stream.ToArray();
}

static void WriteVec(BinaryWriter writer, float x, float y, float z)
{
    writer.Write(x);
    writer.Write(y);
    writer.Write(z);
}

static void WriteQuat(BinaryWriter writer, float x, float y, float z, float w)
{
    writer.Write(x);
    writer.Write(y);
    writer.Write(z);
    writer.Write(w);
}

static byte[] AnimationBlob()
{
    UUID id = new UUID("12345678-1234-1234-1234-123456789abc");
    byte[] name = System.Text.Encoding.UTF8.GetBytes("wave");
    byte[] blob = new byte[2 + 16 + 1 + name.Length + 16];
    blob[0] = 2;
    id.GetBytes().CopyTo(blob, 2);
    blob[18] = (byte)name.Length;
    name.CopyTo(blob, 19);
    return blob;
}

static byte[] MaterialBlob()
{
    byte[] text = System.Text.Encoding.UTF8.GetBytes("face-data");
    byte[] blob = new byte[4 + text.Length];
    blob[0] = 1;
    blob[1] = 1;
    blob[2] = (byte)text.Length;
    blob[3] = 0;
    text.CopyTo(blob, 4);
    return blob;
}

// Both terrain rows through the pin's LoadTerrain and LoadBakedTerrain for a
// 256 m region. Each map is its cells as float bits, Y outer and X inner (the
// order GetDatabaseBlob writes), the stored revision, and whether the pin's
// own GetDatabaseBlob of that map gives the stored bytes.
static void LoadTerrainRows(string path, string regionText, string pin)
{
    string full = Path.GetFullPath(path);
    DumpTerrain(new SQLiteSimulationData(), "Data Source=" + full + ";Version=3;", regionText, pin,
        table => RawTerrainRow(full, table, regionText));
}

// One backend's LoadTerrain and LoadBakedTerrain for a 256 m region, with the
// stored row beside each map.
static void DumpTerrain(
    ISimulationDataStore store,
    string connection,
    string regionText,
    string pin,
    Func<string, (long revision, byte[] blob)?> raw)
{
    UUID region = new UUID(regionText);
    TerrainData terrain;
    TerrainData baked;
    try
    {
        store.Initialise(connection);
        terrain = store.LoadTerrain(region, 256, 256, (int)Constants.RegionHeight);
        baked = store.LoadBakedTerrain(region, 256, 256, (int)Constants.RegionHeight);
    }
    finally
    {
        store.Dispose();
    }

    JsonObject dump = new JsonObject
    {
        ["pin"] = pin,
        ["region"] = region.ToString(),
        ["terrain"] = TerrainJson(terrain, raw("terrain")),
        ["bakedterrain"] = TerrainJson(baked, raw("bakedterrain")),
    };
    Console.Out.Write(dump.ToJsonString(new JsonSerializerOptions { WriteIndented = false }));
    Console.Out.WriteLine();
}

// The pin's own StoreTerrain and StoreBakedTerrain of a new pinhead-island,
// as Scene.LoadWorldMap stores it. MySQL stores from a fire-and-forget
// callback; FireAndForgetMethod.None runs it before this returns.
static void SeedTerrain(ISimulationDataStore store, string connection, string regionText)
{
    Util.FireAndForgetMethod = FireAndForgetMethod.None;
    UUID region = new UUID(regionText);
    TerrainChannel channel = new TerrainChannel("pinhead-island", 256, 256, (int)Constants.RegionHeight);
    try
    {
        store.Initialise(connection);
        store.StoreTerrain(channel.GetTerrainData(), region);
        store.StoreBakedTerrain(channel.GetTerrainData(), region);
    }
    finally
    {
        store.Dispose();
    }
}

// The first stored row of `table` for the region, as the backend returns it.
static (long revision, byte[] blob)? RawTerrainRowDb(
    DbConnection db,
    string table,
    string regionText,
    string parameter,
    string regionColumn,
    string revisionColumn,
    string heightColumn,
    object region)
{
    using (db)
    {
        db.Open();
        using DbCommand cmd = db.CreateCommand();
        cmd.CommandText = "select " + revisionColumn + ", " + heightColumn + " from " + table +
            " where " + regionColumn + " = " + parameter;
        DbParameter value = cmd.CreateParameter();
        value.ParameterName = parameter.TrimStart('?', ':');
        value.Value = region;
        cmd.Parameters.Add(value);
        using DbDataReader row = cmd.ExecuteReader();
        if (!row.Read() || row.IsDBNull(1))
            return null;
        return (Convert.ToInt64(row[0]), (byte[])row[1]);
    }
}

static (long revision, byte[] blob)? RawTerrainRow(string path, string table, string region)
{
    using SQLiteConnection db = new SQLiteConnection("Data Source=" + path + ";Version=3;");
    db.Open();
    using SQLiteCommand cmd = new SQLiteCommand(
        "select Revision, Heightfield from " + table + " where RegionUUID = :RegionUUID", db);
    cmd.Parameters.Add(new SQLiteParameter(":RegionUUID", region));
    using SQLiteDataReader row = cmd.ExecuteReader();
    if (!row.Read())
        return null;
    return (Convert.ToInt64(row["Revision"]), (byte[])row["Heightfield"]);
}

static JsonNode TerrainJson(TerrainData map, (long revision, byte[] blob)? raw)
{
    if (map is null)
        return null;
    JsonArray cells = new JsonArray();
    for (int y = 0; y < map.SizeY; y++)
        for (int x = 0; x < map.SizeX; x++)
            cells.Add(BitConverter.SingleToUInt32Bits(map[x, y]));
    map.GetDatabaseBlob(out int revision, out Array blob);
    byte[] ours = (byte[])blob;
    return new JsonObject
    {
        ["size_x"] = map.SizeX,
        ["size_y"] = map.SizeY,
        ["stored_revision"] = raw?.revision,
        ["stored_bytes"] = raw?.blob.Length,
        ["csharp_revision"] = revision,
        ["csharp_bytes"] = ours.Length,
        ["csharp_blob_is_stored_blob"] = raw is not null && ours.AsSpan().SequenceEqual(raw.Value.blob),
        ["cells"] = cells,
    };
}

static void Load(string path, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    string full = Path.GetFullPath(path);
    Dictionary<string, RawPrim> prims = ReadPrimRaw(full);
    Dictionary<string, RawShape> shapes = ReadShapeRaw(full);

    List<SceneObjectGroup> groups;
    SQLiteSimulationData store = new SQLiteSimulationData();
    try
    {
        store.Initialise("Data Source=" + full + ";Version=3;");
        groups = store.LoadObjects(region);
    }
    finally
    {
        store.Dispose();
    }
    WriteDump(groups, prims, shapes, region, pin);
}

static void Serialize(string path, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    string full = Path.GetFullPath(path);
    List<SceneObjectGroup> groups;
    SQLiteSimulationData store = new SQLiteSimulationData();
    try
    {
        store.Initialise("Data Source=" + full + ";Version=3;");
        groups = store.LoadObjects(region);
    }
    finally
    {
        store.Dispose();
    }

    SerializeDump root = new SerializeDump
    {
        pin = pin,
        region = region.ToString(),
        groups = new List<SerializeGroup>()
    };
    foreach (SceneObjectGroup group in groups)
    {
        root.groups.Add(new SerializeGroup
        {
            id = group.RootPart.UUID.ToString(),
            xml2 = SceneObjectSerializer.ToXml2Format(group),
            original = SceneObjectSerializer.ToOriginalXmlFormat(group)
        });
    }

    // Keep writer-only inputs out of the XML reader fixture. XmlTextWriter
    // emits references for characters that an XML 1.0 parser can reject.
    SceneObjectGroup probe = groups.First(g => g.RootPart.Name == "showcase");
    SceneObjectPart part = probe.RootPart;
    string special = "x\r\n\t<>&\"'+`\\\u0001\u001f\u007f\ufffe\uffffé😀";
    part.Description = special;
    part.SoundGain = (double)0.1f;
    part.AllowUnsit = false;
    part.ScriptedSitOnly = true;
    part.LinksetData = new LinksetData();
    part.LinksetData.AddOrUpdateLinksetDataKey("key", special, "");
    using var stream = new MemoryStream();
    using var bytes = new BinaryWriter(stream);
    bytes.Write((byte)8);
    void Entry(ushort kind, string hex)
    {
        byte[] data = Convert.FromHexString(hex);
        bytes.Write(kind);
        bytes.Write(data.Length);
        bytes.Write(data);
    }
    const string id = "0123456789ABCDEF0123456789ABCDEF";
    Entry(0x10, "870A64050000803F0000004000004040"); // flexible
    Entry(0x20, "10204080000080400000003F0000803F"); // light
    Entry(0x30, id + "01");                           // sculpt
    Entry(0x60, id + "05");                           // mesh sculpt type
    Entry(0x40, id + "0000803F0000003F0000803E");     // projection
    Entry(0x70, "03000000");                          // mesh flags
    Entry(0x90, "0000003F0000004003");                // reflection probe
    Entry(0x80, "0102" + id);                         // render materials
    byte[] seed = stream.ToArray();
    // SQLite builds ExtraParams first, then restores the separate MatOvrd column.
    byte[] overrides = part.Shape.RenderMaterialsOvrToRawBin();
    part.Shape.ExtraParams = seed;
    part.Shape.RenderMaterialsOvrFromRawBin(overrides);
    root.writer_probe = new {
        id = part.UUID.ToString(), description = part.Description,
        extra = seed.Select(b => (int)b).ToArray(),
        gains = new[] { (double)0.1f, 1e-4, 1e-5, 1e16, 1e17, double.Epsilon, -0d,
                        double.MaxValue, double.PositiveInfinity, double.NegativeInfinity, double.NaN }
            .Select(g => new { bits = BitConverter.DoubleToUInt64Bits(g).ToString("X16"),
                               text = g.ToString(OpenSim.Framework.Culture.FormatProvider) }).ToArray(),
        bytes_used = part.LinksetData.BytesUsed, bytes_free = part.LinksetData.BytesFree,
        xml2 = SceneObjectSerializer.ToXml2Format(probe),
        original = SceneObjectSerializer.ToOriginalXmlFormat(probe)
    };

    JsonSerializerOptions options = new JsonSerializerOptions { WriteIndented = true };
    Console.Out.Write(JsonSerializer.Serialize(root, options));
    Console.Out.Write('\n');
}

// Pin8 CoalescedSceneObjectsSerializer and SceneObjectGroup.Extra{To,From}XmlString.
static void CaptureCoalesced(string dumpPath, string pin)
{
    var rows = JsonNode.Parse(File.ReadAllText(dumpPath))["groups"].AsArray();
    var linked = System.Xml.Linq.XElement.Parse(rows[1]["original"].GetValue<string>());
    var parts = linked.Descendants("SceneObjectPart").ToArray();
    void SetVector(System.Xml.Linq.XElement part, string name, params string[] values)
    {
        foreach (var (axis, value) in part.Element(name).Elements().Zip(values))
            axis.Value = value;
    }
    parts[0].Element("LocalId").Value = "73";
    SetVector(parts[0], "GroupPosition", "-12.25", "2.75", "41.5");
    SetVector(parts[0], "RotationOffset", "0", "0", "0.6", "0.8");
    parts[1].Element("ParentID").Value = "73";
    SetVector(parts[1], "OffsetPosition", "-3", "5", "9");
    SetVector(parts[1], "RotationOffset", "0.6", "0", "0", "0.8");
    SetVector(parts[1], "Scale", "1", "3", "8");
    string[] inputs = [linked.ToString(System.Xml.Linq.SaveOptions.DisableFormatting), rows[0]["original"].GetValue<string>()];
    var groups = inputs.Select(SceneObjectSerializer.FromOriginalXmlFormat).ToArray();
    var bundle = new CoalescedSceneObjects(UUID.Zero, groups);
    string xml = CoalescedSceneObjectsSerializer.ToXml(bundle);
    string ReadBack(string source)
    {
        if (!CoalescedSceneObjectsSerializer.TryFromXml(source, out var read))
            throw new InvalidOperationException("coalesced read failed");
        return CoalescedSceneObjectsSerializer.ToXml(read);
    }
    var probe = groups[1];
    string id = probe.UUID.ToString();
    string tag = $"<ExtraFromItemID>{id}</ExtraFromItemID>";
    string[] extras = ["", "<Other />", tag, $"around{tag}suffix", $"<ExtraFromItemID>{id}",
        "<ExtraFromItemID>bad</ExtraFromItemID>", $"<ExtraFromItemID>{id.Replace("-", "")}</ExtraFromItemID>",
        $"<ExtraFromItemID> {id} trailing</ExtraFromItemID>", $"<ExtraFromItemID>bad</ExtraFromItemID>{tag}"];
    var extra = extras.Select(input =>
    {
        probe.FromItemID = probe.UUID;
        probe.ExtraFromXmlString(input);
        return new { input, id = probe.FromItemID.ToString(), xml = probe.ExtraToXmlString() };
    }).ToArray();
    string[] documents = ["<Other />", "<CoalescedObject />", "<CoalescedObject",
        "<CoalescedObject /><Extra />", "<CoalescedObject xmlns='urn:fixture' />",
        "<CoalescedObject><Unknown><SceneObjectGroup /></Unknown></CoalescedObject>"];
    var reads = documents.Select(input =>
    {
        bool accepted = CoalescedSceneObjectsSerializer.TryFromXml(input, out var result);
        return new { input, count = accepted ? result.Count : (int?)null };
    }).ToArray();
    // Preserve a valid member after a component that FromOriginalXmlFormat cannot read.
    var changed = System.Xml.Linq.XElement.Parse(xml);
    changed.SetAttributeValue("x", "invalid");
    changed.Elements().First().SetAttributeValue("offsety", "99999");
    string badMember = SceneObjectSerializer.ToOriginalXmlFormat(groups[1])
        .Replace("<KeyframeMotion>", "<KeyframeMotion>!");
    changed.AddFirst(new System.Xml.Linq.XElement("SceneObjectGroup", System.Xml.Linq.XElement.Parse(badMember)));
    bool skipsBadMember = ReadBack(changed.ToString(System.Xml.Linq.SaveOptions.DisableFormatting)) == ReadBack(xml);
    const string noShape = "<CoalescedObject><SceneObjectGroup><RootPart><SceneObjectPart /></RootPart>"
        + "<OtherParts /></SceneObjectGroup></CoalescedObject>";
    if (!CoalescedSceneObjectsSerializer.TryFromXml(noShape, out var missingShape))
        throw new InvalidOperationException("shape-less read refused");
    string noShapeWriteError = null;
    try { CoalescedSceneObjectsSerializer.ToXml(missingShape); }
    catch (NullReferenceException error) { noShapeWriteError = error.GetType().Name; }
    // ModifySerializedObject's asset-byte path. Exercise both UTF-8 replacement
    // and SanitizeXml's namespace repair inside the first member's name.
    byte[] damaged = System.Text.Encoding.UTF8.GetBytes(xml.Replace("<Name>link-restore<", "<Name>xmlns:xmlns:broken!name<"));
    int marker = damaged.AsSpan().IndexOf("!name<"u8);
    if (marker < 0) throw new InvalidOperationException("missing damaged-name marker");
    damaged[marker] = 0xc3;
    string decoded = OpenSim.Framework.Serialization.External.ExternalRepresentationUtils.SanitizeXml(Utils.BytesToString(damaged));
    if (!CoalescedSceneObjectsSerializer.TryFromXml(decoded, out var repaired))
        throw new InvalidOperationException("asset byte path refused the coalesced groups");
    var repairedNames = repaired.Objects.Select(g => g.Name).ToArray();
    byte[] bytes = System.Text.Encoding.UTF8.GetBytes(xml);
    Console.Out.Write(JsonSerializer.Serialize(new {
        pin, inputs, xml, repairedNames, readBack = ReadBack(xml), reads, skipsBadMember, noShape, noShapeWriteError,
        single = CoalescedSceneObjectsSerializer.ToXml(new CoalescedSceneObjects(UUID.Zero, groups[0])),
        empty = CoalescedSceneObjectsSerializer.ToXml(new CoalescedSceneObjects(UUID.Zero)),
        readBytes = CoalescedSceneObjectsSerializer.TryFromXmlData(bytes, out _),
        readBytesWithNul = CoalescedSceneObjectsSerializer.TryFromXmlData([..bytes, 0], out _), extra
    }, new JsonSerializerOptions { WriteIndented = true }));
}

static void ReadXml(string dumpPath, string pin)
{
    JsonNode root = JsonNode.Parse(File.ReadAllText(dumpPath))
        ?? throw new InvalidOperationException("empty xml dump");
    string region = root["region"]?.GetValue<string>()
        ?? throw new InvalidOperationException("xml dump has no region");
    JsonArray groups = root["groups"]?.AsArray()
        ?? throw new InvalidOperationException("xml dump has no groups");
    ReadDump dump = new ReadDump
    {
        pin = pin,
        region = region,
        groups = new List<SerializeGroup>()
    };
    string firstId = null;
    string firstXml2 = null;
    string firstOriginal = null;
    foreach (JsonNode node in groups)
    {
        if (node is null)
            continue;
        string id = node["id"]?.GetValue<string>()
            ?? throw new InvalidOperationException("group has no id");
        string xml2 = node["xml2"]?.GetValue<string>()
            ?? throw new InvalidOperationException("group has no xml2");
        string original = node["original"]?.GetValue<string>()
            ?? throw new InvalidOperationException("group has no original");
        SceneObjectGroup read2 = SceneObjectSerializer.FromXml2Format(xml2)
            ?? throw new InvalidOperationException("xml2 read failed for " + id);
        SceneObjectGroup readOriginal = SceneObjectSerializer.FromOriginalXmlFormat(original)
            ?? throw new InvalidOperationException("original read failed for " + id);
        dump.groups.Add(new SerializeGroup
        {
            id = id,
            xml2 = SceneObjectSerializer.ToXml2Format(read2),
            original = SceneObjectSerializer.ToOriginalXmlFormat(readOriginal)
        });
        if (firstId is null)
        {
            firstId = id;
            firstXml2 = xml2;
            firstOriginal = original;
        }
    }
    if (firstId is null || firstXml2 is null || firstOriginal is null)
        throw new InvalidOperationException("xml dump has no groups");

    string dirty2 = InsertUnknown(firstXml2);
    string dirtyOriginal = InsertUnknown(firstOriginal);
    SceneObjectGroup unknown2 = SceneObjectSerializer.FromXml2Format(dirty2)
        ?? throw new InvalidOperationException("unknown xml2 read failed");
    SceneObjectGroup unknownOriginal = SceneObjectSerializer.FromOriginalXmlFormat(dirtyOriginal)
        ?? throw new InvalidOperationException("unknown original read failed");
    string unknownXml2 = SceneObjectSerializer.ToXml2Format(unknown2);
    string unknownOriginalXml = SceneObjectSerializer.ToOriginalXmlFormat(unknownOriginal);
    if (unknownXml2 != dump.groups[0].xml2 || unknownOriginalXml != dump.groups[0].original)
        throw new InvalidOperationException("unknown element changed the fields that were read");
    if (unknownXml2.Contains("NotAField") || unknownXml2.Contains("SculptData")
        || unknownOriginalXml.Contains("NotAField") || unknownOriginalXml.Contains("SculptData"))
        throw new InvalidOperationException("unknown element was kept");
    dump.unknown = new ReadUnknown
    {
        id = firstId,
        element = "NotAField",
        shape_element = "SculptData",
        xml2 = unknownXml2,
        original = unknownOriginalXml
    };

    JsonSerializerOptions options = new JsonSerializerOptions { WriteIndented = true };
    Console.Out.Write(JsonSerializer.Serialize(dump, options));
    Console.Out.Write('\n');
}

static void ProbeXml(string dumpPath, string pin)
{
    JsonNode root = JsonNode.Parse(File.ReadAllText(dumpPath))
        ?? throw new InvalidOperationException("empty probe dump");
    JsonArray cases = root["cases"]?.AsArray()
        ?? throw new InvalidOperationException("probe dump has no cases");
    JsonArray rows = new();
    foreach (JsonNode node in cases)
    {
        if (node is null)
            continue;
        JsonObject row = new()
        {
            ["name"] = node["name"]?.GetValue<string>() ?? "case",
            ["xml2_in"] = node["xml2"]?.DeepClone(),
            ["original_in"] = node["original"]?.DeepClone()
        };
        if (node["xml2_expect"] is JsonNode xml2Expect)
            row["xml2_expect"] = xml2Expect.DeepClone();
        if (node["original_expect"] is JsonNode originalExpect)
            row["original_expect"] = originalExpect.DeepClone();
        ProbeOne(row, node["xml2"], true);
        ProbeOne(row, node["original"], false);
        rows.Add(row);
    }
    JsonObject dump = new()
    {
        ["pin"] = pin,
        ["cases"] = rows
    };
    JsonSerializerOptions options = new JsonSerializerOptions { WriteIndented = true };
    Console.Out.Write(JsonSerializer.Serialize(dump, options));
    Console.Out.Write('\n');
}

static void ProbeOne(JsonObject row, JsonNode xmlNode, bool xml2)
{
    string field = xml2 ? "xml2" : "original";
    if (xmlNode is null)
    {
        row[field] = null;
        row[field + "_error"] = null;
        return;
    }
    string xml = xmlNode.GetValue<string>();
    try
    {
        SceneObjectGroup group = xml2
            ? SceneObjectSerializer.FromXml2Format(xml)
            : SceneObjectSerializer.FromOriginalXmlFormat(xml);
        if (group is null)
        {
            row[field] = null;
            row[field + "_error"] = "null";
            return;
        }
        row[field] = xml2
            ? SceneObjectSerializer.ToXml2Format(group)
            : SceneObjectSerializer.ToOriginalXmlFormat(group);
        row[field + "_error"] = null;
    }
    catch (Exception error)
    {
        row[field] = null;
        row[field + "_error"] = error.GetType().Name + ": " + error.Message;
    }
}

static string InsertUnknown(string xml)
{
    int at = xml.IndexOf("<SceneObjectPart", StringComparison.Ordinal);
    if (at < 0)
        throw new InvalidOperationException("no SceneObjectPart");
    int end = xml.IndexOf('>', at);
    if (end < 0)
        throw new InvalidOperationException("SceneObjectPart is not closed");
    string withPart = xml.Insert(end + 1, "<NotAField>skip</NotAField>");
    int shape = withPart.IndexOf("<Shape>", StringComparison.Ordinal);
    if (shape < 0)
        throw new InvalidOperationException("no Shape");
    return withPart.Insert(shape + "<Shape>".Length, "<SculptData>nope</SculptData>");
}

static void LoadMysql(string ado, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    Dictionary<string, RawPrim> prims = ReadPrimRawMysql(ado);
    Dictionary<string, RawShape> shapes = ReadShapeRawMysql(ado);
    List<SceneObjectGroup> groups;
    MySQLSimulationData store = new MySQLSimulationData();
    try
    {
        store.Initialise(ado);
        groups = store.LoadObjects(region);
    }
    finally
    {
        store.Dispose();
    }
    WriteDump(groups, prims, shapes, region, pin);
}

static void LoadPostgres(string ado, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    Dictionary<string, RawPrim> prims = ReadPrimRawPostgres(ado);
    Dictionary<string, RawShape> shapes = ReadShapeRawPostgres(ado);
    List<SceneObjectGroup> groups;
    PGSQLSimulationData store = new PGSQLSimulationData();
    try
    {
        store.Initialise(ado);
        groups = store.LoadObjects(region);
    }
    finally
    {
        store.Dispose();
    }
    WriteDump(groups, prims, shapes, region, pin);
}

static void WriteDump(
    List<SceneObjectGroup> groups,
    Dictionary<string, RawPrim> prims,
    Dictionary<string, RawShape> shapes,
    UUID region,
    string pin)
{
    Dump root = new Dump
    {
        pin = pin,
        region = region.ToString(),
        groups = new List<DumpGroup>()
    };
    foreach (SceneObjectGroup group in groups)
    {
        DumpGroup dumped = new DumpGroup
        {
            rez_parameter = group.RezStringParameter,
            parts = new List<DumpPart>()
        };
        foreach (SceneObjectPart part in group.Parts)
        {
            string id = part.UUID.ToString();
            prims.TryGetValue(id, out RawPrim raw);
            shapes.TryGetValue(id, out RawShape shapeRaw);
            dumped.parts.Add(DumpPart.From(part, raw, shapeRaw));
        }
        root.groups.Add(dumped);
    }

    JsonSerializerOptions options = new JsonSerializerOptions { WriteIndented = true };
    Console.Out.Write(JsonSerializer.Serialize(root, options));
    Console.Out.Write('\n');
}

static Dictionary<string, RawPrim> ReadPrimRaw(string path)
{
    Dictionary<string, RawPrim> rows = new Dictionary<string, RawPrim>();
    using SQLiteConnection db = new SQLiteConnection("Data Source=" + path + ";Version=3;");
    db.Open();
    using SQLiteCommand command = db.CreateCommand();
    command.CommandText = "SELECT UUID, DynAttrs, KeyframeMotion, Vehicle, PhysInertia, pseudocrc, sopanims, linksetdata FROM prims ORDER BY rowid";
    using SQLiteDataReader reader = command.ExecuteReader();
    while (reader.Read())
    {
        string uuid = reader.GetString(0);
        rows[uuid] = new RawPrim
        {
            DynAttrs = reader.IsDBNull(1) ? null : reader.GetString(1),
            Keyframe = reader.IsDBNull(2) ? null : (byte[])reader.GetValue(2),
            Vehicle = reader.IsDBNull(3) ? null : reader.GetString(3),
            Inertia = reader.IsDBNull(4) ? null : reader.GetString(4),
            PseudoCrc = reader.IsDBNull(5) ? 0 : reader.GetInt32(5),
            Animations = reader.IsDBNull(6) ? null : (byte[])reader.GetValue(6),
            Linkset = reader.IsDBNull(7) ? null : reader.GetString(7)
        };
    }
    return rows;
}

static Dictionary<string, RawShape> ReadShapeRaw(string path)
{
    Dictionary<string, RawShape> rows = new Dictionary<string, RawShape>();
    using SQLiteConnection db = new SQLiteConnection("Data Source=" + path + ";Version=3;");
    db.Open();
    using SQLiteCommand command = db.CreateCommand();
    command.CommandText = "SELECT UUID, Media, MatOvrd, Texture, ExtraParams FROM primshapes ORDER BY rowid";
    using SQLiteDataReader reader = command.ExecuteReader();
    while (reader.Read())
    {
        string uuid = reader.GetString(0);
        rows[uuid] = new RawShape
        {
            Media = reader.IsDBNull(1) ? null : reader.GetString(1),
            MatOvrd = reader.IsDBNull(2) ? null : (byte[])reader.GetValue(2),
            Texture = reader.IsDBNull(3) ? null : (byte[])reader.GetValue(3),
            Extra = reader.IsDBNull(4) ? null : (byte[])reader.GetValue(4)
        };
    }
    return rows;
}

static Dictionary<string, RawPrim> ReadPrimRawMysql(string ado)
{
    Dictionary<string, RawPrim> rows = new Dictionary<string, RawPrim>();
    using MySqlConnection db = new MySqlConnection(ado);
    db.Open();
    using MySqlCommand command = db.CreateCommand();
    command.CommandText = "SELECT UUID, DynAttrs, KeyframeMotion, Vehicle, PhysInertia, pseudocrc, sopanims, linksetdata FROM prims";
    using MySqlDataReader reader = command.ExecuteReader();
    while (reader.Read())
    {
        string uuid = CellText(reader, 0);
        rows[uuid] = new RawPrim
        {
            DynAttrs = reader.IsDBNull(1) ? null : reader.GetString(1),
            Keyframe = reader.IsDBNull(2) ? null : (byte[])reader.GetValue(2),
            Vehicle = reader.IsDBNull(3) ? null : reader.GetString(3),
            Inertia = reader.IsDBNull(4) ? null : reader.GetString(4),
            PseudoCrc = reader.IsDBNull(5) ? 0 : reader.GetInt32(5),
            Animations = reader.IsDBNull(6) ? null : (byte[])reader.GetValue(6),
            Linkset = reader.IsDBNull(7) ? null : reader.GetString(7)
        };
    }
    return rows;
}

static Dictionary<string, RawShape> ReadShapeRawMysql(string ado)
{
    Dictionary<string, RawShape> rows = new Dictionary<string, RawShape>();
    using MySqlConnection db = new MySqlConnection(ado);
    db.Open();
    using MySqlCommand command = db.CreateCommand();
    command.CommandText = "SELECT UUID, Media, MatOvrd, Texture, ExtraParams FROM primshapes";
    using MySqlDataReader reader = command.ExecuteReader();
    while (reader.Read())
    {
        string uuid = CellText(reader, 0);
        rows[uuid] = new RawShape
        {
            Media = reader.IsDBNull(1) ? null : reader.GetString(1),
            MatOvrd = reader.IsDBNull(2) ? null : (byte[])reader.GetValue(2),
            Texture = reader.IsDBNull(3) ? null : (byte[])reader.GetValue(3),
            Extra = reader.IsDBNull(4) ? null : (byte[])reader.GetValue(4)
        };
    }
    return rows;
}

static Dictionary<string, RawPrim> ReadPrimRawPostgres(string ado)
{
    Dictionary<string, RawPrim> rows = new Dictionary<string, RawPrim>();
    using NpgsqlConnection db = new NpgsqlConnection(ado);
    db.Open();
    using NpgsqlCommand command = db.CreateCommand();
    command.CommandText = "SELECT \"UUID\", \"DynAttrs\", \"Vehicle\", \"PhysInertia\", \"pseudocrc\", \"sopanims\", \"linksetdata\" FROM prims";
    using NpgsqlDataReader reader = command.ExecuteReader();
    while (reader.Read())
    {
        string uuid = CellText(reader, 0);
        rows[uuid] = new RawPrim
        {
            DynAttrs = reader.IsDBNull(1) ? null : reader.GetString(1),
            Keyframe = null,
            Vehicle = reader.IsDBNull(2) ? null : reader.GetString(2),
            Inertia = reader.IsDBNull(3) ? null : reader.GetString(3),
            PseudoCrc = reader.IsDBNull(4) ? 0 : reader.GetInt32(4),
            Animations = reader.IsDBNull(5) ? null : (byte[])reader.GetValue(5),
            Linkset = reader.IsDBNull(6) ? null : reader.GetString(6)
        };
    }
    return rows;
}

static Dictionary<string, RawShape> ReadShapeRawPostgres(string ado)
{
    Dictionary<string, RawShape> rows = new Dictionary<string, RawShape>();
    using NpgsqlConnection db = new NpgsqlConnection(ado);
    db.Open();
    using NpgsqlCommand command = db.CreateCommand();
    command.CommandText = "SELECT \"UUID\", \"Media\", \"MatOvrd\", \"Texture\", \"ExtraParams\" FROM primshapes";
    using NpgsqlDataReader reader = command.ExecuteReader();
    while (reader.Read())
    {
        string uuid = CellText(reader, 0);
        rows[uuid] = new RawShape
        {
            Media = reader.IsDBNull(1) ? null : reader.GetString(1),
            MatOvrd = reader.IsDBNull(2) ? null : (byte[])reader.GetValue(2),
            Texture = reader.IsDBNull(3) ? null : (byte[])reader.GetValue(3),
            Extra = reader.IsDBNull(4) ? null : (byte[])reader.GetValue(4)
        };
    }
    return rows;
}

static string CellText(DbDataReader reader, int index)
{
    object value = reader.GetValue(index);
    if (value is Guid guid)
        return guid.ToString();
    return value.ToString();
}

static void SeedSettings(string path)
{
    string full = Path.GetFullPath(path);
    Directory.CreateDirectory(Path.GetDirectoryName(full)!);
    if (File.Exists(full))
        File.Delete(full);
    string connection = "Data Source=" + full + ";Version=3;";
    SQLiteSimulationData store = new SQLiteSimulationData();
    try
    {
        store.Initialise(connection);
    }
    finally
    {
        store.Dispose();
    }

    using SQLiteConnection db = new SQLiteConnection(connection);
    db.Open();
    using SQLiteCommand command = db.CreateCommand();
    command.CommandText =
        "INSERT INTO regionsettings (" +
        "regionUUID, block_terraform, block_fly, allow_damage, restrict_pushing, " +
        "allow_land_resell, allow_land_join_divide, block_show_in_search, " +
        "agent_limit, object_bonus, maturity, disable_scripts, disable_collisions, " +
        "disable_physics, terrain_texture_1, terrain_texture_2, terrain_texture_3, " +
        "terrain_texture_4, elevation_1_nw, elevation_2_nw, elevation_1_ne, " +
        "elevation_2_ne, elevation_1_se, elevation_2_se, elevation_1_sw, " +
        "elevation_2_sw, water_height, terrain_raise_limit, terrain_lower_limit, " +
        "use_estate_sun, fixed_sun, sun_position, covenant, sandbox, " +
        "sunvectorx, sunvectory, sunvectorz, map_tile_ID, covenant_datetime, " +
        "TelehubObject, parcel_tile_ID, block_search, casino, cacheID, " +
        "TerrainPBR1, TerrainPBR2, TerrainPBR3, TerrainPBR4" +
        ") VALUES (" +
        "@region, 1, 1, 1, 1, " +
        "0, 0, 1, " +
        "15, 1.5, 21, 1, 1, " +
        "1, @zero, @tex2, @tex3, " +
        "@tex4, 11.5, 80.5, 13.5, " +
        "5000, 12.25, 90, -150, " +
        "70, 42.5, 250, -300, " +
        "0, 1, 1.25, @covenant, 1, " +
        "0.25, -0.5, 0.75, @map, 1700000000, " +
        "@telehub, @parcel, 1, 1, @cache, " +
        "@zero, @pbr2, @pbr3, @pbr4)";
    command.Parameters.AddWithValue("@region", Region);
    command.Parameters.AddWithValue("@zero", UUID.Zero.ToString());
    command.Parameters.AddWithValue("@tex2", "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa2");
    command.Parameters.AddWithValue("@tex3", "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa3");
    command.Parameters.AddWithValue("@tex4", "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa4");
    command.Parameters.AddWithValue("@pbr2", "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb2");
    command.Parameters.AddWithValue("@pbr3", "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb3");
    command.Parameters.AddWithValue("@pbr4", "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb4");
    command.Parameters.AddWithValue("@covenant", "c0c0c0c0-0000-4000-8000-0000000000c0");
    command.Parameters.AddWithValue("@map", "0a070a07-0000-4000-8000-0000000000a1");
    command.Parameters.AddWithValue("@telehub", "7e1e0000-0000-4000-8000-0000000000b1");
    command.Parameters.AddWithValue("@parcel", "0a0c0000-0000-4000-8000-0000000000c1");
    command.Parameters.AddWithValue("@cache", "5e77e5c0-0000-4000-8000-000000000056");
    command.ExecuteNonQuery();

    InsertSpawn(db, 0.5, 0.25, 3.0);
    InsertSpawn(db, -1.0, 0.125, 8.5);
}

static void InsertSpawn(SQLiteConnection db, double yaw, double pitch, double distance)
{
    using SQLiteCommand command = db.CreateCommand();
    command.CommandText = "INSERT INTO spawn_points (RegionID, Yaw, Pitch, Distance) VALUES (@region, @yaw, @pitch, @distance)";
    command.Parameters.AddWithValue("@region", Region);
    command.Parameters.AddWithValue("@yaw", yaw);
    command.Parameters.AddWithValue("@pitch", pitch);
    command.Parameters.AddWithValue("@distance", distance);
    command.ExecuteNonQuery();
}

// Isolate the missing-row observation from the committed fixture. Opening a
// fresh plugin twice proves the id came back from SQLite across a restart.
static bool MissingCachePersists(string source)
{
    string path = Path.Combine(AppContext.BaseDirectory, $"missing-settings-{Guid.NewGuid():N}.db");
    File.Copy(source, path);
    UUID region = UUID.Random();
    UUID Load()
    {
        var store = new SQLiteSimulationData();
        try
        {
            store.Initialise($"Data Source={path};Version=3;Pooling=False;");
            return store.LoadRegionSettings(region).CacheID;
        }
        finally
        {
            store.Dispose();
        }
    }
    try
    {
        UUID first = Load();
        return !first.IsZero() && first == Load();
    }
    finally
    {
        File.Delete(path);
    }
}

// Observe Scene's own all-zero PBR fallback at its Save boundary. Leave before
// the rest of scene startup, which would require a grid and region modules.
static string[] SceneSavedPbr(RegionSettings source)
{
    var settings = new RegionSettings {
        TerrainTexture1 = source.TerrainTexture1, TerrainTexture2 = source.TerrainTexture2,
        TerrainTexture3 = source.TerrainTexture3, TerrainTexture4 = source.TerrainTexture4
    };
    var service = DispatchProxy.Create<ISimulationDataService, TerrainProbeService>();
    ((TerrainProbeService)service).Settings = settings;
    settings.OnSave += _ => throw new TerrainSettingsSaved();
    try
    {
        _ = new Scene(new RegionInfo { RegionID = source.RegionUUID }, null, service, null, null, "");
    }
    catch (TerrainSettingsSaved)
    {
        return new[] { settings.TerrainPBR1, settings.TerrainPBR2,
                       settings.TerrainPBR3, settings.TerrainPBR4 }.Select(id => id.ToString()).ToArray();
    }
    throw new InvalidOperationException("Scene did not save the empty PBR set");
}

// Load the same SQL seed as the Rust test through Pin8's SQLite provider.
static void LoadParcels(string path, string seed, string region, string pin)
{
    string connection = "Data Source=" + Path.GetFullPath(path) + ";Version=3;";
    using (SQLiteConnection db = new(connection))
    {
        db.Open();
        using SQLiteCommand command = db.CreateCommand();
        command.CommandText = File.ReadAllText(seed);
        command.ExecuteNonQuery();
    }
    SQLiteSimulationData store = new();
    try
    {
        store.Initialise(connection);
        var parcels = store.LoadLandObjects(new UUID(region));
        var defaults = new LandData { GlobalID = UUID.Zero };
        List<string> environments = new() {
            "{}", "null", "unknown", "{\"env_version\":2.5}", "{\"env_version\":true}",
            "{\"env_version\":\"-1.6\"}", "{\"env_version\":2147483649}",
            """{"env_version":5,"day_cycle":{"frames":{"bad":7}}}""",
            """{"env_version":5,"day_cycle":{"tracks":[[],[],[],[],[7]]}}""",
            """{"env_version":5,"day_cycle":{"frames":{"sky":{"type":"sky","absorption_config":[{},7]}}}}""",
            """{"env_version":5,"day_cycle":{"frames":{"sky":{"type":"sky","mie_config":[{},7]}},"tracks":[[{}],0,[],[],[],[7]]}}""",
            """{"env_version":5,"day_cycle":{"frames":{"sky":{"type":"sky","rayleigh_config":[7]}}}}""",
            "<llsd><map><key>env_version</key><integer>5</integer><key>day_cycle</key><map><key>frames</key><map><key>sky</key><map><key>type</key><string>sky</string><key>glow</key><string/></map></map></map></map></llsd>",
            "<? llsd/notation ?>{'env_version':i5,'day_cycle':{'tracks':[[i7]]}}",
            "<? llsd/notation ?>{'env_version':i5,'day_cycle':{'frames':{'s':{'type':'sky','glow':'x'}}}}",
            "<llsd><map><key>env_version</key><integer>5</integer><key>day_cycle</key><map><key>frames</key><map><key>s</key><map><key>type</key><uri>sky</uri><key>glow</key><string>x</string></map></map></map></map></llsd>",
            "<llsd><map><key>env_version</key><integer>5</integer><key>day_cycle</key><map><key>frames</key><map><key>s</key><map><key>type</key><uri>sky</uri><key>glow</key><uri>x</uri></map></map></map></map></llsd>",
            "<llsd><map><key>env_version</key><integer>42</integer></map></llsd>"
        };
        void VectorProbe(string type, string key, object value, bool haze = false)
        {
            Dictionary<string, object> frame = new() { ["type"] = type };
            if (haze) frame["legacy_haze"] = new Dictionary<string, object> { [key] = value };
            else frame[key] = value;
            environments.Add(JsonSerializer.Serialize(new { env_version = 5, day_cycle = new { frames = new { probe = frame } } }));
        }
        foreach (string key in new[] { "glow", "cloud_color", "cloud_pos_density1", "cloud_pos_density2", "cloud_scroll_rate", "moon_rotation", "sun_rotation" })
            VectorProbe("sky", key, "x");
        foreach (string key in new[] { "ambient", "blue_density", "blue_horizon" })
            VectorProbe("sky", key, "bad", haze: true);
        foreach (string key in new[] { "normal_scale", "water_fog_color", "wave1_direction", "wave2_direction" })
            VectorProbe("water", key, "bad");
        foreach (string value in new[] { "<1,2,3>", "1,2,3 trailing", "", "1,2", "1,2,inf", "1,2,Infinity", "1,2,∞", "1,2,+NaN" })
            VectorProbe("sky", "glow", value);
        foreach (string value in new[] { "1,2", "prefix<1,2>tail", "1,2 extra" })
            VectorProbe("water", "wave1_direction", value);
        foreach (string value in new[] { "bad", "<1,2,3>", "1,2,3", "1,2,3,4", "<1,2,3,4>tail" })
            VectorProbe("sky", "sun_rotation", value);
        VectorProbe("sky", "moon_rotation", "1,2,3>");
        foreach (string value in new[] { "1,2, 3", "1,2,3\0", "1,2, ∞", "1,2,\u00a0∞", "1,2,\u00a03", "11,2," })
            VectorProbe("sky", "glow", value);
        foreach (string value in new[] { "11,2,", "12," })
            VectorProbe("sky", "cloud_scroll_rate", value);
        VectorProbe("sky", "glow", new[] { 1, 2 });
        Console.WriteLine(JsonSerializer.Serialize(new {
            pin, region, parcels = parcels.Select(ParcelFields), defaults = ParcelFields(defaults),
            environments = environments.Select(text => new {
                text, version = ViewerEnvironment.FromOSDString(text)?.version
            })
        }, new JsonSerializerOptions { WriteIndented = true }));
    }
    finally { store.Dispose(); }
}

static object ParcelFields(LandData p) => new
{
    id = p.GlobalID.ToString(), local_id = p.LocalID,
    bitmap = Convert.ToHexString(p.Bitmap).ToLowerInvariant(), name = p.Name,
    description = p.Description, owner = p.OwnerID.ToString(), group_owned = p.IsGroupOwned,
    area = p.Area, auction = p.AuctionID, category = (int)p.Category, claim_date = p.ClaimDate,
    claim_price = p.ClaimPrice, group = p.GroupID.ToString(), sale_price = p.SalePrice,
    status = (int)p.Status, flags = p.Flags, landing_type = p.LandingType,
    media_auto_scale = p.MediaAutoScale, media_id = p.MediaID.ToString(),
    media_url = p.MediaURL, music_url = p.MusicURL, pass_hours = p.PassHours,
    pass_price = p.PassPrice, snapshot = p.SnapshotID.ToString(), dwell = p.Dwell,
    media_type = p.MediaType, media_description = p.MediaDescription,
    media_size = new[] {p.MediaWidth, p.MediaHeight}, media_loop = p.MediaLoop,
    obscure_media = p.ObscureMedia, obscure_music = p.ObscureMusic, see_avs = p.SeeAVs,
    any_av_sounds = p.AnyAVSounds, group_av_sounds = p.GroupAVSounds,
    location = new[] {p.UserLocation.X, p.UserLocation.Y, p.UserLocation.Z},
    look_at = new[] {p.UserLookAt.X, p.UserLookAt.Y, p.UserLookAt.Z},
    auth_buyer = p.AuthBuyerID.ToString(), other_clean_time = p.OtherCleanTime,
    environment_version = p.EnvironmentVersion,
    access = p.ParcelAccessList.Select(e => new { agent = e.AgentID.ToString(), flags = (uint)e.Flags, expires = e.Expires })
};

static void LoadSettings(string path, string regionText, string pin)
{
    string full = Path.GetFullPath(path);
    UUID region = new UUID(regionText);
    (bool fixedColumn, double sunX, double sunY, double sunZ, double sunPosition) = ReadSunColumns(full, regionText);
    RegionSettings settings;
    SQLiteSimulationData store = new SQLiteSimulationData();
    try
    {
        store.Initialise("Data Source=" + full + ";Version=3;");
        settings = store.LoadRegionSettings(region);
    }
    finally
    {
        store.Dispose();
    }

    EstateSettings estate = new EstateSettings();
    List<SpawnPoint> points = settings.SpawnPoints();
    SettingsDump dump = new SettingsDump
    {
        pin = pin,
        region = region.ToString(),
        csharp_region_flags = RegionHandshakeFlags(settings, estate),
        water_height = (float)settings.WaterHeight,
        cache_id = settings.CacheID.ToString(),
        terrain_textures = new[]
        {
            settings.TerrainTexture1.ToString(),
            settings.TerrainTexture2.ToString(),
            settings.TerrainTexture3.ToString(),
            settings.TerrainTexture4.ToString()
        },
        terrain_pbr = new[]
        {
            settings.TerrainPBR1.ToString(),
            settings.TerrainPBR2.ToString(),
            settings.TerrainPBR3.ToString(),
            settings.TerrainPBR4.ToString()
        },
        terrain_start_heights = new[]
        {
            (float)settings.Elevation1SW,
            (float)settings.Elevation1NW,
            (float)settings.Elevation1SE,
            (float)settings.Elevation1NE
        },
        terrain_height_ranges = new[]
        {
            (float)settings.Elevation2SW,
            (float)settings.Elevation2NW,
            (float)settings.Elevation2SE,
            (float)settings.Elevation2NE
        },
        allow_damage = settings.AllowDamage,
        block_terraform = settings.BlockTerraform,
        block_fly = settings.BlockFly,
        restrict_pushing = settings.RestrictPushing,
        allow_land_resell = settings.AllowLandResell,
        allow_land_join_divide = settings.AllowLandJoinDivide,
        block_show_in_search = settings.BlockShowInSearch,
        sandbox = settings.Sandbox,
        casino = settings.Casino,
        god_block_search = settings.GodBlockSearch,
        disable_scripts = settings.DisableScripts,
        disable_collisions = settings.DisableCollisions,
        disable_physics = settings.DisablePhysics,
        fixed_sun = settings.FixedSun,
        fixed_sun_column = fixedColumn,
        sun_vector = new[] { settings.SunVector.X, settings.SunVector.Y, settings.SunVector.Z },
        sun_vector_column = new[] { sunX, sunY, sunZ },
        sun_position = settings.SunPosition,
        sun_position_column = sunPosition,
        agent_limit = settings.AgentLimit,
        object_bonus = settings.ObjectBonus,
        maturity = settings.Maturity,
        sim_access = Util.ConvertMaturityToAccessLevel((uint)settings.Maturity),
        access_by_maturity = new[] { 0, 1, 2, 3, -1 }.Select(m =>
            (int)Util.ConvertMaturityToAccessLevel((uint)m)).ToArray(),
        missing_cache_persists = MissingCachePersists(full),
        saved_pbr_from_empty = SceneSavedPbr(settings),
        terrain_raise_limit = settings.TerrainRaiseLimit,
        terrain_lower_limit = settings.TerrainLowerLimit,
        use_estate_sun = settings.UseEstateSun,
        covenant = settings.Covenant.ToString(),
        covenant_datetime = settings.CovenantChangedDateTime,
        map_tile_id = settings.TerrainImageID.ToString(),
        telehub_object = settings.TelehubObject.ToString(),
        parcel_tile_id = settings.ParcelImageID.ToString(),
        spawn_points = new SettingsSpawn[points.Count]
    };
    for (int index = 0; index < points.Count; index++)
    {
        dump.spawn_points[index] = new SettingsSpawn
        {
            yaw = points[index].Yaw,
            pitch = points[index].Pitch,
            distance = points[index].Distance
        };
    }

    JsonSerializerOptions options = new JsonSerializerOptions { WriteIndented = true };
    Console.Out.Write(JsonSerializer.Serialize(dump, options));
    Console.Out.Write('\n');
}

static (bool, double, double, double, double) ReadSunColumns(string path, string region)
{
    using SQLiteConnection db = new SQLiteConnection("Data Source=" + path + ";Version=3;");
    db.Open();
    using SQLiteCommand command = db.CreateCommand();
    command.CommandText = "SELECT fixed_sun, sunvectorx, sunvectory, sunvectorz, sun_position FROM regionsettings WHERE regionUUID = @region";
    command.Parameters.AddWithValue("@region", region);
    using SQLiteDataReader reader = command.ExecuteReader();
    if (!reader.Read())
        throw new InvalidOperationException("region settings row is missing");
    return (
        Convert.ToInt32(reader.GetValue(0), System.Globalization.CultureInfo.InvariantCulture) != 0,
        Convert.ToDouble(reader.GetValue(1), System.Globalization.CultureInfo.InvariantCulture),
        Convert.ToDouble(reader.GetValue(2), System.Globalization.CultureInfo.InvariantCulture),
        Convert.ToDouble(reader.GetValue(3), System.Globalization.CultureInfo.InvariantCulture),
        Convert.ToDouble(reader.GetValue(4), System.Globalization.CultureInfo.InvariantCulture)
    );
}

static uint RegionHandshakeFlags(RegionSettings region, EstateSettings estate)
{
    OpenMetaverse.RegionFlags flags = OpenMetaverse.RegionFlags.None;
    if (region.AllowDamage)
        flags |= OpenMetaverse.RegionFlags.AllowDamage;
    if (estate.AllowLandmark)
        flags |= OpenMetaverse.RegionFlags.AllowLandmark;
    if (estate.AllowSetHome)
        flags |= OpenMetaverse.RegionFlags.AllowSetHome;
    if (estate.ResetHomeOnTeleport)
        flags |= OpenMetaverse.RegionFlags.ResetHomeOnTeleport;
    if (region.FixedSun)
        flags |= OpenMetaverse.RegionFlags.SunFixed;
    if (!estate.TaxFree)
        flags |= OpenMetaverse.RegionFlags.AllowParcelAccessOverride;
    if (region.BlockTerraform)
        flags |= OpenMetaverse.RegionFlags.BlockTerraform;
    if (!region.AllowLandResell)
        flags |= OpenMetaverse.RegionFlags.BlockLandResell;
    if (region.Sandbox)
        flags |= OpenMetaverse.RegionFlags.Sandbox;
    if (region.Casino)
        flags |= OpenMetaverse.RegionFlags.SkipAgentAction;
    if (region.GodBlockSearch)
        flags |= OpenMetaverse.RegionFlags.SkipUpdateInterestList;
    if (region.DisableCollisions)
        flags |= OpenMetaverse.RegionFlags.SkipCollisions;
    if (region.DisableScripts)
        flags |= OpenMetaverse.RegionFlags.SkipScripts;
    if (region.DisablePhysics)
        flags |= OpenMetaverse.RegionFlags.SkipPhysics;
    if (estate.PublicAccess)
        flags |= OpenMetaverse.RegionFlags.ExternallyVisible;
    if (estate.BlockDwell)
        flags |= OpenMetaverse.RegionFlags.BlockDwell;
    if (region.BlockFly)
        flags |= OpenMetaverse.RegionFlags.NoFly;
    if (estate.AllowDirectTeleport)
        flags |= OpenMetaverse.RegionFlags.AllowDirectTeleport;
    if (estate.EstateSkipScripts)
        flags |= OpenMetaverse.RegionFlags.EstateSkipScripts;
    if (region.RestrictPushing)
        flags |= OpenMetaverse.RegionFlags.RestrictPushObject;
    if (estate.DenyAnonymous)
        flags |= OpenMetaverse.RegionFlags.DenyAnonymous;
    if (estate.DenyIdentified)
        flags |= OpenMetaverse.RegionFlags.DenyIdentified;
    if (estate.DenyTransacted)
        flags |= OpenMetaverse.RegionFlags.DenyTransacted;
    if (region.AllowLandJoinDivide)
        flags |= OpenMetaverse.RegionFlags.AllowParcelChanges;
    if (estate.AllowVoice)
        flags |= OpenMetaverse.RegionFlags.AllowVoice;
    if (region.BlockShowInSearch)
        flags |= OpenMetaverse.RegionFlags.BlockParcelSearch;
    if (estate.DenyMinors)
        flags |= OpenMetaverse.RegionFlags.DenyAgeUnverified;
    if (estate.AllowEnvironmentOverride)
        flags |= OpenMetaverse.RegionFlags.AllowEnvironmentOverride;
    return (uint)flags;
}

// The notation StoreOnRegion writes: ViewerEnvironment.ToOSD then
// SerializeLLSDNotationFull. The sample is loaded back through FromOSDString
// and written again, and that second write must be the same text.
static string SampleEnvironment()
{
    ViewerEnvironment env = new ViewerEnvironment();
    env.FromOSD(new OSDMap
    {
        ["day_cycle"] = new OSDMap
        {
            ["frames"] = new OSDMap(),
            ["name"] = "probé-day",
            ["tracks"] = new OSDArray
            {
                new OSDArray(),
                new OSDArray(),
                new OSDArray(),
                new OSDArray(),
                new OSDArray(),
            },
            ["type"] = "daycycle",
        },
        ["day_length"] = 14400,
        ["day_offset"] = 57600,
        ["flags"] = 1,
        ["env_version"] = 7,
        ["track_altitudes"] = new OSDArray { 1100f, 2200f, 3300f },
    });
    if (env.version != 7 || env.DayLength != 14400 || env.DayOffset != 57600 || env.Flags != 1)
        throw new InvalidOperationException("sample environment did not load");
    string text = ViewerEnvironment.ToOSDString(env);
    if (string.IsNullOrEmpty(text))
        throw new InvalidOperationException("sample environment did not serialize");
    ViewerEnvironment again = ViewerEnvironment.FromOSDString(text);
    if (again == null || again.version != 7 || again.DayLength != 14400 || again.Flags != 1)
        throw new InvalidOperationException("sample environment did not parse");
    if (ViewerEnvironment.ToOSDString(again) != text)
        throw new InvalidOperationException("sample environment is not stable");
    return text;
}

// One non-default region on a migrated MySQL or PostgreSQL store: settings,
// the sample environment, one parcel and one estate. Load is the observation.
static ISimulationDataStore OpenSimulation(string backend)
{
    return backend switch
    {
        "mysql" => new MySQLSimulationData(),
        "postgres" => new PGSQLSimulationData(),
        _ => throw new ArgumentException("backend must be mysql or postgres"),
    };
}

static void SeedEstate(string backend, string ado, UUID region)
{
    UUID estateOwner = new UUID("00000000-0000-0000-0000-000000000002");
    UUID manager = new UUID("00000000-0000-0000-0000-000000000021");
    if (backend == "mysql")
    {
        MySQLEstateStore estate = new MySQLEstateStore(ado);
        EstateSettings row = estate.LoadEstateSettings(region, true);
        row.EstateOwner = estateOwner;
        row.TaxFree = true;
        row.AllowEnvironmentOverride = true;
        row.EstateManagers = new[] { manager };
        estate.StoreEstateSettings(row);
        return;
    }
    if (backend == "postgres")
    {
        PGSQLEstateStore estate = new PGSQLEstateStore(ado);
        EstateSettings row = estate.LoadEstateSettings(region, true);
        row.EstateOwner = estateOwner;
        row.TaxFree = true;
        row.AllowEnvironmentOverride = true;
        row.EstateManagers = new[] { manager };
        estate.StoreEstateSettings(row);
        return;
    }
    throw new ArgumentException("backend must be mysql or postgres");
}

static (bool present, EstateSettings row) LoadEstate(string backend, string ado, UUID region)
{
    if (backend == "mysql")
    {
        MySQLEstateStore estate = new MySQLEstateStore(ado);
        EstateSettings row = estate.LoadEstateSettings(region, false);
        return (row != null && row.EstateID != 0, row);
    }
    if (backend == "postgres")
    {
        PGSQLEstateStore estate = new PGSQLEstateStore(ado);
        EstateSettings row = estate.LoadEstateSettings(region, false);
        return (row != null && row.EstateID != 0, row);
    }
    throw new ArgumentException("backend must be mysql or postgres");
}

static void ReopenSeed(string backend, string ado, string regionText)
{
    UUID region = new UUID(regionText);
    UUID parcel = new UUID("aaaaaaaa-0000-0000-0000-000000000001");
    UUID owner = new UUID("00000000-0000-0000-0000-000000000001");
    UUID group = new UUID("00000000-0000-0000-0000-000000000003");
    UUID buyer = new UUID("00000000-0000-0000-0000-000000000006");
    UUID media = new UUID("00000000-0000-0000-0000-000000000004");
    UUID snapshot = new UUID("00000000-0000-0000-0000-000000000005");
    UUID access = new UUID("00000000-0000-0000-0000-000000000011");
    ISimulationDataStore store = OpenSimulation(backend);
    try
    {
        store.Initialise(ado);
        RegionSettings settings = new RegionSettings
        {
            RegionUUID = region,
            WaterHeight = 42.5,
            AllowDamage = true,
            RestrictPushing = true,
            AllowLandResell = false,
            Sandbox = true,
            AgentLimit = 7,
            ObjectBonus = 1.5,
            Maturity = 13,
            CacheID = new UUID("5e77e5c0-0000-4000-8000-000000000056"),
            TerrainTexture1 = new UUID("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
            TerrainTexture2 = new UUID("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa2"),
            TerrainTexture3 = new UUID("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa3"),
            TerrainTexture4 = new UUID("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaa4"),
            TerrainPBR1 = new UUID("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb1"),
            TerrainPBR2 = new UUID("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb2"),
            TerrainPBR3 = new UUID("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb3"),
            TerrainPBR4 = new UUID("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbb4"),
        };
        settings.AddSpawnPoint(new SpawnPoint { Yaw = 0.5f, Pitch = 0.25f, Distance = 3f });
        store.StoreRegionSettings(settings);
        store.StoreRegionEnvironmentSettings(region, SampleEnvironment());
    }
    finally
    {
        store.Dispose();
    }
    if (backend == "mysql")
        SeedMysqlParcel(ado, region, parcel, owner, group, buyer, media, snapshot, access);
    else
        SeedPostgresParcel(ado, region, parcel, owner, group, buyer, media, snapshot, access);
    SeedEstate(backend, ado, region);
}

static void SeedMysqlParcel(string ado, UUID region, UUID parcel, UUID owner, UUID group, UUID buyer, UUID media, UUID snapshot, UUID access)
{
    using MySqlConnection db = new MySqlConnection(ado);
    db.Open();
    using MySqlCommand cmd = db.CreateCommand();
    cmd.CommandText = "DELETE FROM landaccesslist WHERE LandUUID = ?id";
    cmd.Parameters.AddWithValue("?id", parcel.ToString());
    cmd.ExecuteNonQuery();
    cmd.Parameters.Clear();
    cmd.CommandText = "DELETE FROM land WHERE UUID = ?id";
    cmd.Parameters.AddWithValue("?id", parcel.ToString());
    cmd.ExecuteNonQuery();
    cmd.Parameters.Clear();
    cmd.CommandText = "REPLACE INTO land (UUID, RegionUUID, LocalLandID, Bitmap, Name, Description, OwnerUUID, IsGroupOwned, Area, AuctionID, Category, ClaimDate, ClaimPrice, GroupUUID, SalePrice, LandStatus, LandFlags, LandingType, MediaAutoScale, MediaTextureUUID, MediaURL, MusicURL, PassHours, PassPrice, SnapshotUUID, UserLocationX, UserLocationY, UserLocationZ, UserLookAtX, UserLookAtY, UserLookAtZ, AuthbuyerID, OtherCleanTime, Dwell, MediaType, MediaDescription, MediaSize, MediaLoop, ObscureMusic, ObscureMedia, SeeAVs, AnyAVSounds, GroupAVSounds, environment) VALUES (?UUID, ?RegionUUID, ?LocalLandID, ?Bitmap, ?Name, ?Description, ?OwnerUUID, ?IsGroupOwned, ?Area, ?AuctionID, ?Category, ?ClaimDate, ?ClaimPrice, ?GroupUUID, ?SalePrice, ?LandStatus, ?LandFlags, ?LandingType, ?MediaAutoScale, ?MediaTextureUUID, ?MediaURL, ?MusicURL, ?PassHours, ?PassPrice, ?SnapshotUUID, ?UserLocationX, ?UserLocationY, ?UserLocationZ, ?UserLookAtX, ?UserLookAtY, ?UserLookAtZ, ?AuthbuyerID, ?OtherCleanTime, ?Dwell, ?MediaType, ?MediaDescription, ?MediaSize, ?MediaLoop, ?ObscureMusic, ?ObscureMedia, ?SeeAVs, ?AnyAVSounds, ?GroupAVSounds, ?environment)";
    cmd.Parameters.AddWithValue("?UUID", parcel.ToString());
    cmd.Parameters.AddWithValue("?RegionUUID", region.ToString());
    cmd.Parameters.AddWithValue("?LocalLandID", 91);
    cmd.Parameters.AddWithValue("?Bitmap", new byte[] { 0x82, 0x01 });
    cmd.Parameters.AddWithValue("?Name", "West");
    cmd.Parameters.AddWithValue("?Description", "First parcel");
    cmd.Parameters.AddWithValue("?OwnerUUID", owner.ToString());
    cmd.Parameters.AddWithValue("?IsGroupOwned", 0);
    cmd.Parameters.AddWithValue("?Area", 48);
    cmd.Parameters.AddWithValue("?AuctionID", 7);
    cmd.Parameters.AddWithValue("?Category", 3);
    cmd.Parameters.AddWithValue("?ClaimDate", 1700000000);
    cmd.Parameters.AddWithValue("?ClaimPrice", 21);
    cmd.Parameters.AddWithValue("?GroupUUID", group.ToString());
    cmd.Parameters.AddWithValue("?SalePrice", 41);
    cmd.Parameters.AddWithValue("?LandStatus", 1);
    cmd.Parameters.AddWithValue("?LandFlags", 2147516420u);
    cmd.Parameters.AddWithValue("?LandingType", 1);
    cmd.Parameters.AddWithValue("?MediaAutoScale", 1);
    cmd.Parameters.AddWithValue("?MediaTextureUUID", media.ToString());
    cmd.Parameters.AddWithValue("?MediaURL", "https://example.invalid/media");
    cmd.Parameters.AddWithValue("?MusicURL", "https://example.invalid/music");
    cmd.Parameters.AddWithValue("?PassHours", 1.5f);
    cmd.Parameters.AddWithValue("?PassPrice", 8);
    cmd.Parameters.AddWithValue("?SnapshotUUID", snapshot.ToString());
    cmd.Parameters.AddWithValue("?UserLocationX", 1.25f);
    cmd.Parameters.AddWithValue("?UserLocationY", 2.5f);
    cmd.Parameters.AddWithValue("?UserLocationZ", 3.75f);
    cmd.Parameters.AddWithValue("?UserLookAtX", -1f);
    cmd.Parameters.AddWithValue("?UserLookAtY", 0f);
    cmd.Parameters.AddWithValue("?UserLookAtZ", 1f);
    cmd.Parameters.AddWithValue("?AuthbuyerID", buyer.ToString());
    cmd.Parameters.AddWithValue("?OtherCleanTime", 12);
    cmd.Parameters.AddWithValue("?Dwell", 17);
    cmd.Parameters.AddWithValue("?MediaType", "video/test");
    cmd.Parameters.AddWithValue("?MediaDescription", "Screen");
    cmd.Parameters.AddWithValue("?MediaSize", "640,320");
    cmd.Parameters.AddWithValue("?MediaLoop", 1);
    cmd.Parameters.AddWithValue("?ObscureMusic", 1);
    cmd.Parameters.AddWithValue("?ObscureMedia", 0);
    cmd.Parameters.AddWithValue("?SeeAVs", 0);
    cmd.Parameters.AddWithValue("?AnyAVSounds", 1);
    cmd.Parameters.AddWithValue("?GroupAVSounds", 0);
    cmd.Parameters.AddWithValue("?environment", "<? llsd/notation ?>{\"env_version\":i7}");
    cmd.ExecuteNonQuery();
    cmd.Parameters.Clear();
    cmd.CommandText = "INSERT INTO landaccesslist (LandUUID, AccessUUID, Flags, Expires) VALUES (?LandUUID, ?AccessUUID, ?Flags, ?Expires)";
    cmd.Parameters.AddWithValue("?LandUUID", parcel.ToString());
    cmd.Parameters.AddWithValue("?AccessUUID", access.ToString());
    cmd.Parameters.AddWithValue("?Flags", 1);
    cmd.Parameters.AddWithValue("?Expires", 9);
    cmd.ExecuteNonQuery();
}

static void SeedPostgresParcel(string ado, UUID region, UUID parcel, UUID owner, UUID group, UUID buyer, UUID media, UUID snapshot, UUID access)
{
    using NpgsqlConnection db = new NpgsqlConnection(ado);
    db.Open();
    using NpgsqlCommand cmd = db.CreateCommand();
    cmd.CommandText = "DELETE FROM landaccesslist WHERE \"LandUUID\" = @id";
    cmd.Parameters.AddWithValue("id", parcel.Guid);
    cmd.ExecuteNonQuery();
    cmd.Parameters.Clear();
    cmd.CommandText = "DELETE FROM land WHERE \"UUID\" = @id";
    cmd.Parameters.AddWithValue("id", parcel.Guid);
    cmd.ExecuteNonQuery();
    cmd.Parameters.Clear();
    cmd.CommandText = "INSERT INTO land (\"UUID\",\"RegionUUID\",\"LocalLandID\",\"Bitmap\",\"Name\",\"Description\",\"OwnerUUID\",\"IsGroupOwned\",\"Area\",\"AuctionID\",\"Category\",\"ClaimDate\",\"ClaimPrice\",\"GroupUUID\",\"SalePrice\",\"LandStatus\",\"LandFlags\",\"LandingType\",\"MediaAutoScale\",\"MediaTextureUUID\",\"MediaURL\",\"MusicURL\",\"PassHours\",\"PassPrice\",\"SnapshotUUID\",\"UserLocationX\",\"UserLocationY\",\"UserLocationZ\",\"UserLookAtX\",\"UserLookAtY\",\"UserLookAtZ\",\"AuthbuyerID\",\"OtherCleanTime\",\"Dwell\",\"MediaType\",\"MediaDescription\",\"MediaSize\",\"MediaLoop\",\"ObscureMusic\",\"ObscureMedia\",\"SeeAVs\",\"AnyAVSounds\",\"GroupAVSounds\",\"environment\") VALUES (@UUID,@RegionUUID,@LocalLandID,@Bitmap,@Name,@Description,@OwnerUUID,@IsGroupOwned,@Area,@AuctionID,@Category,@ClaimDate,@ClaimPrice,@GroupUUID,@SalePrice,@LandStatus,@LandFlags,@LandingType,@MediaAutoScale,@MediaTextureUUID,@MediaURL,@MusicURL,@PassHours,@PassPrice,@SnapshotUUID,@UserLocationX,@UserLocationY,@UserLocationZ,@UserLookAtX,@UserLookAtY,@UserLookAtZ,@AuthbuyerID,@OtherCleanTime,@Dwell,@MediaType,@MediaDescription,@MediaSize,@MediaLoop,@ObscureMusic,@ObscureMedia,@SeeAVs,@AnyAVSounds,@GroupAVSounds,@environment)";
    cmd.Parameters.AddWithValue("UUID", parcel.Guid);
    cmd.Parameters.AddWithValue("RegionUUID", region.Guid);
    cmd.Parameters.AddWithValue("LocalLandID", 91);
    cmd.Parameters.AddWithValue("Bitmap", new byte[] { 0x82, 0x01 });
    cmd.Parameters.AddWithValue("Name", "West");
    cmd.Parameters.AddWithValue("Description", "First parcel");
    cmd.Parameters.AddWithValue("OwnerUUID", owner.Guid);
    cmd.Parameters.AddWithValue("IsGroupOwned", false);
    cmd.Parameters.AddWithValue("Area", 48);
    cmd.Parameters.AddWithValue("AuctionID", 7);
    cmd.Parameters.AddWithValue("Category", 3);
    cmd.Parameters.AddWithValue("ClaimDate", 1700000000);
    cmd.Parameters.AddWithValue("ClaimPrice", 21);
    cmd.Parameters.AddWithValue("GroupUUID", group.Guid);
    cmd.Parameters.AddWithValue("SalePrice", 41);
    cmd.Parameters.AddWithValue("LandStatus", 1);
    cmd.Parameters.AddWithValue("LandFlags", 2147516420L);
    cmd.Parameters.AddWithValue("LandingType", 1);
    cmd.Parameters.AddWithValue("MediaAutoScale", 1);
    cmd.Parameters.AddWithValue("MediaTextureUUID", media.Guid);
    cmd.Parameters.AddWithValue("MediaURL", "https://example.invalid/media");
    cmd.Parameters.AddWithValue("MusicURL", "https://example.invalid/music");
    cmd.Parameters.AddWithValue("PassHours", 1.5);
    cmd.Parameters.AddWithValue("PassPrice", 8);
    cmd.Parameters.AddWithValue("SnapshotUUID", snapshot.Guid);
    cmd.Parameters.AddWithValue("UserLocationX", 1.25);
    cmd.Parameters.AddWithValue("UserLocationY", 2.5);
    cmd.Parameters.AddWithValue("UserLocationZ", 3.75);
    cmd.Parameters.AddWithValue("UserLookAtX", -1.0);
    cmd.Parameters.AddWithValue("UserLookAtY", 0.0);
    cmd.Parameters.AddWithValue("UserLookAtZ", 1.0);
    cmd.Parameters.AddWithValue("AuthbuyerID", buyer.Guid);
    cmd.Parameters.AddWithValue("OtherCleanTime", 12);
    cmd.Parameters.AddWithValue("Dwell", 17);
    cmd.Parameters.AddWithValue("MediaType", "video/test");
    cmd.Parameters.AddWithValue("MediaDescription", "Screen");
    cmd.Parameters.AddWithValue("MediaSize", "640,320");
    cmd.Parameters.AddWithValue("MediaLoop", true);
    cmd.Parameters.AddWithValue("ObscureMusic", true);
    cmd.Parameters.AddWithValue("ObscureMedia", false);
    cmd.Parameters.AddWithValue("SeeAVs", (short)0);
    cmd.Parameters.AddWithValue("AnyAVSounds", (short)1);
    cmd.Parameters.AddWithValue("GroupAVSounds", (short)0);
    cmd.Parameters.AddWithValue("environment", "<? llsd/notation ?>{\"env_version\":i7}");
    cmd.ExecuteNonQuery();
    cmd.Parameters.Clear();
    cmd.CommandText = "INSERT INTO landaccesslist (\"LandUUID\",\"AccessUUID\",\"Flags\",\"Expires\") VALUES (@LandUUID,@AccessUUID,@Flags,@Expires)";
    cmd.Parameters.AddWithValue("LandUUID", parcel.Guid);
    cmd.Parameters.AddWithValue("AccessUUID", access.Guid);
    cmd.Parameters.AddWithValue("Flags", 1);
    cmd.Parameters.AddWithValue("Expires", 9);
    cmd.ExecuteNonQuery();
}

static void ReopenLoad(string backend, string ado, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    RegionSettings settings;
    string environment;
    List<LandData> parcels;
    ISimulationDataStore store = OpenSimulation(backend);
    try
    {
        store.Initialise(ado);
        settings = store.LoadRegionSettings(region);
        environment = store.LoadRegionEnvironmentSettings(region) ?? "";
        parcels = store.LoadLandObjects(region);
    }
    finally
    {
        store.Dispose();
    }
    (bool estatePresent, EstateSettings estate) = LoadEstate(backend, ado, region);
    JsonObject applied = AppliedEnvironment(environment);
    List<SpawnPoint> points = settings.SpawnPoints();
    JsonArray spawns = new();
    foreach (SpawnPoint point in points)
    {
        spawns.Add(new JsonObject
        {
            ["yaw"] = point.Yaw,
            ["pitch"] = point.Pitch,
            ["distance"] = point.Distance,
        });
    }
    JsonArray land = new();
    foreach (LandData parcel in parcels)
        land.Add(JsonSerializer.SerializeToNode(ParcelFields(parcel)));
    JsonObject dump = new()
    {
        ["pin"] = pin,
        ["region"] = region.ToString(),
        ["water_height"] = (float)settings.WaterHeight,
        ["allow_damage"] = settings.AllowDamage,
        ["restrict_pushing"] = settings.RestrictPushing,
        ["allow_land_resell"] = settings.AllowLandResell,
        ["sandbox"] = settings.Sandbox,
        ["agent_limit"] = settings.AgentLimit,
        ["object_bonus"] = settings.ObjectBonus,
        ["maturity"] = settings.Maturity,
        ["fixed_sun"] = settings.FixedSun,
        ["cache_id"] = settings.CacheID.ToString(),
        ["terrain_textures"] = new JsonArray
        {
            settings.TerrainTexture1.ToString(),
            settings.TerrainTexture2.ToString(),
            settings.TerrainTexture3.ToString(),
            settings.TerrainTexture4.ToString(),
        },
        ["terrain_pbr"] = new JsonArray
        {
            settings.TerrainPBR1.ToString(),
            settings.TerrainPBR2.ToString(),
            settings.TerrainPBR3.ToString(),
            settings.TerrainPBR4.ToString(),
        },
        ["spawn_points"] = spawns,
        ["environment"] = environment,
        ["environment_applied"] = applied,
        ["parcels"] = land,
        ["estate"] = estatePresent
            ? new JsonObject
            {
                ["present"] = true,
                ["owner"] = estate.EstateOwner.ToString(),
                ["managers"] = new JsonArray(estate.EstateManagers.Select(id => (JsonNode)JsonValue.Create(id.ToString())).ToArray()),
                ["tax_free"] = estate.TaxFree,
                ["allow_environment_override"] = estate.AllowEnvironmentOverride,
            }
            : new JsonObject { ["present"] = false },
    };
    Console.Out.Write(dump.ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
    Console.Out.Write('\n');
}

static JsonObject AppliedEnvironment(string text)
{
    JsonObject one = new()
    {
        ["applied"] = false,
        ["version"] = -1,
        ["windlight"] = false,
    };
    if (string.IsNullOrEmpty(text))
        return one;
    try
    {
        OSD body = OSDParser.Deserialize(text);
        ViewerEnvironment env = new();
        bool windlight = body is OSDArray;
        if (windlight)
            env.FromWLOSD(body);
        else
            env.FromOSD(body);
        one["applied"] = true;
        one["version"] = env.version;
        one["windlight"] = windlight;
        one["day_length"] = env.DayLength;
        one["day_offset"] = env.DayOffset;
        one["flags"] = env.Flags;
        one["altitudes"] = new JsonArray { env.Altitudes[0], env.Altitudes[1], env.Altitudes[2] };
    }
    catch (Exception error)
    {
        one["failure"] = error.GetType().Name;
    }
    return one;
}

// RegionLoaded's parse, without StoreOnRegion. An empty string is unset.
// A document that deserializes is applied. An array is the WindLight path.
// Anything else goes through FromOSD. A throw leaves version -1.
static void EnvironmentApply(string pin)
{
    (string name, string text)[] cases = new (string, string)[]
    {
        ("empty", ""),
        ("blank", " "),
        ("garbage", "not-a-document"),
        ("empty-map", "{}"),
        ("json-version", "{\"env_version\":7,\"day_length\":14400,\"day_offset\":57600,\"flags\":1,\"track_altitudes\":[3300,1100,2200]}"),
        ("json-real", "{\"env_version\":2.5,\"day_length\":2.5}"),
        ("json-string", "{\"env_version\":\"-1.6\",\"day_length\":\"100\"}"),
        ("json-bool", "{\"env_version\":true}"),
        ("json-missing", "{\"day_length\":100}"),
        ("notation", "<? llsd/notation ?>\n{'env_version':i3,'day_length':i100,'day_offset':i200,'flags':i4,'track_altitudes':[r9,r8,r7]}"),
        ("xml", "<llsd><map><key>env_version</key><integer>3</integer><key>day_length</key><integer>100</integer><key>track_altitudes</key><array><real>9</real><real>8</real><real>7</real></array></map></llsd>"),
        ("integer", "i7"),
        ("array", "[1,2]"),
        ("sample", SampleEnvironment()),
    };
    JsonArray list = new();
    foreach ((string name, string text) in cases)
    {
        JsonObject one = new()
        {
            ["name"] = name,
            ["text"] = text,
            ["applied"] = false,
            ["version"] = -1,
            ["windlight"] = false,
        };
        if (!string.IsNullOrEmpty(text))
        {
            try
            {
                OSD body = OSDParser.Deserialize(text);
                ViewerEnvironment env = new();
                bool windlight = body is OSDArray;
                if (windlight)
                    env.FromWLOSD(body);
                else
                    env.FromOSD(body);
                one["applied"] = true;
                one["version"] = env.version;
                one["windlight"] = windlight;
                one["day_length"] = env.DayLength;
                one["day_offset"] = env.DayOffset;
                one["flags"] = env.Flags;
                one["altitudes"] = new JsonArray { env.Altitudes[0], env.Altitudes[1], env.Altitudes[2] };
            }
            catch (Exception error)
            {
                one["failure"] = error.GetType().Name;
            }
        }
        list.Add(one);
    }
    JsonObject dump = new()
    {
        ["pin"] = pin,
        ["cases"] = list,
    };
    Console.Out.Write(dump.ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
    Console.Out.Write('\n');
}

// ---------------------------------------------------------------------------
// Q569b (P5.80b): the cell's own observations.
//
// The stored text and its round trip, the five tracks in the order
// `CompareTrackEntries` gives, `FindTrack` and `FindSkies` at four query
// altitudes and four day fractions, and the sun and moon direction and rotation
// at each. The third case labels every `FindSkies` row with the arm the pin's
// branch structure took, cross-checked against the result it recorded, the
// fourth case whose frames each carry four non-zero rotation components so the
// swept `Xrot` rows tell the two squared-length associations apart, and the
// fixture carries the ten `Slerp` vectors from the pin's own `Quaternion`.
// Every float is recorded as its raw bits: `FindSkies` 661-664 is float
// arithmetic and the row's "sign of a zero" clause turns on its last bit, so a
// decimal rendering would hide what is being checked.
// ---------------------------------------------------------------------------

static string CellBits(float value) =>
    BitConverter.ToUInt32(BitConverter.GetBytes(value), 0).ToString("x8");

static JsonNode CellVec3(Vector3 value) =>
    new JsonArray { CellBits(value.X), CellBits(value.Y), CellBits(value.Z) };

static JsonNode CellQuat(Quaternion value) =>
    new JsonArray { CellBits(value.X), CellBits(value.Y), CellBits(value.Z), CellBits(value.W) };

static JsonNode CellTrack(DayCycle.TrackEntry entry) => new JsonObject
{
    ["time"] = CellBits(entry.time),
    ["name"] = entry.frameName,
};

static JsonNode CellTrackList(List<DayCycle.TrackEntry> track)
{
    JsonArray list = new();
    if (track != null)
    {
        foreach (DayCycle.TrackEntry entry in track)
            list.Add(CellTrack(entry));
    }
    return list;
}

/// One of the two frames `FindSkies` answers with. The name is what the
/// dictionary key was and the rotation is what identifies it, because a row
/// that names the wrong frame must not pass.
static JsonNode CellSky(SkyData sky) =>
    sky == null
        ? null
        : new JsonObject { ["name"] = sky.Name, ["sun_rotation"] = CellQuat(sky.sun_rotation) };

/// One keyframe as `DayCycle.ToOSD` 327-336 writes it.
static OSDMap CellKeyframe(float time, string name) => new OSDMap
{
    ["key_keyframe"] = time,
    ["key_name"] = name,
};

/// One of the sample cell's three sky frames. Each has its own rotation and its
/// own `cloud_scale`, so a row that names the wrong frame cannot pass, and none
/// is the identity, so `Xrot` and `Slerp` both have work to do.
static OSDMap CellSkyFrame(string name, float[] sun, float[] moon, float scale)
{
    OSDArray sunRotation = new();
    foreach (float part in sun)
        sunRotation.Add(part);
    OSDArray moonRotation = new();
    foreach (float part in moon)
        moonRotation.Add(part);
    return new OSDMap
    {
        ["type"] = "sky",
        ["name"] = name,
        ["cloud_scale"] = scale,
        ["sun_rotation"] = sunRotation,
        ["moon_rotation"] = moonRotation,
    };
}

/// The sample cell, in the shape `ViewerEnvironment.FromOSD` reads. Three
/// things in it are out of order on purpose, because each order is the row's:
/// the sky-track keyframes (79's sort with `CompareTrackEntries`), the
/// altitudes (`SortAltitudes` 370-388 reorders them and swaps the three
/// sky-track lists beside each swap, so the slot a `FindTrack` answer comes
/// from is not the slot the document named it by), and the empty middle slot
/// (`FindTrack` 586-591 falls through it and keeps the last assignment).
static OSDMap CellSampleMap()
{
    OSDArray sky0 = new();
    sky0.Add(CellKeyframe(0.75f, "Dusk"));
    sky0.Add(CellKeyframe(0.25f, "Dawn"));
    sky0.Add(CellKeyframe(0.5f, "Noon"));

    OSDArray slot0 = new();
    slot0.Add(CellKeyframe(0.1f, "Dawn"));
    slot0.Add(CellKeyframe(0.9f, "Dusk"));

    OSDArray slot2 = new();
    slot2.Add(CellKeyframe(0.4f, "Noon"));

    OSDArray tracks = new();
    tracks.Add(new OSDArray { CellKeyframe(0f, "SampleWater") });
    tracks.Add(sky0);
    tracks.Add(slot0);
    tracks.Add(new OSDArray());
    tracks.Add(slot2);

    OSDMap frames = new();
    frames["Dawn"] = CellSkyFrame(
        "Dawn",
        new[] { 0f, -0.3826834f, 0f, 0.9238795f },
        new[] { 0f, 0.9238795f, 0f, 0.3826834f },
        0.42f);
    frames["Noon"] = CellSkyFrame("Noon", new[] { 0f, 0f, 0f, 1f }, new[] { 0.3826834f, 0f, 0f, 0.9238795f }, 1.25f);
    frames["Dusk"] = CellSkyFrame(
        "Dusk",
        new[] { 0f, 0f, 0.7071068f, 0.7071068f },
        new[] { 0f, 0.7071068f, 0f, -0.7071068f },
        2.5f);
    frames["SampleWater"] = new OSDMap { ["type"] = "water" };

    OSDMap dayCycle = new();
    dayCycle["frames"] = frames;
    dayCycle["name"] = "cell-sample";
    dayCycle["tracks"] = tracks;
    dayCycle["type"] = "daycycle";

    OSDMap map = new();
    map["day_cycle"] = dayCycle;
    map["day_length"] = 14400;
    map["day_offset"] = 57600;
    map["flags"] = 1;
    map["env_version"] = 7;
    map["track_altitudes"] = new OSDArray { 3300f, 1100f, 2200f };
    return map;
}

/// The third case: a cell whose tracks name frames the dictionary does not
/// hold, and whose slot-2 track spans exactly one day. The swept geometry rows
/// then reach the four `FindSkies` arms the other two cases never do: the
/// stand-in (the first frame absent, the second standing in, `ViewerEnvironment.cs`
/// 645-652), the second-absent, the equal-times (the wrap arm of a track whose
/// last keyframe is its first plus a day, 655-659) and the both-absent refusal
/// (647-648). The altitudes are the sorted defaults, so `SortAltitudes` 370-388
/// swaps no slot lists and the sweep's four query altitudes answer, in order,
/// `skyTrack0` (500), slot 0 (1500), slot 1 (2500) and slot 2 (5000):
///
/// * `skyTrack0` [(0.5, Alpha), (0.75, Ghost)] — every day fraction takes the
///   wrap arm, whose first (the last keyframe) names the missing frame and
///   whose second (the first plus a day) is held: stand-in at all four, the
///   `-0.0` row carrying the sign of a zero through a raw arm.
/// * slot 0 [(0.5, G1), (0.75, Alpha)] — the mirror: every row second-absent,
///   `-0.0` included.
/// * slot 1 [(0.1, G1), (0.2, Alpha), (0.9, Ghost2)] — 0.25 and 0.75 take the
///   else branch with the second absent; `-0.0` and 1.5 take the wrap with both
///   absent, the refusal.
/// * slot 2 [(0.5, Alpha), (0.9, Ghost2), (1.5, Beta)] — spans exactly one
///   day, so the wrap arm's secondFrac (0.5 + 1) equals its firstFrac (1.5) at
///   `-0.0`, 0.25 and 1.5: equal-times, the raw dayfrac unclamped; 0.75 takes
///   the else branch with the second absent.
///
/// Alpha and Beta carry the Dawn and Dusk rotations of the sample cell, so the
/// frames the rows name are the ones the first case already answers. No row of
/// this case blends: the blend arm stays with the first two cases, whose
/// recorded rows settle `Slerp`'s exactness pair by pair, and a case about the
/// missing-frame arms records the arms it is for. The water track is empty:
/// this case is about the sky arms.
static OSDMap CellMissingFramesMap()
{
    OSDArray sky0 = new();
    sky0.Add(CellKeyframe(0.5f, "Alpha"));
    sky0.Add(CellKeyframe(0.75f, "Ghost"));

    OSDArray slot0 = new();
    slot0.Add(CellKeyframe(0.5f, "G1"));
    slot0.Add(CellKeyframe(0.75f, "Alpha"));

    OSDArray slot1 = new();
    slot1.Add(CellKeyframe(0.1f, "G1"));
    slot1.Add(CellKeyframe(0.2f, "Alpha"));
    slot1.Add(CellKeyframe(0.9f, "Ghost2"));

    OSDArray slot2 = new();
    slot2.Add(CellKeyframe(0.5f, "Alpha"));
    slot2.Add(CellKeyframe(0.9f, "Ghost2"));
    slot2.Add(CellKeyframe(1.5f, "Beta"));

    OSDArray tracks = new();
    tracks.Add(new OSDArray());
    tracks.Add(sky0);
    tracks.Add(slot0);
    tracks.Add(slot1);
    tracks.Add(slot2);

    OSDMap frames = new();
    frames["Alpha"] = CellSkyFrame(
        "Alpha",
        new[] { 0f, -0.3826834f, 0f, 0.9238795f },
        new[] { 0f, 0.9238795f, 0f, 0.3826834f },
        0.5f);
    frames["Beta"] = CellSkyFrame(
        "Beta",
        new[] { 0f, 0f, 0.7071068f, 0.7071068f },
        new[] { 0f, 0.7071068f, 0f, -0.7071068f },
        2.5f);

    OSDMap dayCycle = new();
    dayCycle["frames"] = frames;
    dayCycle["name"] = "cell-missing-frames";
    dayCycle["tracks"] = tracks;
    dayCycle["type"] = "daycycle";

    OSDMap map = new();
    map["day_cycle"] = dayCycle;
    map["day_length"] = 14400;
    map["day_offset"] = 57600;
    map["flags"] = 0;
    map["env_version"] = 9;
    map["track_altitudes"] = new OSDArray { 1000f, 2000f, 3000f };
    return map;
}

/// The fourth case: a cell whose structure, altitudes and empty middle slot are
/// the sample cell's, and whose only difference is that every sky frame carries
/// four non-zero rotation components. That is what the swept geometry rows need.
///
/// Every frame the other cases holds makes the two associations coincide, and
/// not for the reason a first reading suggests: it is `Z == 0`, or `X == Y == 0`,
/// that settles it, because adding an exact zero does not round. With `Z == 0`
/// the two sums are `(x*x + y*y) + w*w` and `(x*x + y*y) + (0 + w*w)`, one
/// expression; with `X == Y == 0` they are `(0 + z*z) + w*w` and `0 + (z*z +
/// w*w)`, also one. A zero in X alone does **not** settle it — `((0 + y*y) +
/// z*z) + w*w` and `(0 + y*y) + (z*z + w*w)` are different groupings of three
/// inexact squares — and no frame the other cases holds is that shape. The 1.2.9
/// assembly the pin loads takes its `Sse41` path on any x86-64 host, where
/// `Sse41.DotProduct(v, v, 0xFF)` is a DPPS over all four lanes and sums them
/// `(x*x + y*y) + (z*z + w*w)`.
///
/// `GenA`'s sun rotation is the worked example: bits
/// `(3f2bc682, 3ef1a21e, 3eadcdce, bec477e0)`, whose `Xrot` the pin answers
/// `(3e8e0bb8, 3ecc0e9b, 3f5fca3a)` and a left-to-right squared-length sum
/// answers `(3e8e0bb0, 3ecc0e98, 3f5fca38)`. It is reachable unblended, which
/// is what makes the row decisive rather than probable: `skyTrack0` holds one
/// keyframe, so `FindSkies` 602-607 takes its `track.Count == 1` arm and answers
/// `sky2 = null`, and `getPositions` 683-690 then puts the frame's **raw**
/// rotation through `Xrot` 168 at all four day fractions. Altitude 500 is below
/// the first sorted altitude and takes `skyTrack0` at 575-576.
///
/// The other two slots blend `GenB` with `GenC`, so the blended rows carry a
/// four-component rotation into `Xrot` as well, and `GenA`'s moon rotation is
/// generic too because the same rows put `moondir` through it. The remaining
/// frames use decimal literals with four non-zero components: their squares are
/// inexact, so the associations are not forced to coincide, but only `GenA`'s
/// sun is *known* to differ and only that row is relied on.
static OSDMap CellGenericMap()
{
    OSDArray sky0 = new();
    sky0.Add(CellKeyframe(0.25f, "GenA"));

    OSDArray slot0 = new();
    slot0.Add(CellKeyframe(0.1f, "GenB"));
    slot0.Add(CellKeyframe(0.9f, "GenC"));

    OSDArray slot2 = new();
    slot2.Add(CellKeyframe(0.4f, "GenC"));

    OSDArray tracks = new();
    tracks.Add(new OSDArray { CellKeyframe(0f, "GenWater") });
    tracks.Add(sky0);
    tracks.Add(slot0);
    tracks.Add(new OSDArray());
    tracks.Add(slot2);

    OSDMap frames = new();
    frames["GenA"] = CellSkyFrame(
        "GenA",
        CellRotFrom([0x3f2bc682u, 0x3ef1a21eu, 0x3eadcdceu, 0xbec477e0u]),
        new[] { 0.1234567f, -0.7654321f, 0.2345678f, -0.9123456f },
        0.42f);
    frames["GenB"] = CellSkyFrame(
        "GenB",
        new[] { -0.5123456f, 0.3456789f, -0.7891234f, 0.1567891f },
        new[] { 0.6543219f, -0.1234568f, 0.9876543f, -0.2345679f },
        1.25f);
    frames["GenC"] = CellSkyFrame(
        "GenC",
        new[] { -0.3456782f, -0.5678913f, 0.7912345f, 0.1357924f },
        new[] { 0.2468135f, 0.4713579f, -0.1597531f, -0.6842135f },
        2.5f);
    frames["GenWater"] = new OSDMap { ["type"] = "water" };

    OSDMap dayCycle = new();
    dayCycle["frames"] = frames;
    dayCycle["name"] = "cell-generic";
    dayCycle["tracks"] = tracks;
    dayCycle["type"] = "daycycle";

    OSDMap map = new();
    map["day_cycle"] = dayCycle;
    map["day_length"] = 14400;
    map["day_offset"] = 57600;
    map["flags"] = 1;
    map["env_version"] = 7;
    map["track_altitudes"] = new OSDArray { 3300f, 1100f, 2200f };
    return map;
}

/// A cell `FromOSD` accepts and no serializer can write: `tracks[0]` names a
/// frame `frames` does not hold, so `DayCycle.ToWLOSD` 129-137 assigns no
/// slot 3 and `ViewerEnvironment.ToWLOSD` 125 leaves the `null` its array
/// initializer put there. The row records that refusal — the array's slot 3
/// and what each serializer does with it — so the port's `MissingWaterFrame`
/// refusal answers a recording rather than a scratch probe.
static OSDMap CellOrphanWaterMap()
{
    OSDArray water = new();
    water.Add(CellKeyframe(0.0f, "WLWater"));

    OSDArray tracks = new();
    tracks.Add(water);
    for (int i = 1; i < 5; i++)
        tracks.Add(new OSDArray());

    OSDMap dayCycle = new();
    dayCycle["frames"] = new OSDMap();
    dayCycle["name"] = "cell-orphan-water";
    dayCycle["tracks"] = tracks;
    dayCycle["type"] = "daycycle";

    OSDMap map = new();
    map["day_cycle"] = dayCycle;
    map["day_length"] = 14400;
    map["day_offset"] = 57600;
    map["flags"] = 0;
    map["env_version"] = 9;
    map["track_altitudes"] = new OSDArray { 1000f, 2000f, 3000f };
    return map;
}

/// One serializer run over an array: its text, or the exception that took its
/// place. The orphan-water row's refusal is an exception, so the type and the
/// message's first line are part of the record.
static string CellSerializerAttempt(Func<string> body)
{
    try
    {
        return body();
    }
    catch (Exception e)
    {
        return "threw " + e.GetType().Name + ": " + e.Message.Split('\n')[0];
    }
}

/// The arm `FindSkies` took, derived from the same inputs and the same branch
/// structure at `ViewerEnvironment.cs` 602-664 the pin runs, and cross-checked
/// against the call's recorded result by [`CellCrossCheckArm`]: a label that
/// disagrees with the answer the pin gave throws here, so the fixture cannot
/// carry a mislabelled row. The labels are recording metadata for the test's
/// coverage assertions; every expected value in the row is the pin's own answer.
static (string arm, string first, string second) CellFindSkiesArm(
    DayCycle cycle,
    List<DayCycle.TrackEntry> track,
    float dayfrac,
    string outcome,
    SkyData sky1,
    SkyData sky2)
{
    if (track == null || track.Count == 0)
    {
        // 602 reads `track.Count` and then `track[0]` with no guard, so a null
        // track throws NullReferenceException on the property read and an empty
        // one throws ArgumentOutOfRangeException on the index.
        if (outcome.StartsWith("threw:"))
            return ("threw", "", "");
        throw new InvalidOperationException("a null or empty track recorded no throw");
    }
    if (track.Count == 1 || track[0].time < 0)
    {
        // 602-607: the static-day-cycle arm, one frame, found or refused.
        string name = track[0].frameName;
        bool found = cycle.skyframes.TryGetValue(name, out SkyData hit) && hit != null;
        string staticArm = found ? "static" : "static_absent";
        CellCrossCheckArm(staticArm, outcome, sky1, sky2, name, null);
        return (staticArm, name, "");
    }
    int i = 0;
    while (i < track.Count)
    {
        if (track[i].time > dayfrac)
            break;
        ++i;
    }
    float firstFrac;
    float secondFrac;
    string first;
    string second;
    int ntracks = track.Count;
    if (i == 0 || i == ntracks)
    {
        --ntracks;
        firstFrac = track[ntracks].time;
        first = track[ntracks].frameName;
        secondFrac = track[0].time + 1f;
        second = track[0].frameName;
    }
    else
    {
        secondFrac = track[i].time;
        second = track[i].frameName;
        --i;
        firstFrac = track[i].time;
        first = track[i].frameName;
    }
    // 640-643: a frame the dictionary does not name takes its time to -1.
    if (!cycle.skyframes.TryGetValue(first, out SkyData f1) || f1 == null)
        firstFrac = -1;
    if (!cycle.skyframes.TryGetValue(second, out SkyData f2) || f2 == null)
        secondFrac = -1;
    string arm;
    if (firstFrac < 0)
        arm = secondFrac < 0 ? "both_absent" : "stand_in";
    else if (secondFrac < 0)
        arm = "second_absent";
    else if (secondFrac == firstFrac)
        arm = "equal_times";
    else
        arm = "blend";
    CellCrossCheckArm(arm, outcome, sky1, sky2, first, second);
    return (arm, first, second);
}

/// The label against the pin's recorded answer: the refusal labels are the two
/// `return false` sites and the throws, and every other label fixes which frames
/// the `out` parameters hold — the stand-in's `sky1` is the second frame, the
/// other raw arms answer the first alone, and only the blend answers two.
static void CellCrossCheckArm(
    string arm,
    string outcome,
    SkyData sky1,
    SkyData sky2,
    string first,
    string second)
{
    if (arm is "both_absent" or "static_absent")
    {
        if (outcome != "false")
            throw new InvalidOperationException($"the {arm} arm recorded {outcome}");
        return;
    }
    if (!outcome.Equals("true"))
        throw new InvalidOperationException($"the {arm} arm recorded {outcome}");
    switch (arm)
    {
        case "stand_in":
            if (sky2 != null || sky1 == null || sky1.Name != second)
                throw new InvalidOperationException(
                    "stand_in recorded frames that are not the second standing in");
            break;
        case "second_absent":
        case "equal_times":
            if (sky2 != null || sky1 == null || sky1.Name != first)
                throw new InvalidOperationException(
                    $"{arm} recorded frames that are not the first alone");
            break;
        case "static":
            if (sky2 != null || sky1 == null || sky1.Name != first)
                throw new InvalidOperationException("static recorded frames that are not the one");
            break;
        case "blend":
            if (sky2 == null || sky1 == null || sky1.Name != first || sky2.Name != second)
                throw new InvalidOperationException(
                    "blend recorded frames that are not the bracketing pair");
            break;
        default:
            throw new InvalidOperationException($"unknown arm {arm}");
    }
}

static float CellFloatBits(uint bits) => BitConverter.Int32BitsToSingle((int)bits);

static Quaternion CellQuatFrom(uint[] bits) => new(
    CellFloatBits(bits[0]),
    CellFloatBits(bits[1]),
    CellFloatBits(bits[2]),
    CellFloatBits(bits[3]));

/// One rotation as the `float[]` [`CellSkyFrame`] takes, written from the pin's
/// bits so no float literal is transcribed. A component chosen for its bits
/// rather than its decimal form is the only way a row can carry a quaternion
/// whose four squares the two possible summation orders do not associate to.
static float[] CellRotFrom(uint[] bits)
{
    float[] value = new float[bits.Length];
    for (int index = 0; index < bits.Length; index++)
        value[index] = CellFloatBits(bits[index]);
    return value;
}

/// The ten `Slerp` vectors the Rust test `the_recorded_slerp_vectors_come_out_
/// bit_for_bit` compares against the fixture, recorded from the pin's own
/// `Quaternion.Slerp` — the call `ViewerEnvironment.cs` 692, 695, 717, 739, 760,
/// 782 and 806 make — against the OpenMetaverse.Types 1.2.9 the framework
/// references. The operands and `t` are the design's, in the pin's bits; the
/// answer is the recording, so the test reads its expected values from the
/// fixture instead of from a scratch probe's log.
///
/// All ten come out bit for bit now. The ninth used to be the one row a
/// 9000-pair survey did not reproduce, 512 ulps off in `Z`; that residual was
/// the port running its `sin` in f64 and rounding down, where the pin's
/// `MathF.Sin` is the f32 libm call Rust's `f32::sin` makes. Measured over
/// 160,015 arguments the two routes differ on 1,883 and `MathF.Sin` matches
/// `f32::sin` on every one, and over 30,000 random unit-quaternion pairs the
/// f32 route reproduces the pin on every vector in both the `t` in `[0, 1]` and
/// the `t` in `[-1, 2]` ranges where the f64 route reproduced 28,915 and
/// 29,138. The row stays, relabelled: it is the pair that showed the route was
/// wrong, and a port that puts the f64 `sin` back fails on it.
///
/// The tenth is the pin's third arm, which no finite operand reaches. After the
/// sign flip the dot is never below zero, so `num + 1f > 0.05f` holds for every
/// finite dot and only a NaN dot falls to the `else`; a NaN component in either
/// frame does that, and LLSD binary or XML carries one. That arm never reads
/// `to`, so the row puts the NaN in `to` and leaves `from` finite: the answer is
/// then a function of `from` and `t` alone, and the port that enters its slerp
/// arm and answers `acos(NaN)` — four NaNs — fails on it.
static JsonArray CellSlerpRows()
{
    (string Label, uint[] From, uint[] To, uint T)[] vectors =
    {
        (
            "quarter turn about Z, dot 0.7071",
            [0x0000_0000u, 0x0000_0000u, 0x0000_0000u, 0x3f80_0000u],
            [0x0000_0000u, 0x0000_0000u, 0x3f35_04f3u, 0x3f35_04f3u],
            0x3e80_0000u
        ),
        (
            "half turn about Z, dot 0",
            [0x0000_0000u, 0x0000_0000u, 0x0000_0000u, 0x3f80_0000u],
            [0x0000_0000u, 0x0000_0000u, 0x3f80_0000u, 0xb33b_bd2eu],
            0x3f00_0000u
        ),
        (
            "the antipode, dot -1",
            [0x0000_0000u, 0x0000_0000u, 0x0000_0000u, 0x3f80_0000u],
            [0x8000_0000u, 0x8000_0000u, 0x8000_0000u, 0xbf80_0000u],
            0x3f00_0000u
        ),
        (
            "18 degrees apart, dot above 0.95, the lerp arm",
            [0x0000_0000u, 0x0000_0000u, 0x0000_0000u, 0x3f80_0000u],
            [0x0000_0000u, 0x0000_0000u, 0x3e9e_377au, 0x3f73_7871u],
            0x3f00_0000u
        ),
        (
            "18.5 degrees apart, dot below 0.95, the blend",
            [0x0000_0000u, 0x0000_0000u, 0x0000_0000u, 0x3f80_0000u],
            [0x0000_0000u, 0x0000_0000u, 0x3ea2_75c2u, 0x3f72_c557u],
            0x3f00_0000u
        ),
        (
            "a negative t, no early out",
            [0x0000_0000u, 0x0000_0000u, 0x0000_0000u, 0x3f80_0000u],
            [0x0000_0000u, 0x0000_0000u, 0x3f35_04f3u, 0x3f35_04f3u],
            0xbe80_0000u
        ),
        (
            "a t past 1, no clamp",
            [0x0000_0000u, 0x0000_0000u, 0x0000_0000u, 0x3f80_0000u],
            [0x0000_0000u, 0x0000_0000u, 0x3f35_04f3u, 0x3f35_04f3u],
            0x3fc0_0000u
        ),
        (
            "two arbitrary rotations",
            [0x3e99_999au, 0xbe4c_cccdu, 0x3f66_6666u, 0x3e19_999au],
            [0xbf33_3333u, 0x3ecc_cccdu, 0x3d4c_cccdu, 0xbf19_999au],
            0x3ebd_70a4u
        ),
        (
            "the cancellation row the f64 sin route left 512 ulps off",
            [0xbf2a_78a3u, 0x3f39_97b2u, 0x3de3_9cddu, 0x3e0b_cc2fu],
            [0xbf23_c54fu, 0x3ec4_6e19u, 0x3ef4_ee96u, 0x3eed_3e28u],
            0xbe88_6a73u
        ),
        (
            // The third arm. The NaN is the quiet NaN the runtime answers,
            // written as its bits so the recorded operand does not depend on a
            // host's payload; the arm's answer never reads `to`, so the payload
            // cannot reach it.
            "a NaN dot, the third arm: `to` carries one and `from` does not",
            [0x3f2a_78a3u, 0x3f39_97b2u, 0x3de3_9cddu, 0x3e0b_cc2fu],
            [0x7fc0_0000u, 0x3ec4_6e19u, 0x3ef4_ee96u, 0x3eed_3e28u],
            0x3e80_0000u
        ),
    };
    JsonArray rows = new();
    foreach ((string label, uint[] from, uint[] to, uint t) in vectors)
    {
        Quaternion answer = Quaternion.Slerp(CellQuatFrom(from), CellQuatFrom(to), CellFloatBits(t));
        JsonArray fromNode = new();
        foreach (uint part in from)
            fromNode.Add(part.ToString("x8"));
        JsonArray toNode = new();
        foreach (uint part in to)
            toNode.Add(part.ToString("x8"));
        rows.Add(new JsonObject
        {
            ["label"] = label,
            ["from"] = fromNode,
            ["to"] = toNode,
            ["t"] = t.ToString("x8"),
            ["want"] = new JsonArray
            {
                CellBits(answer.X),
                CellBits(answer.Y),
                CellBits(answer.Z),
                CellBits(answer.W),
            },
        });
    }
    return rows;
}

static JsonObject CellObservations(ViewerEnvironment env, bool labelArms)
{
    string text = ViewerEnvironment.ToOSDString(env);
    if (string.IsNullOrEmpty(text))
        throw new InvalidOperationException("the cell did not serialize");
    ViewerEnvironment again = ViewerEnvironment.FromOSDString(text);
    if (again == null)
        throw new InvalidOperationException("the cell did not parse back");
    string twice = ViewerEnvironment.ToOSDString(again);

    JsonObject dump = new()
    {
        ["text"] = text,
        ["round_trip_text"] = twice,
        ["stable"] = twice == text,
        ["version"] = env.version,
        ["day_length"] = env.DayLength,
        ["day_offset"] = env.DayOffset,
        ["flags"] = env.Flags,
        ["altitudes"] = new JsonArray
        {
            CellBits(env.Altitudes[0]),
            CellBits(env.Altitudes[1]),
            CellBits(env.Altitudes[2]),
        },
    };

    // The five tracks as `ToOSD` 323-369 writes them: water, skyTrack0, then
    // the three altitude slots. This is the shape and the order the Rust
    // `to_osd` has to reproduce, and the times are the clamped ones, because
    // 330-333, 343-346 and 360-363 each write `0f` for a negative keyframe.
    OSDMap body = (OSDMap)env.ToOSD();
    OSDMap cycle = (OSDMap)body["day_cycle"];
    dump["cycle_name"] = cycle["name"].AsString();
    JsonArray frameNames = new();
    foreach (KeyValuePair<string, OSD> kvp in (OSDMap)cycle["frames"])
        frameNames.Add(kvp.Key);
    dump["frames"] = frameNames;
    JsonArray trackList = new();
    foreach (OSD entry in (OSDArray)cycle["tracks"])
    {
        JsonArray one = new();
        foreach (OSD item in (OSDArray)entry)
        {
            OSDMap keyframe = (OSDMap)item;
            one.Add(new JsonObject
            {
                ["time"] = CellBits((float)keyframe["key_keyframe"].AsReal()),
                ["name"] = keyframe["key_name"].AsString(),
            });
        }
        trackList.Add(one);
    }
    dump["tracks"] = trackList;

    // The same five lists as the cell holds them, before `ToOSD` writes them.
    // The two differ exactly where 330-333, 343-346 and 360-363 clamp a
    // negative keyframe time to `0f`: the windlight case's water marker is
    // `-1f` in the field (108 builds it) and `0f` in the text. Recording both
    // keeps the clamp observable and lets a port's own fields be compared
    // against the pin's rather than against its output.
    // `Cycle` is private at ViewerEnvironment.cs 78 with no public accessor. The
    // file's `Private` helper at 3518 is a static member of `DumpPart`, a data
    // class, so this block reads the field itself rather than reach across it.
    FieldInfo cycleField = typeof(ViewerEnvironment).GetField(
        "Cycle", BindingFlags.Instance | BindingFlags.NonPublic);
    if (cycleField == null)
        throw new InvalidOperationException("ViewerEnvironment has no Cycle field");
    DayCycle cellCycle = (DayCycle)cycleField.GetValue(env);
    List<List<DayCycle.TrackEntry>> fields = new()
    {
        cellCycle.waterTrack,
        cellCycle.skyTrack0,
        cellCycle.skyTracks[0],
        cellCycle.skyTracks[1],
        cellCycle.skyTracks[2],
    };
    JsonArray fieldTrackList = new();
    foreach (List<DayCycle.TrackEntry> track in fields)
        fieldTrackList.Add(CellTrackList(track));
    dump["field_tracks"] = fieldTrackList;

    // Four altitudes and four day fractions. The fixed case's altitudes are
    // 1100, 2200 and 3300. 500 is below the first and takes `skyTrack0` at
    // 575-576; 1500 lands in the gap the sample's empty slot leaves, because
    // 282 keeps `skyTracks[0]` null when the array it read is empty, so
    // `FindTrack` answers null and 602 throws on it; 2500 reaches slot 1 and
    // answers it; 5000 runs the walk at 586-591 off the end and answers the
    // last slot. The windlight case leaves all three slots null, so 1500, 2500
    // and 5000 all answer null there. -0.0f is the day fraction the row's
    // "sign of a zero" clause is about: it reaches 664 as -1.5 and
    // `Utils.Clamp` answers the minimum's `+0.0`. 1.5f is past the last
    // keyframe, so 623-629 adds a whole day to the first frame's time.
    float[] altitudes = { 500f, 1500f, 2500f, 5000f };
    float[] dayfractions = { -0.0f, 0.25f, 0.75f, 1.5f };
    JsonArray found = new();
    JsonArray geometry = new();
    foreach (float altitude in altitudes)
    {
        List<DayCycle.TrackEntry> track = env.FindTrack(altitude);
        found.Add(new JsonObject
        {
            ["altitude"] = CellBits(altitude),
            // `null` and empty are different answers: 602 reads `track.Count`
            // on a null track and throws `NullReferenceException`, and 677-678
            // refuses one before `getPositions` answers, while a port that
            // models both as "no track" cannot tell them apart.
            ["null"] = track == null,
            ["track"] = CellTrackList(track),
        });
        foreach (float dayfrac in dayfractions)
        {
            JsonObject one = new()
            {
                ["altitude"] = CellBits(altitude),
                ["dayfrac"] = CellBits(dayfrac),
            };
            // 602 indexes `track[0]` with no count check, so a null or empty
            // track throws here. The outcome is recorded rather than assumed.
            string outcome;
            float skyfrac = dayfrac;
            SkyData sky1 = null;
            SkyData sky2 = null;
            try
            {
                outcome =
                    env.FindSkies(track, dayfrac, out skyfrac, out sky1, out sky2) ? "true" : "false";
            }
            catch (Exception error)
            {
                outcome = "threw:" + error.GetType().Name;
            }
            one["find_skies"] = outcome;
            if (outcome is "true" or "false")
            {
                one["skyfrac"] = CellBits(skyfrac);
                one["sky1"] = CellSky(sky1);
                one["sky2"] = CellSky(sky2);
            }
            // The third case labels every row with the `FindSkies` arm it
            // reached, derived from the pin's branch structure and cross-checked
            // against the result just recorded. The first two cases leave the
            // field out: their arms are the blend, the static and the throws the
            // geometry rows already show.
            if (labelArms)
            {
                (string arm, string firstKey, string secondKey) = CellFindSkiesArm(
                    cellCycle, track, dayfrac, outcome, sky1, sky2);
                one["arm"] = arm;
                one["find_skies_first"] = firstKey;
                one["find_skies_second"] = secondKey;
            }
            // 668-674 presets the four outs to `Vector3.Zero` and
            // `Quaternion.Identity` and 677-678 refuses before touching them,
            // so a refused row records those defaults rather than nothing.
            bool positions = env.getPositions(
                altitude,
                dayfrac,
                out Vector3 sundir,
                out Vector3 moondir,
                out Quaternion sunrot,
                out Quaternion moonrot);
            one["positions"] = positions;
            one["sundir"] = CellVec3(sundir);
            one["moondir"] = CellVec3(moondir);
            one["sunrot"] = CellQuat(sunrot);
            one["moonrot"] = CellQuat(moonrot);
            // The four narrow forms answer the same values, and 700-785 is
            // where a port can drop one of them.
            one["sundir_narrow"] = env.getPositions_sundir(altitude, dayfrac, out Vector3 narrowSun);
            one["narrow_sundir"] = CellVec3(narrowSun);
            one["sunrot_narrow"] = env.getPositions_sunrot(altitude, dayfrac, out Quaternion narrowSunRot);
            one["narrow_sunrot"] = CellQuat(narrowSunRot);
            one["moondir_narrow"] = env.getPositions_moondir(altitude, dayfrac, out Vector3 narrowMoon);
            one["narrow_moondir"] = CellVec3(narrowMoon);
            one["moonrot_narrow"] = env.getPositions_moonrot(altitude, dayfrac, out Quaternion narrowMoonRot);
            one["narrow_moonrot"] = CellQuat(narrowMoonRot);
            geometry.Add(one);
        }
    }
    dump["find_track"] = found;
    dump["geometry"] = geometry;
    return dump;
}

/// The cell's observations for one fixed environment, for the same cell
/// through a legacy WindLight array, for the third case whose tracks name
/// frames the dictionary does not hold, and for the fourth whose every sky frame
/// carries four non-zero rotation components. The WindLight array is the pin's
/// own: `ToWLOSD` 123-129 writes it from the fixed cell and a fresh cell reads
/// it at 111-121, so the recording carries no hand-built WindLight body. The
/// third case's rows carry the `FindSkies` arm label (see [`CellFindSkiesArm`]),
/// and the top-level `slerp` section records the ten vectors from the pin's own
/// `Quaternion.Slerp` (see [`CellSlerpRows`]).
static void EnvironmentCell(string pin)
{
    ViewerEnvironment fixedCell = new();
    fixedCell.FromOSD(CellSampleMap());
    JsonObject sample = CellObservations(fixedCell, false);
    sample["name"] = "fixed";
    sample["input"] = OSDParser.SerializeLLSDNotationFull(CellSampleMap());

    UUID message = new("22222222-2222-2222-2222-222222222222");
    UUID region = new("11111111-1111-1111-1111-111111111111");
    OSD array = fixedCell.ToWLOSD(message, region);
    string arrayText = OSDParser.SerializeLLSDNotationFull(array);

    ViewerEnvironment windlight = new();
    windlight.FromWLOSD(array);
    JsonObject legacy = CellObservations(windlight, false);
    legacy["name"] = "windlight";
    legacy["input"] = arrayText;
    // `ToWLOSD` again, so a port that writes the array can be compared against
    // the pin's, and the second write is the one a viewer is sent.
    legacy["wlosd_text"] = OSDParser.SerializeLLSDNotationFull(windlight.ToWLOSD(message, region));

    ViewerEnvironment missing = new();
    missing.FromOSD(CellMissingFramesMap());
    JsonObject arms = CellObservations(missing, true);
    arms["name"] = "missing-frames";
    arms["input"] = OSDParser.SerializeLLSDNotationFull(CellMissingFramesMap());

    // The refusal case: `FromOSD` accepts the document, `ToWLOSD` returns the
    // array with slot 3 still the `null` of ViewerEnvironment.cs 125, and
    // every serializer the pin has throws on it. The row carries the array's
    // shape and each serializer's answer, so the port's `MissingWaterFrame`
    // refusal has a committed origin.
    // The fourth case: generic frames, so the swept `Xrot` rows reach a
    // quaternion whose four squares the two associations do not sum alike.
    ViewerEnvironment generic = new();
    generic.FromOSD(CellGenericMap());
    JsonObject genericCase = CellObservations(generic, false);
    genericCase["name"] = "generic";
    genericCase["input"] = OSDParser.SerializeLLSDNotationFull(CellGenericMap());

    ViewerEnvironment orphan = new();
    orphan.FromOSD(CellOrphanWaterMap());
    OSD orphanArray = orphan.ToWLOSD(message, region);
    JsonObject refusal = new() { ["name"] = "orphan-water" };
    refusal["input"] = OSDParser.SerializeLLSDNotationFull(CellOrphanWaterMap());
    refusal["to_wlosd_array_count"] = ((OSDArray)orphanArray).Count;
    refusal["to_wlosd_slot3"] = ((OSDArray)orphanArray)[3] == null
        ? "null"
        : ((OSDArray)orphanArray)[3].GetType().Name;
    refusal["serialize_llsd_notation"] =
        CellSerializerAttempt(() => OSDParser.SerializeLLSDNotation(orphanArray));
    refusal["serialize_llsd_notation_full"] =
        CellSerializerAttempt(() => OSDParser.SerializeLLSDNotationFull(orphanArray));
    refusal["serialize_llsd_xml_to_bytes"] =
        CellSerializerAttempt(() => Convert.ToBase64String(
            OSDParser.SerializeLLSDXmlToBytes(orphanArray)));
    refusal["serialize_llsd_xml_string"] =
        CellSerializerAttempt(() => OSDParser.SerializeLLSDXmlString(orphanArray));
    refusal["serialize_json_string"] =
        CellSerializerAttempt(() => OSDParser.SerializeJsonString(orphanArray));
    refusal["serialize_llsd_binary"] =
        CellSerializerAttempt(() => Convert.ToBase64String(OSDParser.SerializeLLSDBinary(orphanArray)));

    JsonObject dump = new()
    {
        ["pin"] = pin,
        ["cases"] = new JsonArray { sample, legacy, arms, genericCase, refusal },
        ["slerp"] = CellSlerpRows(),
    };
    Console.Out.Write(dump.ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
    Console.Out.Write('\n');
}


static void WriteEnvironment(string pin, string region, string settings)
{
    JsonObject dump = new JsonObject
    {
        ["pin"] = pin,
        ["settings"] = settings,
    };
    if (region != null)
        dump["region"] = region;
    Console.Out.Write(dump.ToJsonString(new JsonSerializerOptions { WriteIndented = false }));
    Console.Out.WriteLine();
}

static void EnvironmentLoad(ISimulationDataStore store, string connection, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    string settings;
    try
    {
        store.Initialise(connection);
        settings = store.LoadRegionEnvironmentSettings(region);
    }
    finally
    {
        store.Dispose();
    }
    WriteEnvironment(pin, region.ToString(), settings ?? "");
}

static void EnvironmentStore(ISimulationDataStore store, string connection, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    string settings = SampleEnvironment();
    try
    {
        store.Initialise(connection);
        store.StoreRegionEnvironmentSettings(region, settings);
    }
    finally
    {
        store.Dispose();
    }
    WriteEnvironment(pin, region.ToString(), settings);
}

static void EnvironmentRemove(ISimulationDataStore store, string connection, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    string settings;
    try
    {
        store.Initialise(connection);
        store.RemoveRegionEnvironmentSettings(region);
        settings = store.LoadRegionEnvironmentSettings(region);
    }
    finally
    {
        store.Dispose();
    }
    WriteEnvironment(pin, region.ToString(), settings ?? "");
}

// The writer evidence for P2.0e4.w2. The decoy differs from the fresh
// RegionSettings in every settable field. FixedSun, SunPosition and SunVector
// are inert properties (RegionSettings.cs 377-381, 397-401, 403-407): the assignments below
// change nothing, the store receives the getter constants, and a writer that
// kept a legacy row's sun columns instead of those constants would differ.
static RegionSettings DecoySettings(UUID region)
{
    RegionSettings settings = new RegionSettings { RegionUUID = region };
    settings.CacheID = new UUID("e7000000-0000-4000-8000-000000000001");
    settings.BlockTerraform = true;
    settings.BlockFly = true;
    settings.AllowDamage = true;
    settings.RestrictPushing = true;
    settings.AllowLandResell = false;
    settings.AllowLandJoinDivide = false;
    settings.BlockShowInSearch = true;
    settings.AgentLimit = 23;
    settings.ObjectBonus = 3.5;
    settings.Maturity = 18;
    settings.DisableScripts = true;
    settings.DisableCollisions = true;
    settings.DisablePhysics = true;
    settings.TerrainTexture1 = new UUID("e1000000-0000-4000-8000-000000000001");
    settings.TerrainTexture2 = new UUID("e1000000-0000-4000-8000-000000000002");
    settings.TerrainTexture3 = new UUID("e1000000-0000-4000-8000-000000000003");
    settings.TerrainTexture4 = new UUID("e1000000-0000-4000-8000-000000000004");
    settings.TerrainPBR1 = new UUID("e2000000-0000-4000-8000-000000000001");
    settings.TerrainPBR2 = new UUID("e2000000-0000-4000-8000-000000000002");
    settings.TerrainPBR3 = new UUID("e2000000-0000-4000-8000-000000000003");
    settings.TerrainPBR4 = new UUID("e2000000-0000-4000-8000-000000000004");
    settings.Elevation1SW = 12.5;
    settings.Elevation1NW = 13.5;
    settings.Elevation1SE = 14.5;
    settings.Elevation1NE = 15.5;
    settings.Elevation2SW = 62.5;
    settings.Elevation2NW = 63.5;
    settings.Elevation2SE = 64.5;
    settings.Elevation2NE = 65.5;
    settings.WaterHeight = 52.5;
    settings.TerrainRaiseLimit = 150;
    settings.TerrainLowerLimit = -150;
    settings.UseEstateSun = false;
    settings.Sandbox = true;
    settings.Covenant = new UUID("e3000000-0000-4000-8000-000000000001");
    settings.CovenantChangedDateTime = 1700000123;
    settings.TerrainImageID = new UUID("e4000000-0000-4000-8000-000000000001");
    settings.TelehubObject = new UUID("e5000000-0000-4000-8000-000000000001");
    settings.ParcelImageID = new UUID("e6000000-0000-4000-8000-000000000001");
    settings.GodBlockSearch = true;
    settings.Casino = true;
    settings.LoadedCreationDateTime = 1700000456;
    settings.LoadedCreationID = "decoy-original-region";
    settings.FixedSun = true;
    settings.SunPosition = 1.25;
    settings.SunVector = new Vector3(0.25f, -0.5f, 0.75f);
    settings.AddSpawnPoint(new SpawnPoint { Yaw = 0.5f, Pitch = 0.25f, Distance = 3.0f });
    settings.AddSpawnPoint(new SpawnPoint { Yaw = -1.0f, Pitch = 0.125f, Distance = 8.5f });
    settings.AddSpawnPoint(new SpawnPoint { Yaw = 12.25f, Pitch = -0.5f, Distance = 7.75f });
    // The classic-texture setter substitutes the shipped default for zero and
    // the elevation, water and limit setters clamp. Verify the decoy survived
    // them, so a pin change fails here instead of comparing clamped values.
    if (!settings.TerrainTexture1.Equals(new UUID("e1000000-0000-4000-8000-000000000001"))
        || settings.WaterHeight != 52.5 || settings.Elevation1SW != 12.5
        || settings.Elevation2NE != 65.5 || settings.TerrainRaiseLimit != 150
        || settings.TerrainLowerLimit != -150 || settings.ObjectBonus != 3.5
        || settings.AgentLimit != 23 || settings.Maturity != 18
        || settings.SpawnPoints().Count != 3)
        throw new InvalidOperationException("the decoy did not survive its setters");
    // The inert properties hold their getter constants whatever was assigned.
    if (settings.FixedSun || settings.SunPosition != 0
        || settings.SunVector.X != 0 || settings.SunVector.Y != 0 || settings.SunVector.Z != 0)
        throw new InvalidOperationException("the sun properties are not inert");
    return settings;
}

// StoreRegionSettings wrote the decoy. Dump the object the store was asked to
// hold; `settings-read` dumps what the store's own load sees in the row.
static void SettingsStore(ISimulationDataStore store, string connection, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    RegionSettings decoy = DecoySettings(region);
    try
    {
        store.Initialise(connection);
        store.StoreRegionSettings(decoy);
    }
    finally
    {
        store.Dispose();
    }
    WriteSettingsDump(pin, region.ToString(), decoy);
}

// LoadRegionSettings read the row, however either implementation wrote it.
static void SettingsRead(ISimulationDataStore store, string connection, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    RegionSettings settings;
    try
    {
        store.Initialise(connection);
        settings = store.LoadRegionSettings(region);
    }
    finally
    {
        store.Dispose();
    }
    WriteSettingsDump(pin, region.ToString(), settings);
}

// The cited call sites: each store's LoadRegionSettings wires OnSave to
// StoreRegionSettings (SQLiteSimulationData.cs 493/502, MySQLSimulationData.cs
// 860/866, PGSQLSimulationData.cs 972/985), RegionSettings.Save() invokes
// OnSave (RegionSettings.cs 120-122), and the OAR load path calls Save() on
// the loaded object (ArchiveReadRequest.cs 775 and 1251). This resave runs
// that writer on a row Ferroan wrote. On SQLite and MySQL the loader is
// faithful, so the rewrite is cell-identical and this is a stability check:
// it confirms the row survives the pin's load-then-save cycle, and it cannot
// tell a fired write from a no-op. On PostgreSQL the loader drops block_search
// and casino (TB258), so the write is observable there. The dump is the loaded
// object.
static void SettingsResave(ISimulationDataStore store, string connection, string regionText, string pin)
{
    UUID region = new UUID(regionText);
    RegionSettings settings;
    try
    {
        store.Initialise(connection);
        settings = store.LoadRegionSettings(region);
        settings.Save();
    }
    finally
    {
        store.Dispose();
    }
    WriteSettingsDump(pin, region.ToString(), settings);
}

static void WriteSettingsDump(string pin, string region, RegionSettings settings)
{
    JsonArray spawns = new JsonArray();
    foreach (SpawnPoint point in settings.SpawnPoints())
    {
        spawns.Add(new JsonObject
        {
            ["yaw"] = JsonValue.Create((double)point.Yaw),
            ["pitch"] = JsonValue.Create((double)point.Pitch),
            ["distance"] = JsonValue.Create((double)point.Distance),
        });
    }
    JsonObject dump = new JsonObject
    {
        ["pin"] = pin,
        ["region"] = region,
        ["cache_id"] = JsonValue.Create(settings.CacheID.ToString()),
        ["terrain_textures"] = new JsonArray
        {
            JsonValue.Create(settings.TerrainTexture1.ToString()),
            JsonValue.Create(settings.TerrainTexture2.ToString()),
            JsonValue.Create(settings.TerrainTexture3.ToString()),
            JsonValue.Create(settings.TerrainTexture4.ToString()),
        },
        ["terrain_pbr"] = new JsonArray
        {
            JsonValue.Create(settings.TerrainPBR1.ToString()),
            JsonValue.Create(settings.TerrainPBR2.ToString()),
            JsonValue.Create(settings.TerrainPBR3.ToString()),
            JsonValue.Create(settings.TerrainPBR4.ToString()),
        },
        ["terrain_start_heights"] = new JsonArray
        {
            JsonValue.Create(settings.Elevation1SW),
            JsonValue.Create(settings.Elevation1NW),
            JsonValue.Create(settings.Elevation1SE),
            JsonValue.Create(settings.Elevation1NE),
        },
        ["terrain_height_ranges"] = new JsonArray
        {
            JsonValue.Create(settings.Elevation2SW),
            JsonValue.Create(settings.Elevation2NW),
            JsonValue.Create(settings.Elevation2SE),
            JsonValue.Create(settings.Elevation2NE),
        },
        ["water_height"] = JsonValue.Create(settings.WaterHeight),
        ["allow_damage"] = JsonValue.Create(settings.AllowDamage),
        ["block_terraform"] = JsonValue.Create(settings.BlockTerraform),
        ["block_fly"] = JsonValue.Create(settings.BlockFly),
        ["restrict_pushing"] = JsonValue.Create(settings.RestrictPushing),
        ["allow_land_resell"] = JsonValue.Create(settings.AllowLandResell),
        ["allow_land_join_divide"] = JsonValue.Create(settings.AllowLandJoinDivide),
        ["block_show_in_search"] = JsonValue.Create(settings.BlockShowInSearch),
        ["sandbox"] = JsonValue.Create(settings.Sandbox),
        ["casino"] = JsonValue.Create(settings.Casino),
        ["god_block_search"] = JsonValue.Create(settings.GodBlockSearch),
        ["disable_scripts"] = JsonValue.Create(settings.DisableScripts),
        ["disable_collisions"] = JsonValue.Create(settings.DisableCollisions),
        ["disable_physics"] = JsonValue.Create(settings.DisablePhysics),
        ["fixed_sun"] = JsonValue.Create(settings.FixedSun),
        ["sun_vector"] = new JsonArray
        {
            JsonValue.Create((double)settings.SunVector.X),
            JsonValue.Create((double)settings.SunVector.Y),
            JsonValue.Create((double)settings.SunVector.Z),
        },
        ["sun_position"] = JsonValue.Create(settings.SunPosition),
        ["agent_limit"] = JsonValue.Create(settings.AgentLimit),
        ["object_bonus"] = JsonValue.Create(settings.ObjectBonus),
        ["maturity"] = JsonValue.Create(settings.Maturity),
        ["terrain_raise_limit"] = JsonValue.Create(settings.TerrainRaiseLimit),
        ["terrain_lower_limit"] = JsonValue.Create(settings.TerrainLowerLimit),
        ["use_estate_sun"] = JsonValue.Create(settings.UseEstateSun),
        ["covenant"] = JsonValue.Create(settings.Covenant.ToString()),
        ["covenant_datetime"] = JsonValue.Create(settings.CovenantChangedDateTime),
        ["map_tile_id"] = JsonValue.Create(settings.TerrainImageID.ToString()),
        ["telehub_object"] = JsonValue.Create(settings.TelehubObject.ToString()),
        ["parcel_tile_id"] = JsonValue.Create(settings.ParcelImageID.ToString()),
        ["loaded_creation_datetime"] = JsonValue.Create(settings.LoadedCreationDateTime),
        ["loaded_creation_id"] = JsonValue.Create(settings.LoadedCreationID ?? ""),
        ["spawn_points"] = spawns,
    };
    Console.Out.Write(dump.ToJsonString(new JsonSerializerOptions { WriteIndented = false }));
    Console.Out.WriteLine();
}

sealed class RawPrim
{
    public string DynAttrs;
    public byte[] Keyframe;
    public string Vehicle;
    public string Inertia;
    public int PseudoCrc;
    public byte[] Animations;
    public string Linkset;
}

sealed class RawShape
{
    public string Media;
    public byte[] MatOvrd;
    public byte[] Texture;
    public byte[] Extra;
}

sealed class Dump
{
    public string pin { get; set; }
    public string region { get; set; }
    public List<DumpGroup> groups { get; set; }
}

sealed class DumpGroup
{
    public string rez_parameter { get; set; }
    public List<DumpPart> parts { get; set; }
}

sealed class SerializeDump
{
    public object writer_probe { get; set; }
    public string pin { get; set; }
    public string region { get; set; }
    public List<SerializeGroup> groups { get; set; }
}

sealed class SerializeGroup
{
    public string id { get; set; }
    public string xml2 { get; set; }
    public string original { get; set; }
}

sealed class ReadDump
{
    public string pin { get; set; }
    public string region { get; set; }
    public List<SerializeGroup> groups { get; set; }
    public ReadUnknown unknown { get; set; }
}

sealed class ReadUnknown
{
    public string id { get; set; }
    public string element { get; set; }
    public string shape_element { get; set; }
    public string xml2 { get; set; }
    public string original { get; set; }
}

sealed class DumpPart
{
    public string uuid { get; set; }
    public int link_num { get; set; }
    public uint local_id { get; set; }
    public uint parent_id { get; set; }
    public int creation_date { get; set; }
    public string name { get; set; }
    public string text { get; set; }
    public uint color { get; set; }
    public string description { get; set; }
    public string sit_name { get; set; }
    public string touch_name { get; set; }
    public uint flags { get; set; }
    public string creator_id { get; set; }
    public bool allow_unsit { get; set; }
    public bool scripted_sit_only { get; set; }
    public string owner_id { get; set; }
    public string group_id { get; set; }
    public string last_owner_id { get; set; }
    public string rezzer_id { get; set; }
    public uint owner_mask { get; set; }
    public uint next_owner_mask { get; set; }
    public uint group_mask { get; set; }
    public uint everyone_mask { get; set; }
    public uint base_mask { get; set; }
    public float[] offset { get; set; }
    public float[] group_position { get; set; }
    public float[] velocity { get; set; }
    public float[] angular_velocity { get; set; }
    public float[] acceleration { get; set; }
    public float[] rotation { get; set; }
    public float[] sit_target_position { get; set; }
    public float[] sit_target_rotation { get; set; }
    public bool sit_target_active { get; set; }
    public float[] stand_offset { get; set; }
    public float sit_active_range { get; set; }
    public int click_action { get; set; }
    public int[] pay_price { get; set; }
    public string sound { get; set; }
    public float sound_gain { get; set; }
    public int sound_flags { get; set; }
    public string texture_animation { get; set; }
    public string particles { get; set; }
    public float[] camera_eye { get; set; }
    public float[] camera_at { get; set; }
    public bool force_mouselook { get; set; }
    public int script_access_pin { get; set; }
    public bool allowed_drop { get; set; }
    public bool die_at_edge { get; set; }
    public int sale_price { get; set; }
    public int sale_type { get; set; }
    public int material { get; set; }
    public string collision_sound { get; set; }
    public float collision_sound_volume { get; set; }
    public bool volume_detect { get; set; }
    public string media_url { get; set; }
    public float[] attached_pos { get; set; }
    public int physics_shape_type { get; set; }
    public float density { get; set; }
    public float gravity_modifier { get; set; }
    public float friction { get; set; }
    public float restitution { get; set; }
    public bool pass_collisions { get; set; }
    public bool pass_touches { get; set; }
    public int rotation_axis_locks { get; set; }
    public int? pseudo_crc { get; set; }
    public DumpShape shape { get; set; }
    public JsonNode dyn_attrs { get; set; }
    public DumpMotion keyframe { get; set; }
    public DumpVehicle vehicle { get; set; }
    public DumpInertia phys_inertia { get; set; }
    public List<DumpAnimation> animations { get; set; }
    public DumpLinkset linkset { get; set; }
    public List<DumpItem> items { get; set; }
    public DumpRaw raw { get; set; }

    public static DumpPart From(SceneObjectPart part, RawPrim raw, RawShape storedShape)
    {
        bool defaultBox = storedShape == null;
        PrimitiveBaseShape shape = part.Shape;
        return new DumpPart
        {
            uuid = part.UUID.ToString(),
            link_num = part.LinkNum,
            local_id = part.LocalId,
            parent_id = part.ParentID,
            creation_date = part.CreationDate,
            name = part.Name,
            text = part.Text,
            color = part.Color,
            description = part.Description,
            sit_name = part.SitName,
            touch_name = part.TouchName,
            flags = (uint)part.Flags,
            creator_id = part.CreatorIdentification,
            allow_unsit = part.AllowUnsit,
            scripted_sit_only = part.ScriptedSitOnly,
            owner_id = part.OwnerID.ToString(),
            group_id = part.GroupID.ToString(),
            last_owner_id = part.LastOwnerID.ToString(),
            rezzer_id = part.RezzerID.ToString(),
            owner_mask = part.OwnerMask,
            next_owner_mask = part.NextOwnerMask,
            group_mask = part.GroupMask,
            everyone_mask = part.EveryoneMask,
            base_mask = part.BaseMask,
            offset = Vec(part.OffsetPosition),
            group_position = Vec(part.GroupPosition),
            velocity = Vec(part.Velocity),
            angular_velocity = Vec(part.AngularVelocity),
            acceleration = Vec(part.Acceleration),
            rotation = Quat(part.RotationOffset),
            sit_target_position = Vec(part.SitTargetPositionLL),
            sit_target_rotation = Quat(part.SitTargetOrientationLL),
            sit_target_active = part.SitTargetActive,
            stand_offset = Vec(part.StandOffset),
            sit_active_range = part.SitActiveRange,
            click_action = part.ClickAction,
            pay_price = (int[])part.PayPrice.Clone(),
            sound = part.Sound.ToString(),
            sound_gain = (float)part.SoundGain,
            sound_flags = part.SoundFlags,
            texture_animation = Hex(part.TextureAnimation),
            particles = Hex(part.ParticleSystem),
            camera_eye = Vec(part.GetCameraEyeOffset()),
            camera_at = Vec(part.GetCameraAtOffset()),
            force_mouselook = part.GetForceMouselook(),
            script_access_pin = part.ScriptAccessPin,
            allowed_drop = part.AllowedDrop,
            die_at_edge = part.DIE_AT_EDGE,
            sale_price = part.SalePrice,
            sale_type = part.ObjectSaleType,
            material = part.Material,
            collision_sound = part.CollisionSound.ToString(),
            collision_sound_volume = part.CollisionSoundVolume,
            volume_detect = part.VolumeDetectActive,
            media_url = part.MediaUrl,
            attached_pos = Vec(part.AttachedPos),
            physics_shape_type = part.PhysicsShapeType,
            density = part.Density,
            gravity_modifier = part.GravityModifier,
            friction = part.Friction,
            restitution = part.Restitution,
            pass_collisions = part.PassCollisions,
            pass_touches = part.PassTouches,
            rotation_axis_locks = part.RotationAxisLocks,
            pseudo_crc = raw != null && raw.PseudoCrc != 0 ? part.PseudoCRC : null,
            shape = new DumpShape
            {
                default_box = defaultBox,
                scale = Vec(shape.Scale),
                pcode = shape.PCode,
                path_begin = shape.PathBegin,
                path_end = shape.PathEnd,
                path_scale_x = shape.PathScaleX,
                path_scale_y = shape.PathScaleY,
                path_shear_x = shape.PathShearX,
                path_shear_y = shape.PathShearY,
                path_skew = shape.PathSkew,
                path_curve = shape.PathCurve,
                path_radius_offset = shape.PathRadiusOffset,
                path_revolutions = shape.PathRevolutions,
                path_taper_x = shape.PathTaperX,
                path_taper_y = shape.PathTaperY,
                path_twist = shape.PathTwist,
                path_twist_begin = shape.PathTwistBegin,
                profile_begin = shape.ProfileBegin,
                profile_end = shape.ProfileEnd,
                profile_curve = shape.ProfileCurve,
                profile_hollow = shape.ProfileHollow,
                state = shape.State,
                last_attach_point = shape.LastAttachPoint,
                texture = Hex(defaultBox ? shape.TextureEntry : storedShape.Texture),
                extra_params = Hex(defaultBox ? shape.ExtraParams : storedShape.Extra),
                media_entries = MediaOf(shape.Media),
                materials = MaterialsOf(shape.RenderMaterials)
            },
            dyn_attrs = DynOf(part.DynAttrs),
            keyframe = MotionOf(part.KeyframeMotion),
            vehicle = VehicleOf(part.VehicleParams),
            phys_inertia = InertiaOf(part.PhysicsInertia),
            animations = AnimsOf(part),
            linkset = LinksetOf(part.LinksetData),
            items = DumpItems(part),
            raw = new DumpRaw
            {
                media = storedShape == null ? null : storedShape.Media,
                mat_ovrd = storedShape == null ? null : Hex(storedShape.MatOvrd),
                dyn_attrs = raw == null ? null : raw.DynAttrs,
                keyframe_motion = raw == null ? null : Hex(raw.Keyframe),
                vehicle = raw == null ? null : raw.Vehicle,
                phys_inertia = raw == null ? null : raw.Inertia,
                sopanims = raw == null ? null : Hex(raw.Animations),
                linkset_data = raw == null ? null : raw.Linkset
            }
        };
    }

    static List<DumpItem> DumpItems(SceneObjectPart part)
    {
        List<DumpItem> items = new List<DumpItem>();
        foreach (TaskInventoryItem item in part.TaskInventory.Values)
            items.Add(DumpItem.From(item));
        return items;
    }

    public static string Hex(byte[] bytes)
    {
        if (bytes == null)
            return null;
        return Convert.ToHexString(bytes).ToLowerInvariant();
    }

    public static float[] Vec(Vector3 value)
    {
        return new[] { value.X, value.Y, value.Z };
    }

    public static float[] Quat(Quaternion value)
    {
        return new[] { value.X, value.Y, value.Z, value.W };
    }

    static JsonNode DynOf(DAMap map)
    {
        if (map == null || map.TopLevelMap == null)
            return null;
        return OsdJson(map.TopLevelMap);
    }

    static JsonNode OsdJson(OSD value)
    {
        if (value == null)
            return null;
        switch (value.Type)
        {
            case OSDType.Boolean:
                return JsonValue.Create(value.AsBoolean());
            case OSDType.Integer:
                return JsonValue.Create(value.AsInteger());
            case OSDType.Real:
                return JsonValue.Create(value.AsReal());
            case OSDType.String:
            case OSDType.UUID:
            case OSDType.URI:
            case OSDType.Date:
            case OSDType.Binary:
                return JsonValue.Create(value.AsString());
            case OSDType.Array:
                JsonArray array = new JsonArray();
                foreach (OSD child in (OSDArray)value)
                    array.Add(OsdJson(child));
                return array;
            case OSDType.Map:
                JsonObject obj = new JsonObject();
                foreach (KeyValuePair<string, OSD> entry in (OSDMap)value)
                    obj[entry.Key] = OsdJson(entry.Value);
                return obj;
            default:
                return null;
        }
    }

    static object Private(object target, string name)
    {
        FieldInfo field = target.GetType().GetField(name, BindingFlags.Instance | BindingFlags.NonPublic);
        if (field == null)
            throw new InvalidOperationException("missing " + name);
        return field.GetValue(target);
    }

    static DumpMotion MotionOf(KeyframeMotion motion)
    {
        if (motion == null)
            return null;
        return new DumpMotion
        {
            serialized_position = Vec((Vector3)Private(motion, "m_serializedPosition")),
            base_position = Vec((Vector3)Private(motion, "m_basePosition")),
            base_rotation = Quat((Quaternion)Private(motion, "m_baseRotation")),
            current_frame = OneFrame((KeyframeMotion.Keyframe)Private(motion, "m_currentFrame")),
            frames = FrameList(Private(motion, "m_frames")),
            keyframes = FrameList(Private(motion, "m_keyframes")),
            mode = Convert.ToInt32(Private(motion, "m_mode")),
            data = Convert.ToInt32(Private(motion, "m_data")),
            running = (bool)Private(motion, "m_running"),
            iterations = (int)Private(motion, "m_iterations"),
            skip_loops = (int)Private(motion, "m_skipLoops")
        };
    }

    static List<DumpKeyframe> FrameList(object value)
    {
        if (value == null)
            return null;
        List<DumpKeyframe> frames = new List<DumpKeyframe>();
        if (value is KeyframeMotion.Keyframe[] array)
        {
            foreach (KeyframeMotion.Keyframe frame in array)
                frames.Add(OneFrame(frame));
            return frames;
        }
        foreach (KeyframeMotion.Keyframe frame in (List<KeyframeMotion.Keyframe>)value)
            frames.Add(OneFrame(frame));
        return frames;
    }

    static DumpKeyframe OneFrame(KeyframeMotion.Keyframe frame)
    {
        return new DumpKeyframe
        {
            position = frame.Position.HasValue ? Vec(frame.Position.Value) : null,
            rotation = frame.Rotation.HasValue ? Quat(frame.Rotation.Value) : null,
            start_rotation = Quat(frame.StartRotation),
            time_ms = frame.TimeMS,
            time_total = frame.TimeTotal,
            angular_velocity = Vec(frame.AngularVelocity),
            start_position = Vec(frame.StartPosition)
        };
    }

    static DumpVehicle VehicleOf(SOPVehicle vehicle)
    {
        if (vehicle == null)
            return null;
        VehicleData data = vehicle.vd;
        return new DumpVehicle
        {
            type = (int)data.m_type,
            flags = (int)data.m_flags,
            linear_motor_direction = Vec(data.m_linearMotorDirection),
            linear_friction_timescale = Vec(data.m_linearFrictionTimescale),
            linear_motor_decay_timescale = data.m_linearMotorDecayTimescale,
            linear_motor_timescale = data.m_linearMotorTimescale,
            linear_motor_offset = Vec(data.m_linearMotorOffset),
            angular_motor_direction = Vec(data.m_angularMotorDirection),
            angular_motor_timescale = data.m_angularMotorTimescale,
            angular_motor_decay_timescale = data.m_angularMotorDecayTimescale,
            angular_friction_timescale = Vec(data.m_angularFrictionTimescale),
            angular_deflection_efficiency = data.m_angularDeflectionEfficiency,
            angular_deflection_timescale = data.m_angularDeflectionTimescale,
            linear_deflection_efficiency = data.m_linearDeflectionEfficiency,
            linear_deflection_timescale = data.m_linearDeflectionTimescale,
            banking_efficiency = data.m_bankingEfficiency,
            banking_mix = data.m_bankingMix,
            banking_timescale = data.m_bankingTimescale,
            hover_height = data.m_VhoverHeight,
            hover_efficiency = data.m_VhoverEfficiency,
            hover_timescale = data.m_VhoverTimescale,
            buoyancy = data.m_VehicleBuoyancy,
            vertical_attraction_efficiency = data.m_verticalAttractionEfficiency,
            vertical_attraction_timescale = data.m_verticalAttractionTimescale,
            reference_frame = Quat(data.m_referenceFrame),
            linear_motor_timescale_axes = OptVec(data.m_linearMotorTimescaleAxes),
            linear_motor_decay_timescale_axes = OptVec(data.m_linearMotorDecayTimescaleAxes),
            angular_motor_timescale_axes = OptVec(data.m_angularMotorTimescaleAxes),
            angular_motor_decay_timescale_axes = OptVec(data.m_angularMotorDecayTimescaleAxes),
            mouselook_azimuth = data.m_mouselookAzimuth,
            mouselook_altitude = data.m_mouselookAltitude,
            banking_azimuth = data.m_bankingAzimuth,
            disable_motors_above = data.m_disableMotorsAbove,
            disable_motors_after = data.m_disableMotorsAfter,
            inverted_banking_modifier = data.m_invertedBankingModifier,
            linear_wind_efficiency = OptVec(data.m_linearWindEfficiency),
            angular_wind_efficiency = OptVec(data.m_angularWindEfficiency),
            linear_motor_run_age = data.m_linearMotorRunAge,
            linear_motor_run_direction = OptVec(data.m_linearMotorRunDirection),
            linear_motor_run_target = OptVec(data.m_linearMotorRunTarget),
            angular_motor_run_age = data.m_angularMotorRunAge,
            angular_motor_run_direction = OptVec(data.m_angularMotorRunDirection),
            angular_motor_run_target = OptVec(data.m_angularMotorRunTarget)
        };
    }

    static float[] OptVec(Vector3? value)
    {
        return value.HasValue ? Vec(value.Value) : null;
    }

    static DumpInertia InertiaOf(PhysicsInertiaData data)
    {
        if (data == null)
            return null;
        return new DumpInertia
        {
            mass = data.TotalMass,
            center = Vec(data.CenterOfMass),
            inertia = Vec(data.Inertia),
            rotation = new[] { data.InertiaRotation.X, data.InertiaRotation.Y, data.InertiaRotation.Z, data.InertiaRotation.W }
        };
    }

    static List<DumpAnimation> AnimsOf(SceneObjectPart part)
    {
        if (part.AnimationsNames == null)
            return null;
        List<DumpAnimation> list = new List<DumpAnimation>();
        foreach (KeyValuePair<UUID, string> entry in part.AnimationsNames)
            list.Add(new DumpAnimation { id = entry.Key.ToString(), name = entry.Value });
        return list;
    }

    static DumpLinkset LinksetOf(LinksetData data)
    {
        if (data == null)
            return null;
        List<DumpLinksetEntry> entries = null;
        if (data.Data != null)
        {
            entries = new List<DumpLinksetEntry>();
            foreach (KeyValuePair<string, LinksetDataEntry> entry in data.Data)
            {
                entries.Add(new DumpLinksetEntry
                {
                    key = entry.Key,
                    value = entry.Value == null ? null : entry.Value.Value,
                    password = entry.Value == null ? null : entry.Value.Password
                });
            }
        }
        return new DumpLinkset
        {
            entries = entries,
            bytes_used = data.BytesUsed,
            bytes_free = data.BytesFree
        };
    }

    static List<DumpMedia> MediaOf(PrimitiveBaseShape.MediaList media)
    {
        if (media == null)
            return null;
        List<DumpMedia> list = new List<DumpMedia>();
        foreach (MediaEntry entry in media)
        {
            list.Add(new DumpMedia
            {
                alt_image_enable = entry.EnableAlterntiveImage,
                auto_loop = entry.AutoLoop,
                auto_play = entry.AutoPlay,
                auto_scale = entry.AutoScale,
                auto_zoom = entry.AutoZoom,
                controls = (int)entry.Controls,
                current_url = entry.CurrentURL,
                first_click_interact = entry.InteractOnFirstClick,
                height_pixels = entry.Height,
                home_url = entry.HomeURL,
                perms_control = (int)entry.ControlPermissions,
                perms_interact = (int)entry.InteractPermissions,
                whitelist = entry.WhiteList,
                whitelist_enable = entry.EnableWhiteList,
                width_pixels = entry.Width
            });
        }
        return list;
    }

    static DumpMaterials MaterialsOf(Primitive.RenderMaterials materials)
    {
        if (materials == null)
            return null;
        List<DumpMaterialOverride> overrides = null;
        if (materials.overrides != null)
        {
            overrides = new List<DumpMaterialOverride>();
            foreach (Primitive.RenderMaterials.RenderMaterialOverrideEntry entry in materials.overrides)
                overrides.Add(new DumpMaterialOverride { te_index = entry.te_index, data = entry.data });
        }
        return new DumpMaterials { overrides = overrides };
    }
}

sealed class DumpItem
{
    public string item_id { get; set; }
    public string parent_part_id { get; set; }
    public string asset_id { get; set; }
    public string parent_id { get; set; }
    public int inv_type { get; set; }
    public int asset_type { get; set; }
    public string name { get; set; }
    public string description { get; set; }
    public uint creation_date { get; set; }
    public string creator_id { get; set; }
    public string owner_id { get; set; }
    public string last_owner_id { get; set; }
    public string group_id { get; set; }
    public uint next_permissions { get; set; }
    public uint current_permissions { get; set; }
    public uint base_permissions { get; set; }
    public uint everyone_permissions { get; set; }
    public uint group_permissions { get; set; }
    public uint flags { get; set; }
    public string experience_id { get; set; }

    public static DumpItem From(TaskInventoryItem item)
    {
        return new DumpItem
        {
            item_id = item.ItemID.ToString(),
            parent_part_id = item.ParentPartID.ToString(),
            asset_id = item.AssetID.ToString(),
            parent_id = item.ParentID.ToString(),
            inv_type = item.InvType,
            asset_type = item.Type,
            name = item.Name,
            description = item.Description,
            creation_date = item.CreationDate,
            creator_id = item.CreatorIdentification,
            owner_id = item.OwnerID.ToString(),
            last_owner_id = item.LastOwnerID.ToString(),
            group_id = item.GroupID.ToString(),
            next_permissions = item.NextPermissions,
            current_permissions = item.CurrentPermissions,
            base_permissions = item.BasePermissions,
            everyone_permissions = item.EveryonePermissions,
            group_permissions = item.GroupPermissions,
            flags = item.Flags,
            experience_id = item.ExperienceID.ToString()
        };
    }
}

sealed class DumpShape
{
    public bool default_box { get; set; }
    public float[] scale { get; set; }
    public int pcode { get; set; }
    public int path_begin { get; set; }
    public int path_end { get; set; }
    public int path_scale_x { get; set; }
    public int path_scale_y { get; set; }
    public int path_shear_x { get; set; }
    public int path_shear_y { get; set; }
    public int path_skew { get; set; }
    public int path_curve { get; set; }
    public int path_radius_offset { get; set; }
    public int path_revolutions { get; set; }
    public int path_taper_x { get; set; }
    public int path_taper_y { get; set; }
    public int path_twist { get; set; }
    public int path_twist_begin { get; set; }
    public int profile_begin { get; set; }
    public int profile_end { get; set; }
    public int profile_curve { get; set; }
    public int profile_hollow { get; set; }
    public int state { get; set; }
    public int last_attach_point { get; set; }
    public string texture { get; set; }
    public string extra_params { get; set; }
    public List<DumpMedia> media_entries { get; set; }
    public DumpMaterials materials { get; set; }
}

sealed class DumpMotion
{
    public float[] serialized_position { get; set; }
    public float[] base_position { get; set; }
    public float[] base_rotation { get; set; }
    public DumpKeyframe current_frame { get; set; }
    public List<DumpKeyframe> frames { get; set; }
    public List<DumpKeyframe> keyframes { get; set; }
    public int mode { get; set; }
    public int data { get; set; }
    public bool running { get; set; }
    public int iterations { get; set; }
    public int skip_loops { get; set; }
}

sealed class DumpKeyframe
{
    public float[] position { get; set; }
    public float[] rotation { get; set; }
    public float[] start_rotation { get; set; }
    public int time_ms { get; set; }
    public int time_total { get; set; }
    public float[] angular_velocity { get; set; }
    public float[] start_position { get; set; }
}

sealed class DumpVehicle
{
    public int type { get; set; }
    public int flags { get; set; }
    public float[] linear_motor_direction { get; set; }
    public float[] linear_friction_timescale { get; set; }
    public float linear_motor_decay_timescale { get; set; }
    public float linear_motor_timescale { get; set; }
    public float[] linear_motor_offset { get; set; }
    public float[] angular_motor_direction { get; set; }
    public float angular_motor_timescale { get; set; }
    public float angular_motor_decay_timescale { get; set; }
    public float[] angular_friction_timescale { get; set; }
    public float angular_deflection_efficiency { get; set; }
    public float angular_deflection_timescale { get; set; }
    public float linear_deflection_efficiency { get; set; }
    public float linear_deflection_timescale { get; set; }
    public float banking_efficiency { get; set; }
    public float banking_mix { get; set; }
    public float banking_timescale { get; set; }
    public float hover_height { get; set; }
    public float hover_efficiency { get; set; }
    public float hover_timescale { get; set; }
    public float buoyancy { get; set; }
    public float vertical_attraction_efficiency { get; set; }
    public float vertical_attraction_timescale { get; set; }
    public float[] reference_frame { get; set; }
    public float[] linear_motor_timescale_axes { get; set; }
    public float[] linear_motor_decay_timescale_axes { get; set; }
    public float[] angular_motor_timescale_axes { get; set; }
    public float[] angular_motor_decay_timescale_axes { get; set; }
    public float mouselook_azimuth { get; set; }
    public float mouselook_altitude { get; set; }
    public float banking_azimuth { get; set; }
    public float disable_motors_above { get; set; }
    public float disable_motors_after { get; set; }
    public float inverted_banking_modifier { get; set; }
    public float[] linear_wind_efficiency { get; set; }
    public float[] angular_wind_efficiency { get; set; }
    public float? linear_motor_run_age { get; set; }
    public float[] linear_motor_run_direction { get; set; }
    public float[] linear_motor_run_target { get; set; }
    public float? angular_motor_run_age { get; set; }
    public float[] angular_motor_run_direction { get; set; }
    public float[] angular_motor_run_target { get; set; }
}

sealed class DumpInertia
{
    public float mass { get; set; }
    public float[] center { get; set; }
    public float[] inertia { get; set; }
    public float[] rotation { get; set; }
}

sealed class DumpAnimation
{
    public string id { get; set; }
    public string name { get; set; }
}

sealed class DumpLinkset
{
    public List<DumpLinksetEntry> entries { get; set; }
    public int bytes_used { get; set; }
    public int bytes_free { get; set; }
}

sealed class DumpLinksetEntry
{
    public string key { get; set; }
    public string value { get; set; }
    public string password { get; set; }
}

sealed class DumpMedia
{
    public bool alt_image_enable { get; set; }
    public bool auto_loop { get; set; }
    public bool auto_play { get; set; }
    public bool auto_scale { get; set; }
    public bool auto_zoom { get; set; }
    public int controls { get; set; }
    public string current_url { get; set; }
    public bool first_click_interact { get; set; }
    public int height_pixels { get; set; }
    public string home_url { get; set; }
    public int perms_control { get; set; }
    public int perms_interact { get; set; }
    public string[] whitelist { get; set; }
    public bool whitelist_enable { get; set; }
    public int width_pixels { get; set; }
}

sealed class DumpMaterials
{
    public List<DumpMaterialOverride> overrides { get; set; }
}

sealed class DumpMaterialOverride
{
    public int te_index { get; set; }
    public string data { get; set; }
}

sealed class DumpRaw
{
    public string media { get; set; }
    public string mat_ovrd { get; set; }
    public string dyn_attrs { get; set; }
    public string keyframe_motion { get; set; }
    public string vehicle { get; set; }
    public string phys_inertia { get; set; }
    public string sopanims { get; set; }
    public string linkset_data { get; set; }
}

sealed class Row
{
    readonly List<(string Name, object Value)> cells = new List<(string, object)>();

    public Row Set(string name, object value)
    {
        cells.Add((name, value));
        return this;
    }

    public void Insert(DbConnection db, string table)
    {
        bool mysql = db is MySqlConnection;
        bool postgres = db is NpgsqlConnection;
        // A later Set for the same column replaces the earlier value. MySQL rejects
        // two parameters of one name; the stored row is the last value either way.
        List<string> names = new List<string>();
        Dictionary<string, object> values = new Dictionary<string, object>();
        foreach ((string name, object value) in cells)
        {
            if (postgres && PostgresSkip.Contains(name))
                continue;
            if (!values.ContainsKey(name))
                names.Add(name);
            values[name] = value;
        }
        // The boolean conversion drops the old default, so an omitted cell is rejected.
        // Sit-target numbers have no default. A null one stops the load, so the
        // successful seed stores zero unless the row already set the cell.
        if (postgres && table == "prims")
        {
            if (!values.ContainsKey("PassCollisions"))
            {
                names.Add("PassCollisions");
                values["PassCollisions"] = false;
            }
            foreach (string sit in new[]
            {
                "SitTargetOffsetX", "SitTargetOffsetY", "SitTargetOffsetZ",
                "SitTargetOrientX", "SitTargetOrientY", "SitTargetOrientZ", "SitTargetOrientW"
            })
            {
                if (!values.ContainsKey(sit))
                {
                    names.Add(sit);
                    values[sit] = 0.0;
                }
            }
        }
        string columns = postgres
            ? string.Join(", ", names.ConvertAll(name => "\"" + name.Replace("\"", "\"\"") + "\""))
            : string.Join(", ", names);
        string marks = string.Join(", ", names.ConvertAll(name => "@" + name));
        using DbCommand command = db.CreateCommand();
        command.CommandText = "INSERT INTO " + table + " (" + columns + ") VALUES (" + marks + ")";
        foreach (string name in names)
        {
            object stored = values[name] ?? DBNull.Value;
            if ((mysql || postgres) && stored is string text && (name == "TextureAnimation" || name == "ParticleSystem"))
                stored = Convert.FromBase64String(text);
            if (postgres)
                stored = PostgresValue(table, name, stored);
            DbParameter parameter = command.CreateParameter();
            parameter.ParameterName = "@" + name;
            parameter.Value = stored;
            command.Parameters.Add(parameter);
        }
        command.ExecuteNonQuery();
    }

    static readonly HashSet<string> PostgresSkip = new HashSet<string>
    {
        "VolumeDetect", "AttachedPosX", "AttachedPosY", "AttachedPosZ", "KeyframeMotion", "LastAttachPoint"
    };

    static readonly HashSet<string> UuidColumns = new HashSet<string>
    {
        "UUID", "RegionUUID", "SceneGroupID", "OwnerID", "GroupID", "LastOwnerID",
        "LoopedSound", "CollisionSound", "RezzerID",
        "itemID", "primID", "assetID", "parentFolderID", "ownerID", "lastOwnerID", "groupID", "experienceID"
    };

    static object PostgresValue(string table, string name, object stored)
    {
        if (stored is int number && (name == "PassTouches" || name == "PassCollisions"))
            return number != 0;
        if (stored is int date && table == "primitems" && name == "creationDate")
            return date.ToString(System.Globalization.CultureInfo.InvariantCulture);
        if (stored is string text && UuidColumns.Contains(name) && Guid.TryParse(text, out Guid guid))
            return guid;
        return stored;
    }
}

sealed class TerrainSettingsSaved : Exception { }

public class TerrainProbeService : DispatchProxy
{
    public RegionSettings Settings { get; set; }
    protected override object Invoke(MethodInfo method, object[] args) => method.Name switch
    {
        nameof(ISimulationDataService.LoadRegionSettings) => Settings,
        nameof(ISimulationDataService.GetExtra) => new Dictionary<string, string>(),
        _ => throw new NotSupportedException(method.Name)
    };
}

sealed class SettingsDump
{
    public string pin { get; set; }
    public string region { get; set; }
    public uint csharp_region_flags { get; set; }
    public float water_height { get; set; }
    public string cache_id { get; set; }
    public string[] terrain_textures { get; set; }
    public string[] terrain_pbr { get; set; }
    public float[] terrain_start_heights { get; set; }
    public float[] terrain_height_ranges { get; set; }
    public bool allow_damage { get; set; }
    public bool block_terraform { get; set; }
    public bool block_fly { get; set; }
    public bool restrict_pushing { get; set; }
    public bool allow_land_resell { get; set; }
    public bool allow_land_join_divide { get; set; }
    public bool block_show_in_search { get; set; }
    public bool sandbox { get; set; }
    public bool casino { get; set; }
    public bool god_block_search { get; set; }
    public bool disable_scripts { get; set; }
    public bool disable_collisions { get; set; }
    public bool disable_physics { get; set; }
    public bool fixed_sun { get; set; }
    public bool fixed_sun_column { get; set; }
    public float[] sun_vector { get; set; }
    public double[] sun_vector_column { get; set; }
    public double sun_position { get; set; }
    public double sun_position_column { get; set; }
    public int agent_limit { get; set; }
    public double object_bonus { get; set; }
    public int maturity { get; set; }
    public byte sim_access { get; set; }
    public int[] access_by_maturity { get; set; }
    public bool missing_cache_persists { get; set; }
    public string[] saved_pbr_from_empty { get; set; }
    public double terrain_raise_limit { get; set; }
    public double terrain_lower_limit { get; set; }
    public bool use_estate_sun { get; set; }
    public string covenant { get; set; }
    public int covenant_datetime { get; set; }
    public string map_tile_id { get; set; }
    public string telehub_object { get; set; }
    public string parcel_tile_id { get; set; }
    public SettingsSpawn[] spawn_points { get; set; }
}

sealed class SettingsSpawn
{
    public float yaw { get; set; }
    public float pitch { get; set; }
    public float distance { get; set; }
}
