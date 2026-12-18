// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Build and run `tools/asset-oracle` against the pinned Tranquillity checkout.
//! Build output goes under `.scratch/`, never into the checkout.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub fn generate(fixture_dir: Option<PathBuf>) -> ExitCode {
    run(true, fixture_dir)
}

pub fn verify(fixture_dir: Option<PathBuf>) -> ExitCode {
    run(false, fixture_dir)
}

pub(crate) struct PluginCross {
    label: &'static str,
    artifacts: &'static str,
    project: &'static str,
    dll: &'static str,
    oracle_env: &'static str,
    ado_prefix: &'static str,
}

const ASSET_CROSS: PluginCross = PluginCross {
    label: "asset",
    artifacts: ".scratch/asset-oracle/artifacts",
    project: "tools/asset-oracle/AssetOracle.csproj",
    dll: "bin/AssetOracle/release/AssetOracle.dll",
    oracle_env: "FERROAN_ASSET_ORACLE",
    ado_prefix: "FERROAN_ASSET_ADO",
};

const GRIDUSER_CROSS: PluginCross = PluginCross {
    label: "griduser",
    artifacts: ".scratch/griduser-oracle/artifacts",
    project: "tools/griduser-oracle/GridUserOracle.csproj",
    dll: "bin/GridUserOracle/release/GridUserOracle.dll",
    oracle_env: "FERROAN_GRIDUSER_ORACLE",
    ado_prefix: "FERROAN_GRIDUSER_ADO",
};

const AVATAR_CROSS: PluginCross = PluginCross {
    label: "avatar",
    artifacts: ".scratch/avatar-oracle/artifacts",
    project: "tools/avatar-oracle/AvatarOracle.csproj",
    dll: "bin/AvatarOracle/release/AvatarOracle.dll",
    oracle_env: "FERROAN_AVATAR_ORACLE",
    ado_prefix: "FERROAN_AVATAR_ADO",
};

const APPEARANCE_CROSS: PluginCross = PluginCross {
    label: "appearance",
    artifacts: ".scratch/appearance-oracle/artifacts",
    project: "tools/appearance-oracle/AppearanceOracle.csproj",
    dll: "bin/AppearanceOracle/release/AppearanceOracle.dll",
    oracle_env: "FERROAN_APPEARANCE_ORACLE",
    ado_prefix: "FERROAN_APPEARANCE_ADO",
};

const PRESENCE_CROSS: PluginCross = PluginCross {
    label: "presence",
    artifacts: ".scratch/presence-oracle/artifacts",
    project: "tools/presence-oracle/PresenceOracle.csproj",
    dll: "bin/PresenceOracle/release/PresenceOracle.dll",
    oracle_env: "FERROAN_PRESENCE_ORACLE",
    ado_prefix: "FERROAN_PRESENCE_ADO",
};

const GRID_CROSS: PluginCross = PluginCross {
    label: "grid",
    artifacts: ".scratch/grid-oracle/artifacts",
    project: "tools/grid-oracle/GridOracle.csproj",
    dll: "bin/GridOracle/release/GridOracle.dll",
    oracle_env: "FERROAN_REGIONS_ORACLE",
    ado_prefix: "FERROAN_REGIONS_ADO",
};

const AGENTPREFS_CROSS: PluginCross = PluginCross {
    label: "agentprefs",
    artifacts: ".scratch/agentprefs-oracle/artifacts",
    project: "tools/agentprefs-oracle/AgentPrefsOracle.csproj",
    dll: "bin/AgentPrefsOracle/release/AgentPrefsOracle.dll",
    oracle_env: "FERROAN_AGENTPREFS_ORACLE",
    ado_prefix: "FERROAN_AGENTPREFS_ADO",
};

const PROFILES_CROSS: PluginCross = PluginCross {
    label: "profiles",
    artifacts: ".scratch/profiles-oracle/artifacts",
    project: "tools/profiles-oracle/ProfilesOracle.csproj",
    dll: "bin/ProfilesOracle/release/ProfilesOracle.dll",
    oracle_env: "FERROAN_PROFILES_ORACLE",
    ado_prefix: "FERROAN_PROFILES_ADO",
};

const ESTATE_SERVICE: PluginCross = PluginCross {
    label: "estate-service",
    artifacts: ".scratch/estate-experience-oracle/artifacts",
    project: "tools/estate-experience-oracle/EstateExperienceOracle.csproj",
    dll: "bin/EstateExperienceOracle/release/EstateExperienceOracle.dll",
    oracle_env: "FERROAN_ESTATE_SERVICE_ORACLE",
    ado_prefix: "FERROAN_ESTATE_ADO",
};

