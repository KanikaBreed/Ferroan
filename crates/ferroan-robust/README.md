# ferroan-robust

The grid-services process. This build serves the asset, user-account, user-alias, avatar, Presence, agent-preferences, estate, Experience, friends, inventory, grid and mute-list routes whose ini sections are present. An ini with only `[AssetService]` still serves assets. `[AgentPreferencesService]` serves `POST /agentprefs`, `[FriendsService]` serves `POST /friends` and `[MuteListService]` serves `POST /mutelist`, each when that section is present. The database must already be at the AgentPrefs migration version. This program does not migrate it. `EstateDataRobustConnector` (`GET` and `POST /estates`, SQLite, MySQL or PostgreSQL) and `ExperienceServiceConnector` (`POST /experience`, MySQL only) are served only when `[ServiceList]` or `[Startup] ServiceConnectors` names them, or, with neither list, when `[EstateService]` or `[ExperienceService]` is present. The shipped grid ini has both sections and comments both connectors out, so neither is served there. `XInventoryInConnector` (`POST /xinventory`) is gated the same way and the shipped grid ini lists it, so that ini does serve the route; an ini that carries a list without the line does not, and an ini with no list at all serves it from `[InventoryService]` alone. An inventory database must already be an XInventoryStore at SQLite version 3, the only backend the inventory service's reads and writes have, so wherever the connector is served a MySQL or PostgreSQL `[DatabaseService]` refuses to start; P1.5b and P1.5c are those two. `LLLoginServiceInConnector` (`[LoginService]`) gates the same way, and the process refuses an ini that enables it: the native login service is the next part of the row (P1.13b), and where the pin's Robust survives a connector whose module will not load, this build refuses startup instead, naming the module. `tests/startup_gate.rs` drives that wiring: it spawns the process in a temporary working directory whose ini the loader's defaults pick up, over a selecting ini, a bare `[Network]` ini and one whose section carries no module, and asserts the refusal text, the no-sections error naming LoginService beside the other sections, and the `LoginSetup::open` validation error, each at exit code 1. The gate runs before any bind or database open, and the test's wait runs against a deadline, so a gate that misfires fails rather than hangs.

## Overview

The grid-services process. This build serves each of `[PresenceService]`, `[AssetService]`, `[UserAccountService]`, `[UserAliasService]`, `[AuthenticationService]`, `[AvatarService]`, `[AuthorizationService]`, `[AgentPreferencesService]`, `[FriendsService]`, `[GridService]` and `[MuteListService]` when that section is present, on `[Network] port`. `[InventoryService]` is the exception: it serves `POST /xinventory` only when `[ServiceList]` or `[Startup] ServiceConnectors` names `OpenSim.Server.Handlers.dll:XInventoryInConnector`, or, with neither list, when the section is present. Neither new store is migrated: a friends database must already be a FriendsStore, SQLite version 2, MySQL version 4 or PostgreSQL version 3, a mute-list one a MuteListStore, version 1, 1 or 2, and an inventory one an XInventoryStore, SQLite version 3, the only backend the inventory service's reads and writes have, so MySQL and PostgreSQL refuse there until P1.5b and P1.5c; the sections' keys are the services' own, recorded in [crates/ferroan-services/README.md](../ferroan-services/README.md). `[Network] bind_ip_address` chooses the listen address; empty means `0.0.0.0`, the same default as Tranquillity with that key unset.

For `[BakedTextureService]`, a connector list must select `OpenSim.Server.Handlers.dll:XBakesConnector` on the listener port. A section-only ini enables the service directly. The authenticated remote console then provides `delete bakes <ID>`.

When `[ServiceList]` or `[Startup] ServiceConnectors` names `OpenSim.Server.Handlers.dll:AppearanceServerConnector`, or a section-only ini contains `[AppearanceService]`, `GET /texture` is served on the connector port when that port is set and is not 0 or `[Network] port`, and on the network listener otherwise. The appearance section selects the avatar and asset modules and falls back to the grid modules. A stock asset module can read another section through `Section@OpenSim.Services.AssetService.dll:AssetService`, including when appearance inherits that grid module. An unsupported module refuses startup.

