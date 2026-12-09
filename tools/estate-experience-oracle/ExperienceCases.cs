// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Net;
using MySqlConnector;
using Nini.Config;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Server.Handlers.Experience;
using OpenSim.Services.ExperienceService;

// POST /experience against ExperienceService on MySQL, the only store the pin
// has. The three experience tables are emptied before the run.
static class ExperienceCases
{
    const string AgentA = "11111111-1111-4111-8111-111111111111";
    const string AgentB = "22222222-2222-4222-8222-222222222222";
    const string GroupA = "33333333-3333-4333-8333-333333333333";
    const string GroupB = "44444444-4444-4444-8444-444444444444";
    const string Logo = "55555555-5555-4555-8555-555555555555";
    const string First = "66666666-6666-4666-8666-666666666666";
    const string Second = "77777777-7777-4777-8777-777777777777";
    const string Third = "88888888-8888-4888-8888-888888888888";
    const string Missing = "99999999-9999-4999-8999-999999999999";

    public static int Run(string action, string pin, uint port, string path)
    {
        string ado = Environment.GetEnvironmentVariable("FERROAN_EXPERIENCE_ADO_MYSQL") ?? "";
        if (ado.Length == 0)
            throw new InvalidOperationException("missing ADO connection for mysql");

        var config = new IniConfigSource();
        var section = config.AddConfig("ExperienceService");
        section.Set("LocalServiceModule", "OpenSim.Services.ExperienceService.dll:ExperienceService");
        section.Set("StorageProvider", typeof(OpenSim.Data.MySQL.MySqlExperienceData).Assembly.Location);
        section.Set("ConnectionString", ado);
        // The store constructor runs the Experience migration.
        var service = new ExperienceService(config);
        using (var db = new MySqlConnection(ado))
        {
            db.Open();
            foreach (var table in new[] { "experiences", "experience_permissions", "experience_kv" })
            {
                using var cmd = new MySqlCommand("DELETE FROM " + table, db);
                cmd.ExecuteNonQuery();
            }
        }

        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        server.AddStreamHandler(new ExperienceServerPostHandler(service, ServiceAuth.Create(config, "ExperienceService")));
        server.Start(false, false);
        using var steps = new Steps(port);
        void Post(string label, string body, bool shard = false) => steps.Send(label, "POST", "/experience", body, shard);
        string Info(string id, string owner, string group, string name, string extra = "") =>
            "METHOD=updateexperienceinfo&public_id=" + id + "&owner_id=" + owner + "&group_id=" + group
            + "&name=" + name + "&description=A%20fixture&logo=" + Logo
            + "&marketplace=&slurl=secondlife%3A%2F%2Fgrid%2Fregion&maturity=13&properties=4" + extra;
        string Kv(string rest) => "METHOD=accesskvdatabase&EXPERIENCE=" + First + "&" + rest;
        try
        {
            Post("empty body", "");
            Post("missing method", "agent_id=" + AgentA);
            Post("unknown method", "METHOD=nope");
            Post("infos none", "METHOD=getexperienceinfos");
            Post("infos missing", "METHOD=getexperienceinfos&id_0=" + Missing);
            Post("update first", Info(First, AgentA, GroupA, "Fixture%20Quest"));
            Post("update second", Info(Second, AgentA, GroupB, "Other%20Quest"));
            Post("update third", Info(Third, AgentB, GroupA, "Third%20Trail", "&maturity=21&properties=64"));
            Post("update partial", "METHOD=updateexperienceinfo&public_id=" + Missing);
            Post("update no id", "METHOD=updateexperienceinfo&name=x");
            Post("update bad owner", "METHOD=updateexperienceinfo&public_id=" + Missing + "&owner_id=nope");
            Post("update bad maturity", "METHOD=updateexperienceinfo&public_id=" + Missing + "&maturity=high");
            Post("update long name", Info(Missing, AgentA, GroupA, new string('n', 43)));
            Post("infos two", "METHOD=getexperienceinfos&id_0=" + First + "&id_1=" + Second);
            Post("infos stop at bad", "METHOD=getexperienceinfos&id_0=" + First + "&id_1=nope&id_2=" + Second);
            Post("infos partial", "METHOD=getexperienceinfos&id_0=" + Missing);
            Post("find", "METHOD=findexperiences&SEARCH=Quest");
            Post("find case", "METHOD=findexperiences&SEARCH=quest");
            Post("find wildcard", "METHOD=findexperiences&SEARCH=%25");
            Post("find underscore", "METHOD=findexperiences&SEARCH=Fixture_Quest");
            Post("find empty", "METHOD=findexperiences&SEARCH=");
            Post("find none", "METHOD=findexperiences&SEARCH=zzz");
            Post("find missing", "METHOD=findexperiences");
            Post("agent", "METHOD=getagentexperiences&AGENT=" + AgentA);
            Post("agent none", "METHOD=getagentexperiences&AGENT=" + Missing);
            Post("agent bad", "METHOD=getagentexperiences&AGENT=nope");
            Post("agent missing", "METHOD=getagentexperiences");
            Post("group", "METHOD=getgroupexperiences&GROUP=" + GroupA);
            Post("group bad", "METHOD=getgroupexperiences&GROUP=nope");
            Post("groups", "METHOD=getexperiencesforgroups&id_0=" + GroupA + "&id_1=" + GroupB);
            Post("groups none", "METHOD=getexperiencesforgroups");

            Post("permissions empty", "METHOD=getpermissions&agent_id=" + AgentA);
            Post("allow first", "METHOD=updatepermission&agent_id=" + AgentA + "&experience=" + First + "&permission=allow");
            Post("block second", "METHOD=updatepermission&agent_id=" + AgentA + "&experience=" + Second + "&permission=block");
            Post("allow again", "METHOD=updatepermission&agent_id=" + AgentA + "&experience=" + First + "&permission=allow");
            Post("permissions", "METHOD=getpermissions&agent_id=" + AgentA);
            Post("forget second", "METHOD=updatepermission&agent_id=" + AgentA + "&experience=" + Second + "&permission=forget");
            Post("forget again", "METHOD=updatepermission&agent_id=" + AgentA + "&experience=" + Second + "&permission=forget");
            Post("permission case", "METHOD=updatepermission&agent_id=" + AgentA + "&experience=" + Third + "&permission=Allow");
            Post("permissions after", "METHOD=getpermissions&agent_id=" + AgentA);
            Post("permission bad agent", "METHOD=updatepermission&agent_id=nope&experience=" + First + "&permission=allow");
            Post("permission missing", "METHOD=updatepermission&agent_id=" + AgentA + "&experience=" + First);
            Post("permissions bad", "METHOD=getpermissions&agent_id=nope");

            Post("kv get missing", Kv("ACTION=GET&KEY=alpha"));
            Post("kv create", Kv("ACTION=CREATE&KEY=alpha&VALUE=one"));
            Post("kv create again", Kv("ACTION=CREATE&KEY=alpha&VALUE=two"));
            Post("kv create beta", Kv("ACTION=CREATE&KEY=beta&VALUE=%C3%A9t%C3%A9"));
            Post("kv create empty value", Kv("ACTION=CREATE&KEY=gamma&VALUE="));
            Post("kv create wide key", Kv("ACTION=CREATE&KEY=%D0%BA%D0%BB%D1%8E%D1%87&VALUE=x"));
            Post("kv get", Kv("ACTION=GET&KEY=alpha"));
            Post("kv get case", Kv("ACTION=GET&KEY=ALPHA"));
            Post("kv get beta", Kv("ACTION=GET&KEY=beta"));
            Post("kv update", Kv("ACTION=UPDATE&KEY=alpha&VALUE=two&CHECK=FALSE"));
            Post("kv update mismatch", Kv("ACTION=UPDATE&KEY=alpha&VALUE=three&CHECK=TRUE&ORIGINAL=one"));
            Post("kv update checked", Kv("ACTION=UPDATE&KEY=alpha&VALUE=three&CHECK=TRUE&ORIGINAL=two"));
            Post("kv update check lower", Kv("ACTION=UPDATE&KEY=alpha&VALUE=four&CHECK=true"));
            Post("kv update no original", Kv("ACTION=UPDATE&KEY=alpha&VALUE=four&CHECK=TRUE"));
            Post("kv update missing", Kv("ACTION=UPDATE&KEY=delta&VALUE=x&CHECK=FALSE"));
            Post("kv update no check", Kv("ACTION=UPDATE&KEY=alpha&VALUE=x"));
            Post("kv count", Kv("ACTION=COUNT"));
            Post("kv size", Kv("ACTION=SIZE"));
            Post("kv keys", Kv("ACTION=GETKEYS&START=0&COUNT=10"));
            Post("kv keys window", Kv("ACTION=GETKEYS&START=1&COUNT=1"));
            Post("kv keys bad", Kv("ACTION=GETKEYS&START=x&COUNT=1"));
            Post("kv keys negative", Kv("ACTION=GETKEYS&START=-1&COUNT=1"));
            Post("kv keys missing", Kv("ACTION=GETKEYS&START=0"));
            Post("kv delete", Kv("ACTION=DELETE&KEY=beta"));
            Post("kv delete again", Kv("ACTION=DELETE&KEY=beta"));
            Post("kv unknown action", Kv("ACTION=PURGE"));
            Post("kv no action", Kv("KEY=alpha"));
            Post("kv bad experience", "METHOD=accesskvdatabase&EXPERIENCE=nope&ACTION=COUNT");
            Post("kv other experience", "METHOD=accesskvdatabase&EXPERIENCE=" + Second + "&ACTION=GET&KEY=alpha");
            Post("kv count after", Kv("ACTION=COUNT"));
            Post("kv size after", Kv("ACTION=SIZE"));
            steps.Send("get method", "GET", "/experience");
            steps.Send("put method", "PUT", "/experience", "METHOD=getagentexperiences");
            steps.Send("prefix path", "POST", "/experiencex", "METHOD=getagentexperiences&AGENT=" + AgentA);
            Post("list method", "METHOD[]=getagentexperiences&AGENT=" + AgentA);
            Post("list agent", "METHOD=getagentexperiences&AGENT[]=" + AgentA);
            Post("shard", "METHOD=getagentexperiences&AGENT=" + AgentA, true);
        }
        finally
        {
            server.Stop();
        }
        return Steps.Finish(action, path, "experience", new { pin, backend = "mysql", steps = steps.All }, steps.All.Count, "mysql");
    }
}