const EXPERIENCE_SERVICE: PluginCross = PluginCross {
    label: "experience",
    ..ESTATE_SERVICE
};
/// Rust writes `regions` rows and the pinned MySQL plugin reads them, then the
/// reverse, in the default `regions` realm and in a configured one. The C#
/// constructor runs the `GridStore` migration.
///
/// The two connection strings default to the containers
/// `cargo xtask schema servers` uses. A value already in the environment wins,
/// so a machine whose canonical MySQL port belongs to another run can point
/// this one at its own container.
pub fn grid_mysql_cross() -> ExitCode {
    let root = crate::repo_root();
    let (dll, _) = match build_plugin_oracle(&GRID_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("FERROAN_REGIONS_CROSS", "1")
        .env(GRID_CROSS.oracle_env, &dll);
    for (name, default) in [
        (
            "FERROAN_MYSQL_URL",
            "mysql://ferroan:ferroan@127.0.0.1:13306/ferroan?ssl-mode=disabled",
        ),
        (
            &format!("{}_MYSQL", GRID_CROSS.ado_prefix),
            "Server=127.0.0.1;Port=13306;Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false",
        ),
    ] {
        if env::var_os(name).is_none() {
            command.env(name, default);
        }
    }
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--lib",
        "mysql_regions_plugins_cross_read",
        "--",
        "--nocapture",
    ]);
    println!("$ cargo test -p ferroan-services --lib mysql_regions_plugins_cross_read");
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("grid: cross-read exited with {status}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("grid: could not run cargo: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Record or verify the `POST /grid` replies of the pinned `GridService` and
/// `GridServerPostHandler` on the Null and MySQL providers, the grid info
/// surface of the pinned `GridInfoHandlers`, then replay the recorded replies
/// through the Rust handler and the Rust status router.
///
/// The MySQL connection string defaults to the containers
/// `cargo xtask schema servers` uses; a value already in the environment wins.
/// The C# constructor runs the `GridStore` migration and the fixture's
/// `grid_service` table follows the `regions` table once, so the oracle runs
/// before the Rust replay reads the same table.
pub fn grid_service(writing: bool) -> ExitCode {
    let root = crate::repo_root();
    let (dll, pin) = match build_plugin_oracle(&GRID_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let port = match crate::ports::alloc(crate::ports::Slot::RobustPrivate) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("grid: {error}");
            return ExitCode::FAILURE;
        }
    };
    let action = if writing { "generate" } else { "verify" };
    let fixtures = root.join("fixtures").join("grid");
    let ado = env::var("FERROAN_REGIONS_ADO_MYSQL").unwrap_or_else(|_| {
        "Server=127.0.0.1;Port=13306;Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false"
            .to_string()
    });

    for (mode, file) in [
        ("service", "service.json"),
        ("service-mysql", "service-mysql.json"),
    ] {
        let status = crate::dotnet_ci::command("dotnet")
            .arg(&dll)
            .env("FERROAN_REGIONS_ADO_MYSQL", &ado)
            .args([mode, action, &pin, &port.to_string()])
            .arg(fixtures.join(file))
            .status();
        if !matches!(status, Ok(status) if status.success()) {
            eprintln!("grid: {mode} service oracle failed: {status:?}");
            return ExitCode::FAILURE;
        }
    }

    // The `/grid` replay drives the recorded handler and console steps; the
    // `gridinfo.json` replay (written by both oracle runs above, backend
    // independent) drives the status router.
    for (package, target) in [
        ("ferroan-services", "grid_service"),
        ("ferroan-robust", "grid_info"),
    ] {
        let mut command = Command::new("cargo");
        command
            .current_dir(&root)
            .env("FERROAN_REGIONS_ADO_MYSQL", &ado)
            .args([
                "test",
                "--no-fail-fast",
                "-p",
                package,
                "--test",
                target,
                "--",
                "--nocapture",
            ]);
        println!("$ cargo test --no-fail-fast -p {package} --test {target}");
        match command.status() {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!("grid: {package} {target} replay exited with {status}");
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("grid: could not run cargo: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

/// The same cross-read against the pinned PostgreSQL plugin: Rust writes
/// `regions` rows and the plugin reads them, then the reverse, in the default
/// `regions` realm and in a configured one. The C# constructor runs the
/// `GridStore` migration.
///
/// The two connection strings default to the containers
/// `cargo xtask schema servers` uses. A value already in the environment wins,
/// so a machine whose canonical PostgreSQL port belongs to another run can
/// point this one at its own container.
///
/// After the cross-read the same task runs the two database-bound tests that
/// need the database but nothing the plugin wrote, the way `inventory cross
/// postgres` runs its three further tests. They read the `regions` table the
/// plugin's constructor migrates, so they run after it and not beside it.
pub fn grid_postgres_cross() -> ExitCode {
    let root = crate::repo_root();
    let (dll, _) = match build_plugin_oracle(&GRID_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    if !run_regions(&root, &dll, &["postgres_regions_plugins_cross_read"]) {
        return ExitCode::FAILURE;
    }
    if !run_regions(
        &root,
        &dll,
        &[
            "postgres_regions_lookup_bound_refuses_the_extra_row",
            "postgres_regions_store_of_an_empty_field_list_writes_nothing",
        ],
    ) {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// One selection of the PostgreSQL regions tests: a fresh `cargo test` carrying
/// the task's environment, so the cross-read finishes and migrates the table
/// before the two tests that read it start.
fn run_regions(root: &Path, dll: &Path, filters: &[&str]) -> bool {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("FERROAN_REGIONS_PG_CROSS", "1")
        .env(GRID_CROSS.oracle_env, dll);
    for (name, default) in [
        (
            "FERROAN_POSTGRES_URL",
            "postgres://ferroan:ferroan@127.0.0.1:15432/ferroan?sslmode=disable",
        ),
        (
            &format!("{}_POSTGRES", GRID_CROSS.ado_prefix),
            "Server=127.0.0.1;Port=15432;Database=ferroan;User Id=ferroan;Password=ferroan;SSL Mode=Disable;Pooling=false",
        ),
    ] {
        if env::var_os(name).is_none() {
            command.env(name, default);
        }
    }
    // The filters go after `--`: `cargo test` takes one test name of its own,
    // while libtest takes any number and runs the tests matching any of them.
    command.args(["test", "-p", "ferroan-services", "--lib", "--"]);
    command.args(filters);
    command.args(["--nocapture"]);
    println!(
        "$ cargo test -p ferroan-services --lib -- {} --nocapture",
        filters.join(" ")
    );
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("grid: {} exited with {status}", filters.join(" "));
            false
        }
        Err(error) => {
            eprintln!("grid: could not run cargo: {error}");
            false
        }
    }
}

const GROUPS_CROSS: PluginCross = PluginCross {
    label: "groups",
    artifacts: ".scratch/groups-oracle/artifacts",
    project: "tools/groups-oracle/GroupsOracle.csproj",
    dll: "bin/GroupsOracle/release/GroupsOracle.dll",
    oracle_env: "FERROAN_GROUPS_ORACLE",
    ado_prefix: "FERROAN_GROUPS_ADO",
};

/// Q28f's library oracle: no database and no HTTP, only the pinned
/// `LibraryService` tree over the shipped control file.
const LIBRARY_ORACLE: PluginCross = PluginCross {
    label: "library",
    artifacts: ".scratch/library-oracle/artifacts",
    project: "tools/library-oracle/LibraryOracle.csproj",
    dll: "bin/LibraryOracle/release/LibraryOracle.dll",
    oracle_env: "FERROAN_LIBRARY_ORACLE",
    ado_prefix: "FERROAN_LIBRARY_ADO",
};

/// The shipped library control file inside the prepared reference clone.
fn library_control(reference: &Path) -> PathBuf {
    reference.join(
        "OpenSim-Tranquillity/Source/OpenSim.Services.InventoryService/AppData/inventory/Libraries.xml",
    )
}

pub(crate) const INVENTORY_CROSS: PluginCross = PluginCross {
    label: "inventory",
    artifacts: ".scratch/inventory-oracle/artifacts",
    project: "tools/inventory-oracle/InventoryOracle.csproj",
    dll: "bin/InventoryOracle/release/InventoryOracle.dll",
    oracle_env: "FERROAN_INVENTORY_ORACLE",
    ado_prefix: "FERROAN_INVENTORY_ADO",
};

/// Both providers use the same disposable MySQL connection from the environment. The C# constructor runs the Presence migration.
pub fn presence_mysql_cross() -> ExitCode {
    run_plugin_cross(
        &PRESENCE_CROSS,
        "mysql_presence_plugins_cross_read",
        "FERROAN_PRESENCE_CROSS",
        false,
    )
}

/// Rust writes rows and the pinned C# plugins read them, then the reverse,
/// on SQLite, MySQL and PostgreSQL.
///
/// The local containers are the ones `cargo xtask schema servers` uses.
/// Connection strings stay in the child environment and are not printed.
pub fn cross() -> ExitCode {
    run_plugin_cross(
        &ASSET_CROSS,
        "csharp_and_rust_read_each_others_rows",
        "FERROAN_ASSET_CROSS",
        true,
    )
}

/// Rust writes `XAssetsMeta` / `XAssetsData` rows and the pinned XAsset plugins
/// read them, then the reverse, on MySQL and PostgreSQL.
pub fn xasset_cross() -> ExitCode {
    run_plugin_cross(
        &ASSET_CROSS,
        "xasset_plugins_cross_read",
        "FERROAN_XASSET_CROSS",
        true,
    )
}

/// Rust writes `fsassets` rows and the pinned FSAssets plugins read them, then
/// the reverse, on MySQL and PostgreSQL. No filesystem and no live harness.
pub fn fsassets_cross() -> ExitCode {
    run_plugin_cross(
        &ASSET_CROSS,
        "fsassets_plugins_cross_read",
        "FERROAN_FSASSET_CROSS",
        true,
    )
}

/// Rust and the pinned `GetFsData` read each other's FSAssets files.
/// No database and no live harness.
pub fn fsassets_files() -> ExitCode {
    run_plugin_cross(
        &ASSET_CROSS,
        "fsassets_files_cross_read",
        "FERROAN_FSASSET_FILES",
        false,
    )
}

/// Rust writes `GridUser` rows and the pinned grid-user plugins read them,
/// then the reverse, on SQLite, MySQL and PostgreSQL. No HTTP and no live harness.
pub fn griduser_cross() -> ExitCode {
    run_plugin_cross(
        &GRIDUSER_CROSS,
        "griduser_plugins_cross_read",
        "FERROAN_GRIDUSER_CROSS",
        true,
    )
}

/// One `POST /griduser` sequence against the pinned service, on a new SQLite
/// file. No MySQL, no PostgreSQL, and no live harness.
pub fn griduser_service() -> ExitCode {
    run_plugin_cross(
        &GRIDUSER_CROSS,
        "griduser_service_matches_the_pin",
        "FERROAN_GRIDUSER_SERVICE",
        false,
    )
}

/// Rust writes `Avatars` rows and the pinned avatar plugins read them, then
/// the reverse, on SQLite, MySQL and PostgreSQL. No HTTP and no live harness.
pub fn avatar_cross() -> ExitCode {
    run_plugin_cross(
        &AVATAR_CROSS,
        "avatar_plugins_cross_read",
        "FERROAN_AVATAR_CROSS",
        true,
    )
}

/// The pinned PostgreSQL provider migrates the database named in the environment.
pub fn presence_postgres_cross() -> ExitCode {
    run_plugin_cross(
        &PRESENCE_CROSS,
        "postgres_presence_plugins_cross_read",
        "FERROAN_PRESENCE_PG_CROSS",
        false,
    )
}

/// Record or check the pinned loopback HTTP responses for the five avatar forms.
pub fn avatar_service(writing: bool) -> ExitCode {
    service_http(
        &AVATAR_CROSS,
        writing,
        &[
            ("service", "service.json", None),
            (
                "service-mysql",
                "service-mysql.json",
                Some("FERROAN_AVATAR_ADO_MYSQL"),
            ),
        ],
    )
}

/// Record or verify the XBakes HTTP responses, directory contents and console output.
pub fn avatar_bakes(writing: bool) -> ExitCode {
    service_http(&AVATAR_CROSS, writing, &[("bakes", "bakes.json", None)])
}

/// Record or check the pinned connector's deferred-save forms (Q52): the
/// `AvatarServicesConnector` posts, through a recording handler in front of
/// the pinned Robust avatar service, so the fixture is the wire bytes the
/// connector emits, the replies the service gives and the rows it stores.
pub fn avatar_connector(writing: bool) -> ExitCode {
    service_http(
        &AVATAR_CROSS,
        writing,
        &[("connector", "connector.json", None)],
    )
}

/// Record or check the pinned viewer bake GET on SQLite.
pub fn appearance_service(writing: bool) -> ExitCode {
    service_http(
        &APPEARANCE_CROSS,
        writing,
        &[("service", "service.json", None)],
    )
}

pub fn presence_service(writing: bool) -> ExitCode {
    service_http(
        &PRESENCE_CROSS,
        writing,
        &[
            ("service", "service.json", None),
            (
                "service-postgres",
                "service-postgres.json",
                Some("FERROAN_PRESENCE_ADO_POSTGRES"),
            ),
        ],
    )
}

/// `POST /agentprefs` on SQLite, and on MySQL and PostgreSQL when their ADO strings are set.
pub fn agentprefs_service(writing: bool) -> ExitCode {
    service_http(
        &AGENTPREFS_CROSS,
        writing,
        &[
            ("service", "service.json", None),
            (
                "service-mysql",
                "service-mysql.json",
                Some("FERROAN_AGENTPREFS_ADO_MYSQL"),
            ),
            (
                "service-postgres",
                "service-postgres.json",
                Some("FERROAN_AGENTPREFS_ADO_POSTGRES"),
            ),
        ],
    )
}

/// Rust and the pinned plugins read each other's AgentPrefs rows on SQLite, MySQL and PostgreSQL.
pub fn agentprefs_cross() -> ExitCode {
    run_plugin_cross(
        &AGENTPREFS_CROSS,
        "agentprefs_plugins_cross_read",
        "FERROAN_AGENTPREFS_CROSS",
        true,
    )
}

/// `GET` and `POST /estates` against Pin10 on SQLite, and on MySQL and PostgreSQL when their ADO strings are set.
pub fn estate_service(writing: bool) -> ExitCode {
    service_http(
        &ESTATE_SERVICE,
        writing,
        &[
            ("estate", "service.json", None),
            (
                "estate-mysql",
                "service-mysql.json",
                Some("FERROAN_ESTATE_ADO_MYSQL"),
            ),
            (
                "estate-postgres",
                "service-postgres.json",
                Some("FERROAN_ESTATE_ADO_POSTGRES"),
            ),
        ],
    )
}

/// `POST /experience` against Pin10 on MySQL, the only experience store the pin has.
pub fn experience_service(writing: bool) -> ExitCode {
    service_http(
        &EXPERIENCE_SERVICE,
        writing,
        &[(
            "experience-mysql",
            "service-mysql.json",
            Some("FERROAN_EXPERIENCE_ADO_MYSQL"),
        )],
    )
}

/// Record or check the pinned region connector's forms, replies and parsed
/// answers (Q641, P5.51a): the `ExperienceServicesConnector` the region
/// loads, run through a recording handler in front of the pinned experience
/// service over MySQL, so the Rust client in `ferroan-region` compares
/// against the pinned connector's own output. Skips when
/// `FERROAN_EXPERIENCE_ADO_MYSQL` is unset, as the service capture does.
pub fn experience_connector(writing: bool) -> ExitCode {
    service_http(
        &EXPERIENCE_SERVICE,
        writing,
        &[(
            "experience-connector",
            "connector.json",
            Some("FERROAN_EXPERIENCE_ADO_MYSQL"),
        )],
    )
}

/// Record or check the pinned connector's parse acceptance over hand-made
/// replies (Q641, P5.51a): the same `ExperienceServicesConnector` answering a
/// loopback server that replies with a fixed document per case, so the padded
/// ids, the padded permission texts and the ids that carry a tail reach the
/// pin's `UUID.TryParse`, `UUID.Parse` and `bool.Parse` and their answers are
/// recorded. No store and no `FERROAN_EXPERIENCE_ADO_MYSQL`: the documents are
/// hand-made, so this leg always runs.
///
/// The second mode records, beside those replies, the character sets
/// `bool.Parse`'s trim rests on (`whitespace.json`): the runtime's own
/// `char.IsWhiteSpace` enumeration over both planes and its `bool.Parse`
/// answer for every character of that set and for the disputed outsiders. It
/// starts no server, so it shares this command's port argument and runs on the
/// same generate and verify; the region test reads the record instead of
/// carrying a hand transcription of a probe that lives under the ignored
/// `.scratch`.
pub fn experience_reply(writing: bool) -> ExitCode {
    service_http(
        &EXPERIENCE_SERVICE,
        writing,
        &[
            ("experience-reply", "replies.json", None),
            ("experience-whitespace", "whitespace.json", None),
        ],
    )
}

/// Record or check the region client's seven key-value calls (Q642, P5.53):
/// the pinned `ExperienceServicesConnector`'s 317–519 methods run against the
/// pinned experience service over MySQL through the recording handler, so the
/// fixture keeps each posted `METHOD=accesskvdatabase` form, the service's
/// reply bytes and the connector's own return value. A second capture and not
/// more cases in `connector.json`, because Q641's case count and byte size are
/// quoted in five documents. Skips when `FERROAN_EXPERIENCE_ADO_MYSQL` is
/// unset, as the other two experience legs do.
pub fn experience_connector_kv(writing: bool) -> ExitCode {
    service_http(
        &EXPERIENCE_SERVICE,
        writing,
        &[(
            "experience-connector-kv",
            "connector-kv.json",
            Some("FERROAN_EXPERIENCE_ADO_MYSQL"),
        )],
    )
}

/// Record or check the same seven calls' parse acceptance over hand-made
/// replies (Q642, P5.53): the ordinal `== "success"` compare at 335, 448 and
/// 506, the `ContainsKey("value")` guard at 337, `int.Parse` of the count at
/// 452 and 510, `GetKeys` taking every value of the reply at 480–482, the
/// writes' `error` fallback at 373, 402 and 428, and the empty reply each
/// method's own test answers. No store and no service starts, so this leg
/// always runs and needs no `FERROAN_EXPERIENCE_ADO_MYSQL`.
pub fn experience_reply_kv(writing: bool) -> ExitCode {
    service_http(
        &EXPERIENCE_SERVICE,
        writing,
        &[("experience-reply-kv", "replies-kv.json", None)],
    )
}

/// Rust writes `os_groups_*` rows and the pinned groups plugin reads them,
/// then the reverse, over the eight tables of `os_groups_Store` on SQLite.
/// No MySQL, no PostgreSQL, no HTTP and no live harness.
pub fn groups_cross_sqlite() -> ExitCode {
    run_plugin_cross(
        &GROUPS_CROSS,
        // The whole path, not the tail: `cargo test` matches a filter as a
        // substring, and `groups_plugins_cross_read` is a substring of
        // `mysql_groups_plugins_cross_read`, so the short name would also run
        // the MySQL cross-read here — against a database this task does not
        // set up.
        "groups::tests::groups_plugins_cross_read",
        "FERROAN_GROUPS_CROSS",
        false,
    )
}

/// Rust writes `os_groups_*` rows and the pinned `MySQLGroupsData` plugin
/// reads them, then the reverse, over the eight tables of `os_groups_Store`
/// version 5 on MySQL — and, after the cross-read has passed, the 221 recorded
/// exchanges of `fixtures/groups/service.json` replay through the connector
/// `GroupsHttp::open` builds for the engine (Q33f).
///
/// The container is this task's own, on a port nothing else holds, so a run
/// never shares a database with another lane and never touches the
/// `ferroan-q20-mysql` schema server. It is loaded from
/// `fixtures/db/mysql/schema.sql`, the file the Linux CI job loads, through
/// the container's own client; the pinned plugin's constructor then runs its
/// migration as the no-op it is on an already migrated database, and the task
/// still runs it to prove the constructor accepts the loaded schema. The
/// replay empties the eight `os_groups_*` tables and reseeds, so what the
/// cross-read left cannot change it. No PostgreSQL, no live harness.
pub fn groups_cross_mysql() -> ExitCode {
    let (dll, _) = match build_plugin_oracle(&GROUPS_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let container = match crate::groups_mysql::start(GROUPS_CROSS.label) {
        Ok(container) => container,
        Err(error) => {
            eprintln!("{}: {error}", GROUPS_CROSS.label);
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{}: MySQL cross-read on 127.0.0.1:{} in {}",
        GROUPS_CROSS.label,
        container.port(),
        container.name()
    );
    let schema = crate::repo_root()
        .join("fixtures")
        .join("db")
        .join("mysql")
        .join("schema.sql");
    if let Err(error) = container.load_schema(&schema) {
        eprintln!("{}: {error}", GROUPS_CROSS.label);
        return ExitCode::FAILURE;
    }
    if let Err(error) = groups_migrate(&dll, &container.ado()) {
        eprintln!("{}: {error}", GROUPS_CROSS.label);
        return ExitCode::FAILURE;
    }
    let code = run_groups_mysql(&dll, &container);
    let code = if code == ExitCode::SUCCESS {
        run_groups_mysql_replay(&container)
    } else {
        code
    };
    drop(container);
    code
}

/// Run the oracle's `migrate` operation until the server accepts a connection
/// or the attempts run out. A server that accepts TCP before it accepts
/// queries is retried; a statement error is not.
fn groups_migrate(dll: &Path, ado: &str) -> Result<(), String> {
    for attempt in 0..60 {
        let output = groups_oracle(dll, ado, "migrate", "{}")?;
        if output.status.success() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        let lower = text.to_ascii_lowercase();
        let retry = lower.contains("connect")
            || lower.contains("starting up")
            || lower.contains("timeout")
            || lower.contains("temporarily");
        if !retry || attempt == 59 {
            return Err(format!("the migration did not run: {}", text.trim()));
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    Err("the migration did not run".to_owned())
}

/// One oracle operation, one JSON object on stdin, one on stdout. The
/// connection string stays in the child environment and is never printed; the
/// oracle scrubs it from its own failure text.
fn groups_oracle(
    dll: &Path,
    ado: &str,
    op: &str,
    body: &str,
) -> Result<std::process::Output, String> {
    let mut command = crate::dotnet_ci::command("dotnet");
    command
        .arg(dll)
        .arg(op)
        .env("FERROAN_GROUPS_BACKEND", "mysql")
        .env("FERROAN_GROUPS_ADO", ado)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not run the groups oracle: {error}"))?;
    {
        use std::io::Write;
        let stdin = child
            .stdin
            .as_mut()
            .ok_or_else(|| "the groups oracle has no stdin".to_string())?;
        stdin
            .write_all(body.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("could not write the oracle's stdin: {error}"))?;
    }
    child
        .wait_with_output()
        .map_err(|error| format!("could not wait for the groups oracle: {error}"))
}

fn run_groups_mysql(dll: &Path, container: &crate::groups_mysql::Container) -> ExitCode {
    let root = crate::repo_root();
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("FERROAN_GROUPS_CROSS", "1")
        .env("FERROAN_GROUPS_ORACLE", dll)
        .env("FERROAN_MYSQL_URL", container.url())
        .env("FERROAN_GROUPS_ADO_MYSQL", container.ado());
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--lib",
        // The whole path, not the tail, so the filter cannot also match
        // `groups::tests::groups_plugins_cross_read`.
        "groups::mysql_tests::mysql_groups_plugins_cross_read",
        "--",
        "--nocapture",
    ]);
    println!(
        "$ cargo test -p ferroan-services --lib \
         groups::mysql_tests::mysql_groups_plugins_cross_read"
    );
    // `cross_read_verdict`, as every other cross-read task takes its verdict;
    // the test itself fails when `FERROAN_GROUPS_CROSS` is set and a
    // precondition is missing.
    match command.output() {
        Ok(output) => cross_read_verdict(GROUPS_CROSS.label, &output),
        Err(error) => {
            eprintln!("{}: could not run cargo: {error}", GROUPS_CROSS.label);
            ExitCode::FAILURE
        }
    }
}

/// The Q33f replay on the same container and the same database the cross-read
/// has just proven: the 221 recorded exchanges of `fixtures/groups/service.json`
/// through the connector `GroupsHttp::open` builds for `OpenSim.Data.MySQL.dll`.
/// The replay empties the eight `os_groups_*` tables and reseeds, so what the
/// cross-read left cannot change it, and the `griduser` rows it upserts by id
/// cannot either, as the replay's own wipe documents.
fn run_groups_mysql_replay(container: &crate::groups_mysql::Container) -> ExitCode {
    let root = crate::repo_root();
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("FERROAN_MYSQL_URL", container.url());
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--test",
        "groups_service",
        // The whole path, not the tail, so the filter cannot match a second
        // test of the binary.
        "mysql_groups_service_replays_pin10",
        "--",
        "--nocapture",
    ]);
    println!(
        "$ cargo test -p ferroan-services --test groups_service \
         mysql_groups_service_replays_pin10"
    );
    match command.output() {
        Ok(output) => replay_verdict(GROUPS_CROSS.label, &output),
        Err(error) => {
            eprintln!("{}: could not run cargo: {error}", GROUPS_CROSS.label);
            ExitCode::FAILURE
        }
    }
}

/// The verdict of a replay child: the child succeeded and the harness reported
/// exactly one passed test. The counts are read out of the harness's own
/// `test result:` line as [`cross_read_verdict_reason`] reads them, for the
/// same reason it does: `cargo test <filter>` exits 0 when the filter matches
/// nothing, and the replay skips with a printed reason when its URL variable is
/// unset — a skip this task sets the variable for is a replay that never ran.
fn replay_verdict(label: &str, output: &std::process::Output) -> ExitCode {
    let errors = String::from_utf8_lossy(&output.stderr);
    eprint!("{errors}");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    print!("{text}");
    if !output.status.success() {
        eprintln!(
            "{label}: the replay child failed (status {})",
            output.status
        );
        return ExitCode::FAILURE;
    }
    if reported_counts(&text) != Some((1, 0)) {
        eprintln!("{label}: the replay did not run; the harness did not report one passed test");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
/// Records or checks the pinned C#'s active-membership answers for the three
/// seed agents (Q745): the `GroupsService` answers each one Local and over the
/// real `GETMEMBERSHIP` wire, with a recording handler capturing the request
/// bytes, the reply bytes and the parsed answer. The store starts from the
/// committed schema-only SQLite database, seeded on a scratch copy from
/// `fixtures/group-memberships/seed.sql`. No live grid, no MySQL, no
/// PostgreSQL. The Rust readers in `ferroan-region` compare against the
/// recording instead of hand-written expectations.
pub fn groups_membership(writing: bool) -> ExitCode {
    let (dll, pin) = match build_plugin_oracle(&GROUPS_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let root = crate::repo_root();
    let action = if writing { "generate" } else { "verify" };
    let store = root.join(".scratch/groups-membership/os_groups_Store.db");
    let source = root.join("fixtures/db/sqlite/os_groups_Store.db");
    let seed = root.join("fixtures/group-memberships/seed.sql");
    let fixture = root.join("fixtures/group-memberships/active-membership.json");
    if let Some(parent) = store.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        eprintln!("groups: could not create {}: {error}", parent.display());
        return ExitCode::FAILURE;
    }
    if let Err(error) = fs::copy(&source, &store) {
        eprintln!(
            "groups: could not copy {} to {}: {error}",
            source.display(),
            store.display()
        );
        return ExitCode::FAILURE;
    }
    let ado = format!("Data Source={};Version=3", store.display());
    let status = crate::dotnet_ci::command("dotnet")
        .arg(&dll)
        .env("FERROAN_GROUPS_ADO", &ado)
        .env("FERROAN_GROUPS_MEMBERSHIP_SEED", &seed)
        .args(["membership", action, &pin])
        .arg(&fixture)
        .status();
    if matches!(status, Ok(status) if status.success()) {
        ExitCode::SUCCESS
    } else {
        eprintln!("groups: membership oracle failed: {status:?}");
        ExitCode::FAILURE
    }
}

/// Rust writes `os_groups_*` rows and the pinned PostgreSQL plugin reads
/// them, then the reverse, over the eight tables of `os_groups_Store` v6 on
/// PostgreSQL — and, after the cross-read has passed, the 221 recorded
/// exchanges of `fixtures/groups/service.json` replay through the connector
/// `GroupsHttp::open` builds for the engine (Q33f).
///
/// The operator sets `FERROAN_GROUPS_ADO_POSTGRES`, which carries no `Pooling`
/// key because Ferroan runs its own pool and `Pool::connect` refuses one. The
/// database must be the whole version 6 schema — the replay needs `GridUserStore`
/// at version 2 among its tables, and the pinned plugin migrates only
/// `os_groups_Store` — so `fixtures/db/postgres/schema.sql` is loaded into it,
/// as the Linux CI job loads it, and the plugin's migration is then the no-op
/// the cross-read accepts as well. The replay empties the eight `os_groups_*`
/// tables and reseeds, so what the cross-read left cannot change it. The entry
/// fails loudly when the variable is unset or its string carries a key this
/// task cannot convert, rather than reporting a skip as a pass.
pub fn groups_cross_postgres() -> ExitCode {
    let ado = match std::env::var_os("FERROAN_GROUPS_ADO_POSTGRES") {
        Some(value) if !value.is_empty() => value,
        _ => {
            eprintln!(
                "groups: FERROAN_GROUPS_ADO_POSTGRES is unset. The Q33f replay the task runs \
                 after the cross-read needs the whole version 6 schema — GridUserStore at \
                 version 2 among it — so load fixtures/db/postgres/schema.sql, as the Linux CI \
                 job does, and point the entry at the database, for example:\n  \
                 docker run --name ferroan-pg16 -e POSTGRES_USER=ferroan -e POSTGRES_PASSWORD=ferroan \
                 -e POSTGRES_DB=ferroan -p 127.0.0.1:25432:5432 -d postgres:16\n  \
                 PGPASSWORD=ferroan psql -h 127.0.0.1 -p 25432 -U ferroan -d ferroan \
                 -v ON_ERROR_STOP=1 -f fixtures/db/postgres/schema.sql\n  \
                 export FERROAN_GROUPS_ADO_POSTGRES='Host=127.0.0.1;Port=25432;Database=ferroan;User Id=ferroan;Password=ferroan;SSL Mode=Disable'\n\
                 (The ADO string carries no Pooling key: Ferroan runs its own pool. The pinned \
                 plugin's migration is then a no-op, which the cross-read accepts as well.)"
            );
            return ExitCode::FAILURE;
        }
    };
    let ado = match ado.into_string() {
        Ok(ado) => ado,
        Err(_) => {
            eprintln!("groups: FERROAN_GROUPS_ADO_POSTGRES is not valid UTF-8");
            return ExitCode::FAILURE;
        }
    };
    let url = match pg_ado_to_url(&ado) {
        Ok(url) => url,
        Err(error) => {
            eprintln!("groups: FERROAN_GROUPS_ADO_POSTGRES: {error}");
            return ExitCode::FAILURE;
        }
    };
    let code = run_plugin_cross(
        &GROUPS_CROSS,
        "postgres_groups_plugins_cross_read",
        "FERROAN_GROUPS_PG_CROSS",
        false,
    );
    if code != ExitCode::SUCCESS {
        return code;
    }
    groups_postgres_replay(&url)
}

/// The sqlx URL the Q33f replay opens from the ADO string the operator sets —
/// the reverse of the conversion the replay test runs on its own URLs. The
/// keys are read the way the pin's plugin normalizes them: lower case with
/// whitespace, `_` and `-` stripped, so `User Id`, `USER_ID` and `userid` are
/// one key. Only the keys a URL is made of are read and converted; a key that
/// is none of them is a configuration mistake and fails loudly, as the
/// variable itself does, rather than being dropped. The credentials are
/// percent-encoded, so a throwaway password with an `@` or a `:` in it cannot
/// move the URL's parts; nothing prints the string.
fn pg_ado_to_url(ado: &str) -> Result<String, String> {
    let mut host = None;
    let mut port = None;
    let mut database = None;
    let mut user = None;
    let mut password = None;
    let mut sslmode = None;
    for pair in ado.split(';') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| "a pair carries no '='".to_string())?;
        let key: String = key
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
            .flat_map(char::to_lowercase)
            .collect();
        let value = value.trim();
        match key.as_str() {
            "host" | "server" | "datasource" => host = Some(value.to_string()),
            "port" => {
                port = Some(
                    value
                        .parse::<u16>()
                        .map_err(|_| "the port is not a number".to_string())?,
                )
            }
            "database" | "initialcatalog" => database = Some(value.to_string()),
            "userid" | "user" | "uid" | "username" => user = Some(value.to_string()),
            "password" | "pwd" => password = Some(value.to_string()),
            "sslmode" => sslmode = Some(pg_sslmode(value)?),
            other => {
                return Err(format!("the key {other:?} is not one this task converts"));
            }
        }
    }
    let host = host.ok_or_else(|| "the string carries no Host".to_string())?;
    let database = database.ok_or_else(|| "the string carries no Database".to_string())?;
    let user = user.ok_or_else(|| "the string carries no User Id".to_string())?;
    let password = password.ok_or_else(|| "the string carries no Password".to_string())?;
    let port = port.unwrap_or(5432);
    let mut url = format!(
        "postgres://{}:{}@{}:{}/{}",
        encode_url_component(&user),
        encode_url_component(&password),
        host,
        port,
        encode_url_component(&database)
    );
    if let Some(mode) = sslmode {
        url.push_str("?sslmode=");
        url.push_str(&mode);
    }
    Ok(url)
}

/// The SQL mode's sqlx spelling. The four Npgsql `SslMode` names map one to
/// one; anything else has no spelling this task knows and fails loudly rather
/// than answering a default the operator did not ask for.
fn pg_sslmode(value: &str) -> Result<String, String> {
    match value.to_ascii_lowercase().as_str() {
        "disable" | "allow" | "prefer" | "require" => Ok(value.to_ascii_lowercase()),
        other => Err(format!("the SSL Mode {other:?} has no sqlx spelling")),
    }
}

/// Percent-encode everything but the URL's unreserved characters.
fn encode_url_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The Q33f replay on the operator's PostgreSQL: the 221 recorded exchanges
/// of `fixtures/groups/service.json` through the connector `GroupsHttp::open`
/// builds for `OpenSim.Data.PGSQL.dll`. The replay empties the eight
/// `os_groups_*` tables and reseeds, so what the cross-read left cannot change
/// it; the URL stays in the child's environment and is never printed.
fn groups_postgres_replay(url: &str) -> ExitCode {
    let root = crate::repo_root();
    let mut command = Command::new("cargo");
    command.current_dir(&root).env("FERROAN_POSTGRES_URL", url);
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--test",
        "groups_service",
        // The whole path, not the tail, so the filter cannot match a second
        // test of the binary.
        "postgres_groups_service_replays_pin10",
        "--",
        "--nocapture",
    ]);
    println!(
        "$ cargo test -p ferroan-services --test groups_service \
         postgres_groups_service_replays_pin10"
    );
    match command.output() {
        Ok(output) => replay_verdict(GROUPS_CROSS.label, &output),
        Err(error) => {
            eprintln!("{}: could not run cargo: {error}", GROUPS_CROSS.label);
            ExitCode::FAILURE
        }
    }
}

/// Record or check the Pin10 `POST /groups` replies the pinned
/// `GroupsServiceRobustConnector` answers over SQLite (Q33d), the change
/// notices the pinned `GroupsChangeNotice` classes exchange over the same
/// loopback server (Q33f), and the three `GETMEMBERSHIP` bodies
/// `fixtures/group-memberships` holds, which the same handler answers over
/// that directory's `seed.sql` after the pin's own `os_groups_Store`
/// migration has run. The oracle makes its own temporary copy of the two
/// committed database fixtures and seeds the first through `IGroupsData` and
/// `IGridUserData`, as the estate and Experience oracle does.
pub fn groups_service(writing: bool) -> ExitCode {
    let fixtures = crate::repo_root().join("fixtures");
    service_paths(
        &GROUPS_CROSS,
        writing,
        &[
            (
                "service",
                fixtures.join("groups").join("service.json"),
                None,
            ),
            (
                "notices",
                fixtures.join("groups").join("change-notices.json"),
                None,
            ),
            ("memberships", fixtures.join("group-memberships"), None),
        ],
    )
}

/// Record the pin's `LibraryService` tree over the shipped
/// `AppData/inventory/Libraries.xml` into `fixtures/library/tree.json`
/// (Q28f): the digest of the order-sensitive canonical form, the counts,
/// and the representative literal cases.
pub fn library_generate() -> ExitCode {
    library_oracle_run(&["record"])
}

/// Re-run the pin against the committed fixture and fail on any mismatch.
pub fn library_verify() -> ExitCode {
    library_oracle_run(&["verify"])
}

/// The Rust loader's tree against the pin's live `GetAllFolders` and
/// `GetMultipleItems` answers, folder by folder and item by item.
pub fn library_compare() -> ExitCode {
    let root = crate::repo_root();
    let (dll, _) = match build_plugin_oracle(&LIBRARY_ORACLE) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let reference = match reference_root().and_then(crate::oracle_reference::prepare) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("library: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("FERROAN_LIBRARY_CROSS", "1")
        .env(LIBRARY_ORACLE.oracle_env, &dll)
        .env("FERROAN_LIBRARY_REF", &reference);
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--test",
        "library_tree",
        "library_tree_matches_the_oracle",
        "--",
        "--nocapture",
    ]);
    println!(
        "$ cargo test -p ferroan-services --test library_tree library_tree_matches_the_oracle"
    );
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("library: compare exited with {status}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("library: could not run cargo: {error}");
            ExitCode::FAILURE
        }
    }
}

fn library_oracle_run(action: &[&str]) -> ExitCode {
    let root = crate::repo_root();
    let (dll, revision) = match build_plugin_oracle(&LIBRARY_ORACLE) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let reference = match reference_root().and_then(crate::oracle_reference::prepare) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("library: {error}");
            return ExitCode::FAILURE;
        }
    };
    let control = library_control(&reference);
    if !control.is_file() {
        eprintln!("library: missing {}", control.display());
        return ExitCode::FAILURE;
    }
    let fixture = root.join("fixtures/library/tree.json");
    if action[0] == "record"
        && let Some(parent) = fixture.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        eprintln!("library: could not create {}: {error}", parent.display());
        return ExitCode::FAILURE;
    }
    let control = control.to_string_lossy().into_owned();
    let revision = revision.clone();
    let fixture = fixture.to_string_lossy().into_owned();
    let status = crate::dotnet_ci::command("dotnet")
        .arg(&dll)
        .arg(action[0])
        .arg(&revision)
        .arg(&control)
        .arg(&fixture)
        .status();
    match status {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("library: {} exited with {status}", action[0]);
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("library: could not run dotnet: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Rust writes `inventoryfolders` and `inventoryitems` rows and the pinned
/// `SQLiteXInventoryData` reads them, then the reverse, on one SQLite file. No
/// MySQL, no PostgreSQL, no HTTP and no live harness; MySQL is
/// [`inventory_cross_mysql`] and PostgreSQL is P1.5c.
pub fn inventory_cross_sqlite() -> ExitCode {
    run_plugin_cross(
        &INVENTORY_CROSS,
        "inventory_plugins_cross_read",
        "FERROAN_INVENTORY_CROSS",
        false,
    )
}

/// Rust writes `inventoryfolders` and `inventoryitems` rows and the pinned
/// `MySQLXInventoryData` reads them, then the reverse, on the shared MySQL
/// server the other cross-reads use. The filter also runs the row bound's
/// refusal test, so the running-total refusal has an automated leg on this
/// backend; the inventory module's mutex serialises the pair inside the one
/// cargo test process, so the bound's 45,000 rows cannot land between the
/// cross-read's before-and-after counts. No PostgreSQL, no HTTP and no live
/// harness; PostgreSQL is P1.5c.
pub fn inventory_cross_mysql() -> ExitCode {
    run_plugin_cross(
        &INVENTORY_CROSS,
        "inventory_mysql",
        "FERROAN_INVENTORY_MYSQL_CROSS",
        true,
    )
}

/// Rust writes the six `UserProfiles` tables and the pinned plugin reads them,
/// then the plugin writes and the Rust store reads. The SQLite leg runs both
/// directions through `System.Data.SQLite` rather than through sqlx, on one
/// file the run owns. The MySQL leg runs on the shared MySQL server the other
/// database cross-reads use, through `MySqlConnector`, with the run's rows
/// scoped to the ids it owns; its filter also runs the list bounds' refusal
/// test, so the row and running-total refusals have an automated leg on that
/// backend,
/// and the profiles module's mutex serialises the pair inside the one cargo
/// test process. No HTTP and no live harness.
///
/// The PostgreSQL leg runs the same pair in both directions over the local
/// schema-server container's `ferroan` database, through Npgsql — the driver the
/// pinned `PGSQLUserProfilesData` opens — with the run's rows scoped to the id
/// family this module owns. It needs the database's `UserProfiles` version 6
/// schema, which `cargo xtask schema servers` loads from
/// `fixtures/db/postgres/schema.sql`; the plugin's own constructor migrates an
/// empty database to the same version.
pub fn profiles_cross(backend: &str) -> ExitCode {
    match backend {
        "sqlite" => run_plugin_cross(
            &PROFILES_CROSS,
            "profiles_sqlite_cross_read",
            "FERROAN_PROFILES_CROSS",
            false,
        ),
        "mysql" => run_plugin_cross(
            &PROFILES_CROSS,
            "profiles_mysql",
            "FERROAN_PROFILES_MYSQL_CROSS",
            true,
        ),
        "postgres" => run_plugin_cross(
            &PROFILES_CROSS,
            "profiles_pgsql_cross_read",
            "FERROAN_PROFILES_POSTGRES_CROSS",
            true,
        ),
        other => {
            eprintln!("profiles: unknown backend {other}; expected sqlite, mysql or postgres");
            ExitCode::FAILURE
        }
    }
}

/// `cargo xtask profiles service-verify`: the 61-step capture re-recorded
/// from the pin as it runs today, replayed through the Rust service, and
/// compared with the committed fixture with the wall-clock stamps normalised.
///
/// The pin stamps `DateTime.Now` into the classifieds writes, so the oracle's
/// own `verify` mode — a whole-file string compare — can never pass against
/// `fixtures/profiles/service.json` a second later. This task records a fresh
/// capture under `.scratch/`, replays it through the Rust service
/// (`FERROAN_PROFILES_SERVICE_CAPTURE`; the replay test fails on a capture
/// that is named and missing, so a zero exit here is the replay having run),
/// and then compares the fresh capture with the committed one step by step:
/// every field exact, the two stamp numbers masked with each side's own
/// recorded `clock`, and the expiration arithmetic compared.
pub fn profiles_service_verify() -> ExitCode {
    let root = crate::repo_root();
    let (dll, pin) = match build_plugin_oracle(&PROFILES_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let port = match crate::ports::alloc(crate::ports::Slot::RobustPrivate) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("profiles: {error}");
            return ExitCode::FAILURE;
        }
    };
    // The fresh capture this run owns; the committed fixture is the durable
    // record and this task only reads it.
    let fresh = root.join(".scratch/profiles-oracle/service-fresh.json");
    let status = crate::dotnet_ci::command("dotnet")
        .arg(&dll)
        .args(["service", "generate", &pin, &port.to_string()])
        .arg(&fresh)
        .status();
    if !matches!(status, Ok(status) if status.success()) {
        eprintln!("profiles: service capture failed: {status:?}");
        return ExitCode::FAILURE;
    }
    // The replay: every test in the target, with the capture variable
    // pointing at this run's fresh recording.
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("FERROAN_PROFILES_SERVICE_CAPTURE", &fresh)
        .args([
            "test",
            "-p",
            "ferroan-services",
            "--test",
            "profiles_service",
            "--",
            "--nocapture",
        ]);
    println!("$ cargo test -p ferroan-services --test profiles_service");
    match command.status() {
        Ok(status) if status.success() => {}
        Ok(status) => {
            eprintln!("profiles: profiles_service replay exited with {status}");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("profiles: could not run cargo: {error}");
            return ExitCode::FAILURE;
        }
    }
    match compare_captures(&pin, &fresh, &root.join("fixtures/profiles/service.json")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("profiles: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `cargo xtask profiles trust-verify`: the seventeen observations
/// re-recorded from the pin as it runs today, replayed through the Rust service
/// and compared with `fixtures/profiles/trust.json`.
///
/// None of them is a reply the 61-step capture carries: what the pin's `POST /`
/// answers while its JSON-RPC handler table is empty (before any connector
/// touches the server, and after the connector a section that is not enabled
/// builds), what the trust gate sees when the request body carries the two
/// caller keys the dispatch places itself, the whole `-32604` envelope the
/// server's catch answers the five strict-constructor sites' refusals, and the
/// whole envelope it answers each of the six non-map `params` bodies'
/// `InvalidCastException`. No step of this fixture carries a wall-clock stamp,
/// so the comparison is a whole-reply byte compare.
pub fn profiles_trust_verify() -> ExitCode {
    let root = crate::repo_root();
    let (dll, pin) = match build_plugin_oracle(&PROFILES_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let port = match crate::ports::alloc(crate::ports::Slot::RobustPrivate) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("profiles: {error}");
            return ExitCode::FAILURE;
        }
    };
    // The fresh recording this run owns; the committed fixture is the durable
    // record and this task only reads it.
    let fresh = root.join(".scratch/profiles-oracle/trust-fresh.json");
    let status = crate::dotnet_ci::command("dotnet")
        .arg(&dll)
        .args(["trust", "generate", &pin, &port.to_string()])
        .arg(&fresh)
        .status();
    if !matches!(status, Ok(status) if status.success()) {
        eprintln!("profiles: trust capture failed: {status:?}");
        return ExitCode::FAILURE;
    }
    // The replay: every test in the target, with the recording variable
    // pointing at this run's fresh capture.
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("FERROAN_PROFILES_TRUST_CAPTURE", &fresh)
        .args([
            "test",
            "-p",
            "ferroan-services",
            "--test",
            "profiles_service",
            "--",
            "--nocapture",
        ]);
    println!("$ cargo test -p ferroan-services --test profiles_service");
    match command.status() {
        Ok(status) if status.success() => {}
        Ok(status) => {
            eprintln!("profiles: profiles_service replay exited with {status}");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("profiles: could not run cargo: {error}");
            return ExitCode::FAILURE;
        }
    }
    match compare_captures(&pin, &fresh, &root.join("fixtures/profiles/trust.json")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("profiles: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The fresh capture against the committed one, step by step. Both must be
/// recorded at the pin this build checked, and the step counts must agree;
/// then every field of every step is exact, the stamped steps have their two
/// epoch numbers masked with each side's own recorded `clock` and the
/// expiration arithmetic compared, and the unstamped steps have their reply
/// compared as recorded.
fn compare_captures(pin: &str, fresh_path: &Path, committed_path: &Path) -> Result<(), String> {
    let fresh = read_capture(fresh_path)?;
    let committed = read_capture(committed_path)?;
    for (side, capture) in [("fresh", &fresh), ("committed", &committed)] {
        if capture["pin"].as_str() != Some(pin) {
            return Err(format!(
                "{side} capture was recorded at {}, not at {pin}",
                capture["pin"]
            ));
        }
    }
    let fresh_steps = fresh["steps"]
        .as_array()
        .ok_or("the fresh capture carries no steps")?;
    let committed_steps = committed["steps"]
        .as_array()
        .ok_or("the committed fixture carries no steps")?;
    if fresh_steps.len() != committed_steps.len() {
        return Err(format!(
            "the fresh capture carries {} steps and the committed fixture {}",
            fresh_steps.len(),
            committed_steps.len()
        ));
    }
    for (index, (fresh, committed)) in fresh_steps.iter().zip(committed_steps.iter()).enumerate() {
        let label = committed["label"].as_str().unwrap_or("?");
        for field in [
            "label",
            "body",
            "shard",
            "requestType",
            "status",
            "contentType",
        ] {
            if fresh[field] != committed[field] {
                return Err(format!("step {index} ({label}): {field} differs"));
            }
        }
        match (fresh["clock"].as_i64(), committed["clock"].as_i64()) {
            (Some(fresh_clock), Some(committed_clock)) => {
                let fresh_expiration = fresh["expiration"].as_i64().ok_or_else(|| {
                    format!("step {index} ({label}): the fresh stamp has no expiration")
                })?;
                let committed_expiration = committed["expiration"].as_i64().ok_or_else(|| {
                    format!("step {index} ({label}): the committed stamp has no expiration")
                })?;
                if fresh_expiration - fresh_clock != committed_expiration - committed_clock {
                    return Err(format!(
                        "step {index} ({label}): the expiration arithmetic differs ({} seconds fresh, {} seconds committed)",
                        fresh_expiration - fresh_clock,
                        committed_expiration - committed_clock
                    ));
                }
                let fresh_reply = decode_reply(&fresh["reply"], index, label)?;
                let committed_reply = decode_reply(&committed["reply"], index, label)?;
                if mask_stamps(&fresh_reply) != mask_stamps(&committed_reply) {
                    return Err(format!(
                        "step {index} ({label}): the reply differs beyond the stamps"
                    ));
                }
            }
            (None, None) => {
                if fresh["reply"] != committed["reply"] {
                    return Err(format!("step {index} ({label}): the reply bytes differ"));
                }
            }
            _ => {
                return Err(format!(
                    "step {index} ({label}): one capture records a stamp and the other does not"
                ));
            }
        }
    }
    Ok(())
}

fn read_capture(path: &Path) -> Result<serde_json::Value, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("{} unreadable: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("{} does not parse: {error}", path.display()))
}

/// The recorded reply hex, back to its text.
fn decode_reply(reply: &serde_json::Value, index: usize, label: &str) -> Result<String, String> {
    let text = reply
        .as_str()
        .ok_or_else(|| format!("step {index} ({label}): the reply is not text"))?;
    let bytes = text.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err(format!(
            "step {index} ({label}): the reply hex has a half pair"
        ));
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        let hex = std::str::from_utf8(pair)
            .map_err(|_| format!("step {index} ({label}): the reply hex is not utf-8"))?;
        decoded.push(
            u8::from_str_radix(hex, 16)
                .map_err(|_| format!("step {index} ({label}): the reply hex is not hex"))?,
        );
    }
    String::from_utf8(decoded).map_err(|_| format!("step {index} ({label}): the reply is not text"))
}

/// The two stamp numbers as `0`, so the comparison sees every byte but the
/// wall clock the pin stamped. The oracle records the numbers it replaced in
/// the step's `clock` and `expiration`, and the arithmetic between them is
/// compared above, so the mask hides only the seconds that separate the two
/// runs.
fn mask_stamps(text: &str) -> String {
    let mut masked = text.to_string();
    for key in ["\"CreationDate\":", "\"ExpirationDate\":"] {
        let mut from = 0;
        while let Some(relative) = masked[from..].find(key) {
            let digits = from + relative + key.len();
            let end = digits
                + masked[digits..]
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(masked.len() - digits);
            masked.replace_range(digits..end, "0");
            from = end;
        }
    }
    masked
}

/// Run each mode against `fixtures/<target.label>/<file>`.
fn service_http(
    target: &PluginCross,
    writing: bool,
    modes: &[(&str, &str, Option<&str>)],
) -> ExitCode {
    let fixtures = crate::repo_root().join("fixtures").join(target.label);
    let absolute: Vec<(&str, std::path::PathBuf, Option<&str>)> = modes
        .iter()
        .map(|(mode, file, variable)| (*mode, fixtures.join(file), *variable))
        .collect();
    service_paths(target, writing, &absolute)
}

/// Run each mode over one loopback port. The fixture path is absolute because
/// one oracle may cover directories that are not its own label's: the Groups
/// memberships bodies live in `fixtures/group-memberships`, not
/// `fixtures/groups`.
fn service_paths(
    target: &PluginCross,
    writing: bool,
    modes: &[(&str, std::path::PathBuf, Option<&str>)],
) -> ExitCode {
    let (dll, pin) = match build_plugin_oracle(target) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let port = match crate::ports::alloc(crate::ports::Slot::RobustPrivate) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("{}: {error}", target.label);
            return ExitCode::FAILURE;
        }
    };
    let action = if writing { "generate" } else { "verify" };
    for (mode, path, variable) in modes {
        if let Some(variable) = variable
            && std::env::var_os(*variable).is_none()
        {
            println!(
                "{}: {mode} HTTP oracle skipped ({variable} unset)",
                target.label
            );
            continue;
        }
        let status = crate::dotnet_ci::command("dotnet")
            .arg(&dll)
            .args([*mode, action, &pin, &port.to_string()])
            .arg(path)
            .status();
        if !matches!(status, Ok(status) if status.success()) {
            eprintln!("{}: {mode} HTTP oracle failed: {status:?}", target.label);
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

pub fn avatar_appearance(writing: bool) -> ExitCode {
    let (dll, pin) = match build_plugin_oracle(&AVATAR_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let action = if writing { "generate" } else { "verify" };
    let status = crate::dotnet_ci::command("dotnet")
        .arg(dll)
        .args(["appearance", action, &pin])
        .arg(crate::repo_root().join("fixtures/avatar/appearance.json"))
        .status();
    if matches!(status, Ok(status) if status.success()) {
        ExitCode::SUCCESS
    } else {
        eprintln!("avatar: appearance oracle failed: {status:?}");
        ExitCode::FAILURE
    }
}

pub(crate) fn build_plugin_oracle(target: &PluginCross) -> Result<(PathBuf, String), ExitCode> {
    let root = crate::repo_root();
    let reference = match reference_root().and_then(crate::oracle_reference::prepare) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{}: {error}", target.label);
            return Err(ExitCode::FAILURE);
        }
    };
    let revision = pinned_and_checked(&root, &reference).map_err(|error| {
        eprintln!("{}: {error}", target.label);
        ExitCode::FAILURE
    })?;
    let artifacts = root.join(target.artifacts);
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!(
            "{}: could not create {}: {error}",
            target.label,
            artifacts.display()
        );
        return Err(ExitCode::FAILURE);
    }
    let project = root.join(target.project);
    if !dotnet(
        target.label,
        &root,
        &reference,
        &artifacts,
        &project,
        "build",
        false,
        &[],
    ) {
        return Err(fail_if_dirty(target.label, &reference));
    }
    if !checkout_is_clean(target.label, &reference) {
        return Err(ExitCode::FAILURE);
    }
    let dll = artifacts.join(target.dll);
    if !dll.is_file() {
        eprintln!("{}: missing {}", target.label, dll.display());
        return Err(ExitCode::FAILURE);
    }
    Ok((dll, revision))
}

/// Why a cross-read child's output is not a verdict, or `None` when the harness
/// reported exactly the one test as passed.
///
/// `cargo test <filter>` exits 0 when the filter matches nothing, and a
/// cross-read test skips when its environment variable is missing, so the exit
/// status alone would let a renamed module or test print SUCCESS without
/// comparing one row against the pinned plugin. The second case is the one that
/// matters: a child that ran, found nothing to run, and still exited 0.
///
/// The counts are read out of the harness's own `test result:` line
/// ([`reported_counts`]) rather than matched as a substring of the whole output.
/// A substring cannot tell the harness's line from one the test echoed under
/// `--nocapture`, and cannot see a second binary's line, so either shape left
/// this answering SUCCESS with more than the one test run or with the one test
/// not run at all.
fn cross_read_verdict_reason(succeeded: bool, text: &str) -> Option<&'static str> {
    if !succeeded {
        return Some("the cross-read child failed");
    }
    if reported_counts(text) != Some((1, 0)) {
        return Some("the cross-read did not run; the harness did not report one passed test");
    }
    None
}

/// The `(passed, failed)` counts of the one `test result:` line the harness
/// printed, or `None` when the output carries no such line, carries more than
/// one, or carries one whose counts cannot be read.
///
/// Every cross-read command runs one test binary (`--lib`), so one line is what
/// a verdict is made of. Two lines mean the command ran more than one binary or
/// the output carries a copy of the harness's line, and the two cannot be told
/// apart, so both are refused rather than guessed between. A line has to start
/// at column 0, where the harness prints it.
fn reported_counts(text: &str) -> Option<(u64, u64)> {
    let mut counts: Option<(u64, u64)> = None;
    for line in text
        .lines()
        .filter_map(|line| line.strip_prefix("test result: "))
    {
        if counts.is_some() {
            return None;
        }
        counts = Some(parse_counts(line)?);
    }
    counts
}

/// Reads the `ok. 1 passed; 0 failed; …` remainder of one `test result:` line.
///
/// Anything else the harness could print answers `None`: a `FAILED.` line, a
/// line with neither count, and a count that is not a number. A field is matched
/// by its suffix, so the counts are read whole and `11 passed` cannot stand in
/// for `1 passed`.
fn parse_counts(rest: &str) -> Option<(u64, u64)> {
    let rest = rest.strip_prefix("ok. ")?;
    let mut passed = None;
    let mut failed = None;
    for field in rest.split(';') {
        let field = field.trim();
        if let Some(count) = field.strip_suffix(" passed") {
            passed = Some(count.parse().ok()?);
        } else if let Some(count) = field.strip_suffix(" failed") {
            failed = Some(count.parse().ok()?);
        }
    }
    Some((passed?, failed?))
}

/// The verdict of a cross-read child: it prints the child's output and then
/// answers from [`cross_read_verdict_reason`].
fn cross_read_verdict(label: &str, output: &std::process::Output) -> ExitCode {
    let errors = String::from_utf8_lossy(&output.stderr);
    eprint!("{errors}");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    print!("{text}");
    match cross_read_verdict_reason(output.status.success(), &text) {
        None => ExitCode::SUCCESS,
        Some(reason) => {
            eprintln!("{label}: {reason} (status {})", output.status);
            ExitCode::FAILURE
        }
    }
}

fn run_plugin_cross(
    target: &PluginCross,
    test_name: &str,
    gate: &str,
    databases: bool,
) -> ExitCode {
    let root = crate::repo_root();
    let (dll, _) = match build_plugin_oracle(target) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env(gate, "1")
        .env(target.oracle_env, &dll);
    if databases {
        let mysql_ado = format!("{}_MYSQL", target.ado_prefix);
        let postgres_ado = format!("{}_POSTGRES", target.ado_prefix);
        command
            .env(
                "FERROAN_MYSQL_URL",
                "mysql://ferroan:ferroan@127.0.0.1:13306/ferroan?ssl-mode=disabled",
            )
            .env(
                "FERROAN_POSTGRES_URL",
                "postgres://ferroan:ferroan@127.0.0.1:15432/ferroan?sslmode=disable",
            )
            .env(
                mysql_ado,
                "Server=127.0.0.1;Port=13306;Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false",
            )
            .env(
                postgres_ado,
                "Server=127.0.0.1;Port=15432;Database=ferroan;User Id=ferroan;Password=ferroan;SSL Mode=Disable;Pooling=false",
            );
    }
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--lib",
        test_name,
        "--",
        "--nocapture",
    ]);
    println!("$ cargo test -p ferroan-services --lib {test_name}");
    match command.output() {
        Ok(output) => cross_read_verdict(target.label, &output),
        Err(error) => {
            eprintln!("{}: could not run cargo: {error}", target.label);
            ExitCode::FAILURE
        }
    }
}

fn run(writing: bool, fixture_dir: Option<PathBuf>) -> ExitCode {
    let root = crate::repo_root();
    let reference = match reference_root().and_then(crate::oracle_reference::prepare) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("asset: {error}");
            return ExitCode::FAILURE;
        }
    };
    let revision = match pinned_and_checked(&root, &reference) {
        Ok(revision) => revision,
        Err(error) => {
            eprintln!("asset: {error}");
            return ExitCode::FAILURE;
        }
    };
    let artifacts = root.join(".scratch/asset-oracle/artifacts");
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!("asset: could not create {}: {error}", artifacts.display());
        return ExitCode::FAILURE;
    }
    let project = root.join("tools/asset-oracle/AssetOracle.csproj");
    let fixtures = fixture_dir.map_or_else(
        || root.join("fixtures/asset"),
        |path| {
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        },
    );
    if !dotnet(
        "asset",
        &root,
        &reference,
        &artifacts,
        &project,
        "build",
        false,
        &[],
    ) {
        return fail_if_dirty("asset", &reference);
    }
    if !checkout_is_clean("asset", &reference) {
        return ExitCode::FAILURE;
    }
    let action = if writing { "generate" } else { "verify" };
    let program = vec![
        action.to_string(),
        fixtures.display().to_string(),
        "--revision".to_string(),
        revision.clone(),
    ];
    if !dotnet(
        "asset", &root, &reference, &artifacts, &project, "run", true, &program,
    ) {
        return fail_if_dirty("asset", &reference);
    }
    if !checkout_is_clean("asset", &reference) {
        return ExitCode::FAILURE;
    }
    if !pilot_tests(&root, &reference) {
        return fail_if_dirty("asset", &reference);
    }
    println!("asset: {action} passed against {revision}");
    ExitCode::SUCCESS
}