Authorization opens no database.

## Details

The baked-texture cache uses `[BakedTextureService] LocalServiceModule = OpenSim.Server.Handlers.dll:XBakes` and requires `BaseDirectory`. In an ini with a connector list, enable `OpenSim.Server.Handlers.dll:XBakesConnector` on the process's `[Network] port`. In a section-only ini, the service section enables it. Regions set `[XBakes] URL` to the service URL. The authenticated remote console advertises `delete bakes <ID>` while the cache is enabled.

The viewer bake read uses `[AppearanceService] LocalServiceModule = OpenSim.Services.AvatarService.dll:AppearanceService`. It also needs `[AvatarService]` and `[AssetService]`. In an ini with a connector list, enable `OpenSim.Server.Handlers.dll:AppearanceServerConnector`. A section-only ini enables `[AppearanceService]` directly. The example grid file leaves that connector commented out, so the section alone does not publish the route. A connector port of 0, or the same port as `[Network] port`, serves `GET /texture` on the network listener. Any other port is its own listener, and the route is not mounted on the network listener. The appearance section's `AvatarService` and `AssetService` select the modules. An empty value uses that service's `LocalServiceModule`. The same module string uses the service this process already opened, except a stock class that names another section. That section is opened even when appearance inherits the grid module unchanged. `Section@OpenSim.Services.AssetService.dll:AssetService` opens the stock asset store named by that section. Any other module refuses to start.

The grid service section looks like:

```ini
[GridService]
    LocalServiceModule = "OpenSim.Services.GridService.dll:GridService"
    StorageProvider = "OpenSim.Data.Null.dll"
    ConnectionString = "!static"
    Realm = "regions"
    DefaultRegionFlags = "DefaultRegion"
```

`POST /grid` is served on `[Network] port` when `[GridService]` is present. `LocalServiceModule` must be `GridService`, `OpenSim.Services.GridService.dll` or `OpenSim.Services.GridService.dll:GridService`, and `StorageProvider` must be the Null or the MySQL regions plugin; anything else refuses the start, and the process exits with it. The pin's `GridServiceBase` loads any `IRegionData` plugin (`GridServiceBase.cs` 74) and the pin has three of them, Null, MySQL and PostgreSQL, with no SQLite one, so a `StorageProvider` naming the PostgreSQL regions store this crate already ships is a configuration the pin serves and this opener does not wire; the shipped grid ini carries that spelling commented out under `[DatabaseService]`, with the MySQL line live. `StorageProvider` and `ConnectionString` fall through to `[DatabaseService]` when the section does not name them. On Null the connection string only decides the instance: `"!static"` keeps the process's own map and every other value joins the process instance. On MySQL it is required, and `Realm` names the table the provider reads and writes, defaulting to `regions`. Every registration composes `DefaultRegionFlags`, the `Region_<name>` flag line or the `Region_<id>` line the pin falls back to when the name has none, and `RegionOnline`; `DeleteOnUnregister` (default true) and `AllowDuplicateNames` (default false) read the pin's `GetBoolean` set, and a value outside it refuses the open the way the pin's throw refuses its service start. A configured `AuthenticationService` refuses, because this build loads no authentication plugin, and so do an `AuthType` other than `None` or `TrustedGridAuthentication` — read over `[Network]` then this section, the latter overwriting, as `Util.GetConfigVarFromSections` does. An empty `AuthType` is the one exception and does not refuse: Nini stores `""` for a present empty key and the latter section overwrites with it, but the pin's `ServiceAuth.cs` 51-63 switch has no default arm, so it installs no authenticator for `""` exactly as it does for `None`. The boolean keys are the opposite, the pin's `GetBoolean` throwing on the empty value, so an `https_main` that is true, or that the pin's `GetBoolean` would not answer, the empty value included, refuses. `https_main` is read from `[Network]` alone, the one section the pin's only read of the key names (`GridHttpServerFactory.cs` 41, 51), so a `[GridService]` value does not refuse it; the refusal is this build's HTTP-only limit, which the crate's other service openers carry too. The shard header answers 403 unless `AllowllHTTPRequestIn` is true in this section or in `[Network]`, the section overwriting the latter as `Util.GetConfigVarFromSections` does, and a body past `http.query-bytes` is 413 with that id's readout; the pin reads any size. The five served methods, the refusal order and the flag-spec edges are the services' own, recorded in [crates/ferroan-services/README.md](../ferroan-services/README.md).

