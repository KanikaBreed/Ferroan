// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The two caller-state questions Q34e's first-pass review raised, the
// strict-constructor question Q34e's review round raised, and the cast-envelope
// question the first-pass review at eed336ec2c raised, answered by the pin's
// own server. One loopback BaseHttpServer, five phases: what `POST /` answers
// while its JSON-RPC handler table carries nothing (before any connector
// touches it, and after the connector a section that is not enabled builds),
// what the trust gate sees when the request body carries the two caller keys
// the dispatch places itself, what the five strict-constructor sites answer
// when the key they read is absent or is not a UUID, and what the server's
// catch answers when a `ContainsKey` handler's hard `(OSDMap)` cast of a
// non-map `params` throws. stdout is one JSON object; the connection strings
// are not printed.
//
// Read from OpenSim-Tranquillity at Pin10 7dbaf74dd6d4c520d31875b7e37a31fade29323a:
// BaseHttpServer.cs 639-701 (the `"/"` branch and its content-type switch),
// 1426-1494 (HandleJsonRpcRequests, the two placements at 1459-1460, and the
// catch at 1471-1477 that formats the handler-error envelope),
// UserProfilesHandlers.cs 88, 145, 199, 277, 499 (the five
// `new UUID(request["<key>"].AsString())` reads),
// UserProfilesConnector.cs 60-106, ControlPlaneAccess.cs 119-131.

using System.Net;
using System.Text.Json;
using System.Text.Json.Nodes;
using Nini.Config;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Server.Handlers.Profiles;
using OpenSim.Services.ProfilesService;

static class TrustCases
{
    const string AgentA = "11111111-1111-4111-8111-111111111111";
    const string ParcelId = "33333333-3333-4333-8333-333333333333";
    const string SnapshotId = "44444444-4444-4444-8444-444444444444";
    const string PickId = "55555555-5555-4555-8555-555555555555";

    /// <summary>The method every phase posts: the capture's own write.</summary>
    const string Write =
        "{\"PickId\":\"" + PickId + "\",\"CreatorId\":\"" + AgentA + "\",\"TopPick\":true,"
        + "\"Name\":\"Top pick\",\"OriginalName\":\"orig\",\"Desc\":\"description\","
        + "\"ParcelId\":\"" + ParcelId + "\",\"SnapshotId\":\"" + SnapshotId + "\","
        + "\"ParcelName\":\"parcel\",\"SimName\":\"sim\",\"GlobalPos\":\"<1,2,3>\","
        + "\"Gatekeeper\":\"\",\"SortOrder\":3,\"Enabled\":true}";

    public static int Run(string action, string pin, uint port, string path)
    {
        string file = Path.GetTempFileName();
        string accounts = Path.GetTempFileName();
        string ado = ServiceCases.Connection("sqlite", file);
        if (ado.Length == 0)
            throw new InvalidOperationException("missing ADO connection for sqlite");

        var steps = new List<JsonObject>();
        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        try
        {
            server.Start(false, false);
            using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false })
                { Timeout = TimeSpan.FromSeconds(10) };

            // Phase one: the server before any connector touches it, so its
            // JSON-RPC handler table is empty. This is the state a section that
            // is not enabled leaves behind, measured without guessing it.
            steps.Add(ServiceCases.Post(client, port,
                ServiceCases.case_body("empty handler table", Rpc(Write))));

            // Phase two: the connector these settings build. `Enabled` is false,
            // so UserProfilesConnector.cs 71-75 returns before the plugin loads
            // and before 88-105 registers the eighteen names; the server itself
            // is the same object phase one posted to.
            var disabled = new IniConfigSource();
            var disabledSection = disabled.AddConfig("UserProfilesService");
            disabledSection.Set("Enabled", "false");
            disabledSection.Set("LocalServiceModule",
                typeof(UserProfilesService).Assembly.Location + ":UserProfilesService");
            var disabledConnector = new UserProfilesConnector(disabled, server, "UserProfilesService");
            if (disabledConnector.Enabled)
                throw new InvalidOperationException("the disabled connector enabled");
            steps.Add(ServiceCases.Post(client, port,
                ServiceCases.case_body("disabled section", Rpc(Write))));

            // Phase three: the enabled connector, and bodies that carry the two
            // caller keys the dispatch places (BaseHttpServer.cs 1459-1460)
            // themselves. Every call comes from the loopback the trust list
            // answers without a settings entry, so a reply that passes the gate
            // carries the dispatch's value and not the body's, and a reply that
            // refuses it carries the header's marker and not the body's.
            var connector = new UserProfilesConnector(
                ServiceCases.EnabledConfig(ado, accounts, "sqlite"), server, "UserProfilesService");
            if (!connector.Enabled)
                throw new InvalidOperationException("the connector did not enable");