fn pilot_tests(root: &Path, reference: &Path) -> bool {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("FERROAN_ASSET_LIBRARY", "1")
        .env("FERROAN_REF", reference)
        .args([
            "test",
            "-p",
            "ferroan-services",
            "--lib",
            "pilot_",
            "--locked",
            "--",
            "--test-threads=8",
        ]);
    println!("$ cargo test -p ferroan-services --lib pilot_");
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("asset: pilot tests exited with {status}");
            false
        }
        Err(error) => {
            eprintln!("asset: could not run cargo: {error}");
            false
        }
    }
}

pub(crate) fn reference_root() -> Result<PathBuf, String> {
    match env::var("FERROAN_REF") {
        Ok(value) if !value.is_empty() => Ok(expand_user(&value)),
        Ok(_) | Err(_) => home_dir().map(|home| home.join("Git/reference")),
    }
}

fn home_dir() -> Result<PathBuf, String> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| {
            "set FERROAN_REF, or HOME / USERPROFILE, to find ~/Git/reference".to_string()
        })
}

fn expand_user(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

pub(crate) fn pinned_and_checked(root: &Path, reference: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("docs/REFERENCES.md"))
        .map_err(|error| format!("could not read docs/REFERENCES.md: {error}"))?;
    let pinned = pinned_revision(&text)?;
    let checkout = reference.join("OpenSim-Tranquillity");
    let project = checkout.join("Source/OpenSim.Server.Base/OpenSim.Server.Base.csproj");
    if !project.is_file() {
        return Err(format!(
            "missing {} (FERROAN_REF={})",
            project.display(),
            reference.display()
        ));
    }
    let actual = git(&checkout, &["rev-parse", "HEAD"])?;
    if actual != pinned {
        return Err(format!(
            "OpenSim-Tranquillity is at {actual}, docs/REFERENCES.md pins {pinned}"
        ));
    }
    let status = git(&checkout, &["status", "--porcelain"])?;
    if !status.is_empty() {
        return Err(format!(
            "OpenSim-Tranquillity checkout is not clean; asset generation only reads it:\n{status}"
        ));
    }
    Ok(actual)
}

