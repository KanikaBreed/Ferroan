// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Reflection;
using System.Text.Json;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.Framework.UserManagement;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;

namespace Ferroan.CreatorNameOracle;

static class Program
{
    const string Gatekeeper = "http://127.0.0.1:8002";
    static readonly UUID Scope = new("22222222-2222-4222-8222-222222222222");

    // creatorData is the load string. Account is null, or the account's first and last name.
    // GridUser is null, or the GridUser UserID string GetUser parses.
    record Input(string Name, string Id, string[] Loads, string[] Account, string GridUser);

    static readonly Input[] Cases =
    [
        new("foreign", "11111111-1111-4111-8111-111111111101", ["http://hg.example:8002/;Visitor Person"], null, null),
        new("foreign-account", "11111111-1111-4111-8111-111111111102", ["http://hg.example:8002/;Visitor Person"], ["Account", "Resident"], null),
        new("foreign-grid-user", "11111111-1111-4111-8111-111111111103", ["http://hg.example:8002/;Visitor Person"], null,
            "11111111-1111-4111-8111-111111111103;http://other.example:8002/;Bob Jones"),
        new("local", "11111111-1111-4111-8111-111111111104", ["http://127.0.0.1:8002/;Ann Smith"], null, null),
        new("bad-url", "11111111-1111-4111-8111-111111111105", ["not-a-url;Ann Smith"], null, null),
        new("empty", "11111111-1111-4111-8111-111111111106", [""], null, null),
        new("one-word", "11111111-1111-4111-8111-111111111107", ["http://example.com:8002;Ann"], null, null),
        new("many-words", "11111111-1111-4111-8111-111111111108", ["http://example.com/;Mary Ann Smith"], null, null),
        new("blank-last", "11111111-1111-4111-8111-111111111109", ["http://example.com/;Mary "], null, null),
        new("kept-foreign", "11111111-1111-4111-8111-11111111110a",
            ["http://hg.example:8002/;Kept Person", "http://hg.example:8002/;Other Name"], null, null),
        new("kept-local", "11111111-1111-4111-8111-11111111110b",
            ["http://127.0.0.1:8002/;Kept Local", "http://127.0.0.1:8002/;Other Name"], null, null),
        new("ipv6", "11111111-1111-4111-8111-11111111110c", ["http://[::1]:8002/;Ann Smith"], null, null),
        new("https-port", "11111111-1111-4111-8111-11111111110d", ["https://example.com/;Ada Lovelace"], null, null),
        new("path", "11111111-1111-4111-8111-11111111110e", ["http://example.com/path;Nia West"], null, null),
    ];

    sealed class FixtureScene(RegionInfo info) : Scene(info)
    {
        protected override IConfigSource GetConfig() => new IniConfigSource();
    }

    static object Observe(Input input, Scene scene, GridInfo grid)
    {
        int accountCalls = 0;
        int gridCalls = 0;
        UUID id = new(input.Id);
        IUserAccountService accounts = InputProxy.For<IUserAccountService>((method, args) =>
        {
            if (method != "GetUserAccount" || args.Length != 2 || args[0] is not UUID scope || args[1] is not UUID user)
                throw Unexpected(method);
            if (scope != Scope) throw new InvalidOperationException($"GetUserAccount scope {scope}");
            accountCalls++;
            if (input.Account is { } names && user == id)
                return new UserAccount(scope, user, names[0], names[1], "creator@example.com");
            return null;
        });
        IGridUserService grids = InputProxy.For<IGridUserService>((method, args) =>
        {
            if (method != "GetGridUserInfo" || args.Length != 1 || args[0] is not string)
                throw Unexpected(method);
            gridCalls++;
            if (input.GridUser == null) return null;
            return new GridUserInfo { UserID = input.GridUser };
        });

        var module = new UserManagementModule();
        Set(module, "m_thisGridInfo", grid);
        Set(module, "m_userAccountService", accounts);
        Set(module, "m_gridUserService", grids);
        Set(module, "m_scopeID", Scope);
        var scenes = (List<Scene>)Get(module, "m_Scenes");
        scenes.Add(scene);
        foreach (string load in input.Loads)
            module.AddCreatorUser(id, load);
        bool found = module.GetUser(id, out UserData data);
        return new
        {
            name = input.Name,
            id = input.Id,
            loads = input.Loads,
            account = input.Account,
            gridUser = input.GridUser,
            reply = found ? new[] { data.FirstName, data.LastName } : null,
            accountCalls,
            gridCalls,
        };
    }

    static void Set(object target, string field, object value)
    {
        Field(target, field).SetValue(target, value);
    }

    static object Get(object target, string field) => Field(target, field).GetValue(target);

    static FieldInfo Field(object target, string field)
    {
        return target.GetType().GetField(field, BindingFlags.Instance | BindingFlags.NonPublic)
            ?? throw new InvalidOperationException($"missing {field}");
    }

    static Exception Unexpected(string method) => new InvalidOperationException($"unexpected service call {method}");

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: CreatorNameOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        string path = Path.GetFullPath(Path.Combine(args[1], "names.json"));
        var info = new RegionInfo { RegionName = "Fixture", ExternalHostName = "127.0.0.1", HttpPort = 9000 };
        var scene = new FixtureScene(info);
        var source = new IniConfigSource();
        source.AddConfig("Hypergrid").Set("GatekeeperURI", Gatekeeper);
        var grid = new GridInfo(source, "http://127.0.0.1:9000/");
        var cases = Cases.Select(input => Observe(input, scene, grid)).ToArray();
        var fixture = new
        {
            revision = args[3],
            gatekeeper = Gatekeeper,
            scope = Scope.ToString(),
            cases,
        };
        var options = new JsonSerializerOptions { WriteIndented = true };
        string json = JsonSerializer.Serialize(fixture, options).ReplaceLineEndings("\n") + "\n";
        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"creator-name: missing fixture {path}");
                return 1;
            }
            string stored = File.ReadAllText(path).ReplaceLineEndings("\n");
            if (stored != json)
            {
                Console.Error.WriteLine("creator-name: fixture differs from the pinned observation");
                return 1;
            }
        }
        Console.WriteLine($"creator-name: {cases.Length} cases {args[0]} passed");
        return 0;
    }
}

public class InputProxy : DispatchProxy
{
    Func<string, object[], object> read;
    public static T For<T>(Func<string, object[], object> read) where T : class
    {
        T proxy = Create<T, InputProxy>();
        ((InputProxy)(object)proxy).read = read;
        return proxy;
    }
    protected override object Invoke(MethodInfo method, object[] args) => read(method.Name, args);
}