```sh
ferroan-robust [--inimaster FILE] [--inifile FILE] [--inidirectory DIR]
```

`--inimaster` defaults to `OpenSim.Server.GridServer.ini` in the working directory. Repeat `--inifile` for extra files. `--inidirectory` defaults to `config` and is skipped when that directory is absent. Loading follows `GridServerConfigSource` at Tranquillity `713857f10b8e91a639a967d4354a4682b080793c`.

The process listens on `[Network] bind_ip_address` and `[Network] port`; an empty bind address defaults to `0.0.0.0`. Every accepted socket has `TCP_NODELAY` set. The live harness sets loopback explicitly. The asset section needs:

```ini
[AssetService]
    LocalServiceModule = "OpenSim.Services.AssetService.dll:AssetService"
    StorageProvider = "OpenSim.Data.SQLite.dll"
    ConnectionString = "Data Source=/path/to/AssetStore.db;Version=3"
```

`StorageProvider` and `ConnectionString` fall through to `[DatabaseService]` when the service section leaves them empty. An asset file must already be a Tranquillity SQLite database at AssetStore version 6. A user-account file must already be at UserAccount version 4. This program does not create either file and does not migrate it.

`LocalServiceModule = OpenSim.Services.AssetService.dll:XAssetService` selects the XAsset plugins on MySQL or PostgreSQL. SQLite is refused. `ChainedServiceModule = OpenSim.Services.AssetService.dll:AssetService` reads the ordinary asset tables on that same connection string. This module does not seed `DefaultAssetLoader`. `cargo xtask live assets --backend xasset --db mysql` and `--db pgsql` compare that service with C# and print `assets: match`. Both sides delete only the meta row and leave the data row.

User accounts use the same shape:

```ini
[UserAccountService]
    LocalServiceModule = "OpenSim.Services.UserAccountService.dll:UserAccountService"
    StorageProvider = "OpenSim.Data.SQLite.dll"
    ConnectionString = "Data Source=/path/to/UserAccount.db;Version=3"
    AllowCreateUser = false
    AllowSetAccount = false
```

`AllowCreateUser` and `AllowSetAccount` default to false. `POST /accounts` is the user-account handler. `POST /useralias` is served when `[UserAliasService]` is present and the alias table already exists. The pin ships that table for MySQL only, so a SQLite alias section refuses to start until the table is created. MySQL and PostgreSQL account stores wait for P1.A1.

`DefaultAssetLoader = OpenSim.Framework.AssetLoader.Filesystem.dll` with `AssetLoaderArgs` set to an `AssetSets.xml` path seeds that library before the listener opens. Matching SHA1 bytes are left in place. An empty `DefaultAssetLoader` loads nothing, and `AssetLoaderEnabled = false` skips the load. The harness serve copy leaves the loader off after the seed. Point a region's `[AssetService] AssetServerURI` at `http://127.0.0.1:<port>`. HTTPS and `AuthType = BasicHttpAuthentication` refuse to start.

The in-process inventory library is `ferroan_services::library` (Q28f moved the loader here from `ferroan-region`, unchanged). C# Robust's login loads `[LoginService] LibraryService` in process, and the service reads `[LibraryService] LibraryName` and `DefaultLibrary` (`LibraryService.cs:90-94`); this process can load the same tree for that login, and P1.13 is its consumer. No route serves the library, and `cargo xtask library compare` checks the tree against the pin's `GetAllFolders` and `GetMultipleItems`. `tests/library_usable.rs` walks that config-to-loader path from this crate's own dependency graph over a small inline tree.

The [Linux live workflow](../../.github/workflows/live.yml) points a C# region at this program during the asset comparison and persistent asset checks. The maintainer's Firestorm G0 evidence is recorded in [TASKS.md](../../TASKS.md). An Aurora viewer check is still pending.