pub(crate) fn pinned_revision(markdown: &str) -> Result<String, String> {
    for line in markdown.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("| `OpenSim-Tranquillity`") {
            continue;
        }
        let bytes = trimmed.as_bytes();
        let mut index = 0;
        while index + 42 <= bytes.len() {
            if bytes[index] == b'`' && bytes[index + 41] == b'`' {
                let hash = &trimmed[index + 1..index + 41];
                if hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Ok(hash.to_ascii_lowercase());
                }
            }
            index += 1;
        }
        return Err("OpenSim-Tranquillity row has no 40-character revision".to_string());
    }
    Err("docs/REFERENCES.md has no OpenSim-Tranquillity row".to_string())
}

pub(crate) fn checkout_is_clean(label: &str, reference: &Path) -> bool {
    match git(
        &reference.join("OpenSim-Tranquillity"),
        &["status", "--porcelain"],
    ) {
        Ok(status) if status.is_empty() => true,
        Ok(status) => {
            eprintln!(
                "{label}: the build wrote into the OpenSim-Tranquillity checkout. That checkout is read-only:\n{status}"
            );
            false
        }
        Err(error) => {
            eprintln!("{label}: {error}");
            false
        }
    }
}

pub(crate) fn fail_if_dirty(label: &str, reference: &Path) -> ExitCode {
    let _ = checkout_is_clean(label, reference);
    ExitCode::FAILURE
}