            steps.Add(ServiceCases.Post(client, port, ServiceCases.case_body(
                "forged shard marker, no shard header",
                Forged("\"__opensim_llhttprequest\":true"))));
            steps.Add(ServiceCases.Post(client, port, ServiceCases.case_body(
                "forged untrusted address",
                Forged("\"__opensim_remote_address\":\"10.1.2.3\""))));
            steps.Add(ServiceCases.Post(client, port, ServiceCases.case_body(
                "forged loopback address and false marker",
                Forged("\"__opensim_remote_address\":\"127.0.0.1\",\"__opensim_llhttprequest\":false"),
                true)));

            // Phase four: the five strict-constructor sites
            // (`new UUID(request["<key>"].AsString())`, UserProfilesHandlers.cs
            // 88, 145, 199, 277, 499) and the whole replies the pin's own
            // server answers them. Each site reads its key strictly: an absent
            // member reads as the empty string `AsString` gives and the
            // constructor refuses it with its own `Invalid UUID` message, and
            // the server's catch (BaseHttpServer.cs 1471-1477) wraps the throw
            // in the `-32604` envelope. Recording the whole envelope is the
            // point: the Rust test then compares the reply the pin answers
            // byte for byte instead of a text built from the fixture's pieces,
            // so a handler wired with the `TryGetValue` form, one reading
            // another key, and one refusing with another code or text all fail
            // on the recorded bytes. Every body fails before the store is
            // reached, so no step here carries a wall-clock stamp.
            var missingSites = new[]
            {
                ("avatarclassifiedsrequest", "creatorId"),
                ("classified_delete", "classifiedId"),
                ("avatarpicksrequest", "creatorId"),
                ("picks_delete", "pickId"),
                ("image_assets_request", "avatarId"),
            };
            foreach (var (method, key) in missingSites)
            {
                steps.Add(ServiceCases.Post(client, port, ServiceCases.case_body(
                    $"strict uuid {method} {key} missing",
                    ServiceCases.Rpc(method, "{}"))));
            }
            steps.Add(ServiceCases.Post(client, port, ServiceCases.case_body(
                "strict uuid avatarclassifiedsrequest creatorId not a uuid",
                ServiceCases.Rpc("avatarclassifiedsrequest",
                    "{\"creatorId\":\"not-a-uuid\"}"))));

            // Phase five: the cast form end-to-end — the six non-map `params`
            // bodies `fixtures/profiles/scalars.json`'s `cast_errors` array
            // carries (`ScalarCases.CastBodies`, the same literals), each posted
            // to `classified_delete`, one of the ten `ContainsKey` handlers
            // whose hard `(OSDMap)` cast (`UserProfilesHandlers.cs` 144, after
            // the check at 137) throws when `params` is present but not a map.
            // The server's catch (BaseHttpServer.cs 1471-1477) wraps the throw
            // in the `-32604` envelope; recording the whole reply is the point:
            // the Rust test replays these steps and compares the pin's bytes
            // instead of a string it formats from its own reading of the catch,
            // so a wrong wrapper wording, another code, and a message the
            // handler altered all fail on the recorded bytes. Every body fails
            // before the store is reached, so no step here carries a
            // wall-clock stamp.
            foreach ((string label, string body) in ScalarCases.CastBodies)
            {
                // The member's own JSON text, what a request envelope carries:
                // the body minus its wrapper on both ends, the same extraction
                // `ScalarCases.CastErrorRows` records beside it.
                string literal = body["{\"params\":".Length..^1];
                steps.Add(ServiceCases.Post(client, port, ServiceCases.case_body(
                    $"cast params {label}",
                    ServiceCases.Rpc("classified_delete", literal))));
            }
        }
        finally
        {
            server.Stop();
        }

        var json = JsonSerializer.Serialize(
            new { pin, backend = "sqlite", steps },
            new JsonSerializerOptions { WriteIndented = true }).ReplaceLineEndings("\n") + "\n";
        if (action == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (action != "verify" || File.ReadAllText(path).ReplaceLineEndings("\n") != json)
            throw new InvalidOperationException("user profiles trust observations differ");
        ServiceCases.TryDelete(file);
        ServiceCases.TryDelete(accounts);
        Console.WriteLine("profiles: " + steps.Count + " trust steps recorded on sqlite");
        return 0;
    }

    static string Rpc(string json) =>
        "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"picks_update\",\"params\":" + json + "}";

    /// <summary>
    /// One write whose top-level object carries the caller keys the dispatch
    /// places, so a reader that took the body's value over the dispatch's would
    /// answer differently on every one of them.
    /// </summary>
    static string Forged(string keys) =>
        "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"picks_update\",\"params\":" + Write
        + "," + keys + "}";
}