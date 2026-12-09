# Profiles oracle

A .NET 10 console program that runs the pinned `UserProfilesConnector`,
`UserProfilesService` and the three `UserProfilesData` plugins. Rust tests
compare those replies and rows. The program is a C# exception in
[D13](../../docs/DECISIONS.md): it has to run Tranquillity's own types and its
own HTTP server. Nothing from that checkout is copied into this repository.

`OpenMetaverse` is a NuGet package at this revision with no source in the pin,
so `OSD.SerializeMembers`, `OSD.DeserializeMembers`, `OSDParser.SerializeJsonString`
and the LitJson reader are read here only by running them. That is what
[`fixtures/profiles/service.json`](../../fixtures/profiles/service.json) holds.

## Commands

The build needs the .NET SDK and a task-owned clone of the pin
(`FERROAN_REF`, prepared by `oracle_reference::prepare`). Build products go
under `.scratch/profiles-oracle/`, never into the reference checkout.

```sh
dotnet build tools/profiles-oracle/ProfilesOracle.csproj -c Release \
  -p:FerroanRef="$FERROAN_REF" -p:UseArtifactsOutput=true \
  -p:ArtifactsPath=.scratch/profiles-oracle/artifacts \
  -p:GeneratePackageOnBuild=false -p:ContinuousIntegrationBuild=true \
  -p:UseSharedCompilation=false -p:NBGV_SetCloudBuildVersionVars=false
```

`NBGV_SetCloudBuildVersionVars=false` and `ContinuousIntegrationBuild=true`
are the CI shield the other oracles use; a shallow clone cannot satisfy
Nerdbank.GitVersioning's version-height walk without them, so the task clone
must carry enough history.

```sh
# The OSD member forms of the six model classes, printed as JSON.
dotnet .scratch/profiles-oracle/artifacts/bin/ProfilesOracle/release/ProfilesOracle.dll members
```

`members` writes one JSON object. For each class it gives `serialized` (the
`OSD.SerializeMembers` text), `types` (each key's `OSDType`), `round_trip`
(the same map deserialized into a fresh instance and serialized again) and
`same`. It also runs every class at its C# defaults, which is how the
serializer's dropping of default values is observed.

```sh
# One IProfilesData call against a database Tranquillity already migrated.
FERROAN_PROFILES_BACKEND=sqlite FERROAN_PROFILES_ADO='Data Source=/tmp/x.db;Version=3;' \
  dotnet .../ProfilesOracle.dll get < input.json
```

`get` and `store` read one JSON object on stdin and write one on stdout.
`FERROAN_PROFILES_BACKEND` is `sqlite`, `mysql` or `postgres`; the connection
string stays in the environment and is never printed.

```sh
# The HTTP sequence: a real BaseHttpServer with the real connector on it.
dotnet .../ProfilesOracle.dll service generate <pin> <port> fixtures/profiles/service.json
dotnet .../ProfilesOracle.dll service verify   <pin> <port> fixtures/profiles/service.json
```

`service`, `service-mysql` and `service-postgres` take
`generate|verify <pin> <port> <fixture>`. The oracle starts
`BaseHttpServer` on loopback, builds a `UserProfilesConnector` from an INI
section, and POSTs each case to `/` with `Content-Type: application/json-rpc`
sent the way `WebUtil.MakeGridRequest` sends it. `generate` writes the fixture;
`verify` fails when a fresh capture differs from the committed file. The
MySQL and PostgreSQL modes need the containers `cargo xtask schema servers`
resets and the `FERROAN_PROFILES_ADO_MYSQL` / `FERROAN_PROFILES_ADO_POSTGRES`
connection strings; they clear the six tables first.

## What the capture decides

The connector registers eighteen names and the handlers read the request map
by reflection over the C# field names, so the fixture is the only record of
which name is which, which key a field carries and which values the serializer
drops. Three points it settles that no reading of the source can:

- `HandleJsonRpcRequests` copies `id` out of the request before it tests
  `jsonrpc`, so a reply opens `{"id":...,"jsonrpc":"2.0",...}`.
- `SerializeJsonString` leaves out a member whose value is false, 0, the empty
  string, the zero UUID or the undef, which is why a default model answers
  `{}` and a written pick loses `TopPick` on SQLite.
- `BaseHttpServer` compares the raw `Content-Type` header against
  `application/json-rpc` exactly, so a charset suffix and `application/json`
  are both a 404. The two cases are in the fixture.

## Pending

The `cargo xtask profiles service` command that builds this and compares the
Rust service with a fresh capture is not written yet, and the Rust service it
would compare against does not exist. See [docs/found/Q34.md](../../docs/found/Q34.md).