pub(crate) fn git(checkout: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(checkout)
        .args(args)
        .output()
        .map_err(|error| format!("could not run git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn dotnet(
    label: &str,
    root: &Path,
    reference: &Path,
    artifacts: &Path,
    project: &Path,
    action: &str,
    no_build: bool,
    program_args: &[String],
) -> bool {
    let mut command = crate::dotnet_ci::command("dotnet");
    command.current_dir(root).arg(action);
    if action == "run" {
        command.arg("--project").arg(project);
    } else {
        command.arg(project);
    }
    command
        .arg("-c")
        .arg("Release")
        .arg("--verbosity")
        .arg("minimal")
        .arg(format!("-p:FerroanRef={}", reference.display()))
        .arg("-p:UseArtifactsOutput=true")
        .arg(format!("-p:ArtifactsPath={}", artifacts.display()))
        .arg("-p:GeneratePackageOnBuild=false")
        .arg("-p:ContinuousIntegrationBuild=true")
        .arg("-p:UseSharedCompilation=false")
        .arg(crate::dotnet_ci::CLOUD_BUILD_VERSION_VARS_OFF);
    if no_build {
        command.arg("--no-build");
    }
    if !program_args.is_empty() {
        command.arg("--");
        command.args(program_args);
    }
    let shown = project.strip_prefix(root).unwrap_or(project).display();
    if program_args.is_empty() {
        println!("$ dotnet {action} -c Release {shown}");
    } else {
        println!(
            "$ dotnet {action} -c Release {shown} -- {}",
            program_args.join(" ")
        );
    }
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("{label}: dotnet exited with {status}");
            false
        }
        Err(error) => {
            eprintln!(
                "{label}: could not run dotnet (the .NET SDK is required for this oracle): {error}"
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_tranquillity_revision() {
        let markdown = "| `OpenSim-Tranquillity` | somewhere | `713857f10b8e91a639a967d4354a4682b080793c` | note |\n";
        assert_eq!(
            pinned_revision(markdown).unwrap(),
            "713857f10b8e91a639a967d4354a4682b080793c"
        );
    }

    /// Every cross-read task takes its verdict from `cross_read_verdict`, which
    /// decides here. A child that exits 0 having run nothing is not a verdict,
    /// and neither is one that failed, so both branches have a case. Dropping
    /// the exit-status branch, the count check, the one-line check, the `ok.`
    /// prefix, or widening the count to "at least one passed", fails this; a
    /// manually renamed filter is no longer the only thing that proves the
    /// guard.
    ///
    /// The counts that begin with the digit the gate looks for are cases a
    /// substring match also refuses, and stay as cases so that no later "fix"
    /// can trade the parsed count for a substring. The last four are the shapes
    /// a substring match for `test result: ok. 1 passed` answers SUCCESS on and
    /// the parsed count does not: an echoed line over a run that answered none,
    /// a second binary's line, a passing count beside a failing one, and a
    /// count that is not a number.
    #[test]
    fn the_cross_read_verdict_needs_the_one_test_reported_passed() {
        const DID_NOT_RUN: &str =
            "the cross-read did not run; the harness did not report one passed test";
        const RAN: &str =
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 197 filtered out";
        const RAN_NONE: &str =
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 198 filtered out";
        const RAN_TWO: &str =
            "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 196 filtered out";
        const RAN_ELEVEN: &str =
            "test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 188 filtered out";
        const RAN_TWENTY_ONE: &str =
            "test result: ok. 21 passed; 0 failed; 0 ignored; 0 measured; 178 filtered out";
        const RAN_HUNDRED_TWENTY_ONE: &str =
            "test result: ok. 121 passed; 0 failed; 0 ignored; 0 measured; 78 filtered out";
        const FAILED: &str = "test result: FAILED. 0 passed; 1 failed; 197 filtered out";
        // A line the harness cannot print, because `ok.` is its verdict that
        // nothing failed; the case pins that the gate reads the counts instead
        // of the word.
        const ONE_PASSED_ONE_FAILED: &str =
            "test result: ok. 1 passed; 1 failed; 0 ignored; 0 measured; 197 filtered out";
        // What a test echoes under `--nocapture` beside the line the harness
        // really printed: the echo says one passed, the run says none did.
        const ECHOED_OVER_RAN_NONE: &str = concat!(
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 197 filtered out\n",
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 198 filtered out"
        );
        // Two binaries, each reporting the one test this task means.
        const TWO_BINARIES: &str = concat!(
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 197 filtered out\n",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 197 filtered out"
        );
        const MALFORMED_COUNT: &str = "test result: ok. x passed; 0 failed; 0 ignored";

        assert_eq!(cross_read_verdict_reason(true, RAN), None);
        assert_eq!(cross_read_verdict_reason(true, RAN_NONE), Some(DID_NOT_RUN));
        assert_eq!(
            cross_read_verdict_reason(true, RAN_TWO),
            Some(DID_NOT_RUN),
            "two tests matched, so the filter is not the one this task means"
        );
        for (label, text) in [
            ("eleven", RAN_ELEVEN),
            ("twenty-one", RAN_TWENTY_ONE),
            ("one hundred twenty-one", RAN_HUNDRED_TWENTY_ONE),
        ] {
            assert_eq!(
                cross_read_verdict_reason(true, text),
                Some(DID_NOT_RUN),
                "{label} passed is not the one test this task means"
            );
        }
        assert_eq!(cross_read_verdict_reason(true, FAILED), Some(DID_NOT_RUN));
        assert_eq!(cross_read_verdict_reason(true, ""), Some(DID_NOT_RUN));
        assert_eq!(
            cross_read_verdict_reason(true, ONE_PASSED_ONE_FAILED),
            Some(DID_NOT_RUN),
            "a failing test beside the passing one is not a verdict"
        );
        assert_eq!(
            cross_read_verdict_reason(true, ECHOED_OVER_RAN_NONE),
            Some(DID_NOT_RUN),
            "the echoed line is not the harness's, and the run it hides answered none"
        );
        assert_eq!(
            cross_read_verdict_reason(true, TWO_BINARIES),
            Some(DID_NOT_RUN),
            "two result lines are two binaries, not the one test"
        );
        assert_eq!(
            cross_read_verdict_reason(true, MALFORMED_COUNT),
            Some(DID_NOT_RUN),
            "a count that is not a number is not a verdict"
        );
        assert_eq!(
            cross_read_verdict_reason(false, RAN),
            Some("the cross-read child failed")
        );
    }

    /// The ADO-to-URL conversion the Q33f PostgreSQL replay is fed. The
    /// example the task's own help text prints is the first case, so the help
    /// and the conversion cannot drift; the key spellings are the pin's
    /// normalization (lower case, whitespace, `_` and `-` stripped); the
    /// credentials are percent-encoded; and every way of not getting a URL —
    /// an unknown key, a missing field, a port that is not a number, an SSL
    /// Mode with no sqlx spelling — fails loudly instead of answering a
    /// default the operator did not ask for.
    #[test]
    fn the_pg_ado_becomes_the_sqlx_url() {
        assert_eq!(
            pg_ado_to_url(
                "Host=127.0.0.1;Port=25432;Database=ferroan;User Id=ferroan;Password=ferroan;SSL Mode=Disable"
            )
            .unwrap(),
            "postgres://ferroan:ferroan@127.0.0.1:25432/ferroan?sslmode=disable"
        );
        // The pin's normalization: case, whitespace, `_` and `-` stripped.
        assert_eq!(
            pg_ado_to_url(
                "host=localhost;port=5432;database=ferroan;USER_ID=ferroan;PASSWORD=ferroan"
            )
            .unwrap(),
            "postgres://ferroan:ferroan@localhost:5432/ferroan"
        );
        assert_eq!(
            pg_ado_to_url(
                "Server=db.example;Initial Catalog=ferroan;Uid=ferroan;Pwd=ferroan;SSLMode=Require"
            )
            .unwrap(),
            "postgres://ferroan:ferroan@db.example:5432/ferroan?sslmode=require"
        );
        // A key this task does not know is a configuration mistake and fails
        // loudly, as `FERROAN_GROUPS_BACKEND` fails on a value it does not
        // know; nothing is silently dropped.
        assert!(
            pg_ado_to_url(
                "Host=127.0.0.1;Database=ferroan;User Id=ferroan;Password=ferroan;Pooling=false"
            )
            .is_err(),
            "Pooling is not a key this task converts"
        );
        assert!(
            pg_ado_to_url(
                "Host=127.0.0.1;Database=ferroan;User Id=ferroan;Password=ferroan;Timeout=15"
            )
            .is_err(),
            "Timeout is not a key this task converts"
        );
        // A credential that could move the URL's parts is encoded, not pasted.
        assert_eq!(
            pg_ado_to_url(
                "Host=127.0.0.1;Database=ferro an;User Id=fe rroan;Password=p@ss:word/x?y"
            )
            .unwrap(),
            "postgres://fe%20rroan:p%40ss%3Aword%2Fx%3Fy@127.0.0.1:5432/ferro%20an"
        );
        // Every way of not getting a URL fails.
        assert!(pg_ado_to_url("").is_err(), "an empty string");
        assert!(
            pg_ado_to_url("Host=127.0.0.1;Database=ferroan;User Id=ferroan").is_err(),
            "no password"
        );
        assert!(
            pg_ado_to_url("Host=127.0.0.1;User Id=ferroan;Password=ferroan").is_err(),
            "no database"
        );
        assert!(
            pg_ado_to_url("Database=ferroan;User Id=ferroan;Password=ferroan").is_err(),
            "no host"
        );
        assert!(pg_ado_to_url("Host x").is_err(), "a pair with no '='");
        assert!(
            pg_ado_to_url(
                "Host=127.0.0.1;Port=db;Database=ferroan;User Id=ferroan;Password=ferroan"
            )
            .is_err(),
            "a port that is not a number"
        );
        assert!(
            pg_ado_to_url(
                "Host=127.0.0.1;Database=ferroan;User Id=ferroan;Password=ferroan;SSL Mode=VerifyFull"
            )
            .is_err(),
            "an SSL Mode with no sqlx spelling"
        );
    }
}
