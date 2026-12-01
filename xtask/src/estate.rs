// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Build `tools/estate-oracle` against a task-owned clone of the pin. Pin8
//! stores one estate. Ferroan reads it. Ferroan writes a decoy, and Pin8 reads
//! that decoy without the canonical check. The decoy's ban is on the estate
//! owner, which is the one ban `LoadBanList` keeps when `DenyAnonymous` is set
//! (TB213). Ferroan then writes that estate,
//! settings and lists only, and links the region itself. Pin8 reads the store
//! again. The raw settings, ban and six list tables for estate 120 are dumped
//! after the pin store and again after that write. Those dumps match row for
//! row, ignoring list order. SQLite cells include `typeof`. MySQL and
//! PostgreSQL cells are each column cast to text. `BillableFactor` is 1.1,
//! which is not exact in binary. The MySQL and PostgreSQL phases are the
//! evidence for those backends. SQLite is a scratch file. MySQL and PostgreSQL
//! are throwaway containers this command removes.

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use ferroan_db::{Backend, Pool};
use ferroan_scene::{EstateBan, EstateError, StoredEstate, link_region, load_estate, write_estate};
use serde::Deserialize;
use sqlx::Row;
use uuid::Uuid;

use crate::asset_oracle::{
    checkout_is_clean, dotnet, fail_if_dirty, git, pinned_and_checked, pinned_revision,
    reference_root,
};
use crate::oracle_reference::prepare;

const LABEL: &str = "estate";
const ARTIFACTS: &str = ".scratch/estate-oracle/artifacts";
const PROJECT: &str = "tools/estate-oracle/EstateOracle.csproj";
const DLL: &str = "bin/EstateOracle/release/EstateOracle.dll";
const REGION: &str = "11111111-1111-1111-1111-111111111111";

struct EstateRun {
    mysql_name: String,
    mysql_port: u16,
    postgres_name: String,
    postgres_port: u16,
}

/// Names and published ports include the port base, so two runs do not share a container.
fn estate_run() -> EstateRun {
    let base = std::env::var(crate::ports::ENV)
        .ok()
        .and_then(|text| text.parse::<u16>().ok())
        .filter(|base| *base >= 1024 && u32::from(*base) < u32::from(u16::MAX))
        .unwrap_or_else(|| 20_000 + (std::process::id() % 10_000) as u16);
    EstateRun {
        mysql_name: format!("ferroan-estate-mysql-{base}"),
        mysql_port: base,
        postgres_name: format!("ferroan-estate-postgres-{base}"),
        postgres_port: base + 1,
    }
}

pub fn cross() -> ExitCode {
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let root = crate::repo_root();
    let pinned = match fs::read_to_string(root.join("docs/REFERENCES.md"))
        .map_err(|error| error.to_string())
        .and_then(|text| pinned_revision(&text))
    {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = sqlite_cross(&root, &dll, &pinned) {
        eprintln!("{LABEL}: {error}");
        return ExitCode::FAILURE;
    }
    let ports = estate_run();
    let mysql = match start_mysql(&ports) {
        Ok(container) => container,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mysql_code = match mysql_cross(&dll, &pinned, &ports) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            ExitCode::FAILURE
        }
    };
    drop(mysql);
    if mysql_code != ExitCode::SUCCESS {
        return mysql_code;
    }
    let postgres = match start_postgres(&ports) {
        Ok(container) => container,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let code = match postgres_cross(&dll, &pinned, &ports) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            ExitCode::FAILURE
        }
    };
    drop(postgres);
    code
}

fn sqlite_cross(root: &Path, dll: &Path, pin: &str) -> Result<(), String> {
    let dir = root.join(".scratch/estate-cross");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("estate.db");
    if db.exists() {
        fs::remove_file(&db).map_err(|error| error.to_string())?;
    }
    let path = db.display().to_string();
    let connection = format!("Data Source={path};Version=3");
    run_oracle(dll, "sqlite-migrate", &["sqlite-migrate", &path])?;
    run_oracle(dll, "sqlite-store", &["sqlite-store", &path])?;
    let stored = raw_rows(Backend::Sqlite, &connection)?;
    let expected = load_pin(
        dll,
        "sqlite-load",
        &["sqlite-load", &path, REGION, pin],
        pin,
    )?;
    exchange(Backend::Sqlite, &connection, &expected)?;
    println!("{LABEL}: SQLite Pin8 load matches the Rust read");
    prove_decoy(
        dll,
        "sqlite-dump",
        &["sqlite-dump", &path, REGION, pin],
        pin,
        &expected,
        "SQLite",
    )?;
    restore(Backend::Sqlite, &connection, &expected)?;
    require_raw("SQLite", &stored, &raw_rows(Backend::Sqlite, &connection)?)?;
    println!("{LABEL}: SQLite raw estate 120 matches the pin store");
    let again = load_pin(
        dll,
        "sqlite-load",
        &["sqlite-load", &path, REGION, pin],
        pin,
    )?;
    if !same_estate(&again, &expected) {
        return Err(format!(
            "Pin8 reread of the SQLite store differs\n{again:?}\n{expected:?}"
        ));
    }
    println!("{LABEL}: Pin8 reopened the SQLite store Ferroan wrote");
    prove_map(
        dll,
        pin,
        Backend::Sqlite,
        &connection,
        "sqlite-load",
        &path,
        &expected,
    )?;
    println!("{LABEL}: Pin8 read Ferroan's first SQLite estate_map row");
    prove_missing(Backend::Sqlite, &connection, &expected)?;
    println!("{LABEL}: SQLite settings update reports no row");
    Ok(())
}

fn mysql_cross(dll: &Path, pin: &str, ports: &EstateRun) -> Result<(), String> {
    let (csharp, rust_url) = mysql_urls(ports.mysql_port);
    migrate(dll, "mysql-migrate", &["mysql-migrate", &csharp])?;
    run_oracle(dll, "mysql-store", &["mysql-store", &csharp])?;
    let stored = raw_rows(Backend::Mysql, &rust_url)?;
    let expected = load_pin(
        dll,
        "mysql-load",
        &["mysql-load", &csharp, REGION, pin],
        pin,
    )?;
    exchange(Backend::Mysql, &rust_url, &expected)?;
    println!("{LABEL}: MySQL Pin8 load matches the Rust read");
    prove_decoy(
        dll,
        "mysql-dump",
        &["mysql-dump", &csharp, REGION, pin],
        pin,
        &expected,
        "MySQL",
    )?;
    restore(Backend::Mysql, &rust_url, &expected)?;
    require_raw("MySQL", &stored, &raw_rows(Backend::Mysql, &rust_url)?)?;
    println!("{LABEL}: MySQL raw estate 120 matches the pin store");
    let again = load_pin(
        dll,
        "mysql-load",
        &["mysql-load", &csharp, REGION, pin],
        pin,
    )?;
    if !same_estate(&again, &expected) {
        return Err(format!(
            "Pin8 reread of the MySQL store differs\n{again:?}\n{expected:?}"
        ));
    }
    println!("{LABEL}: Pin8 reopened the MySQL store Ferroan wrote");
    prove_map(
        dll,
        pin,
        Backend::Mysql,
        &rust_url,
        "mysql-load",
        &csharp,
        &expected,
    )?;
    println!("{LABEL}: Pin8 read Ferroan's first MySQL estate_map row");
    prove_insert(
        dll,
        pin,
        Backend::Mysql,
        &rust_url,
        "mysql-load",
        &csharp,
        &expected,
    )?;
    println!("{LABEL}: Pin8 read the MySQL estate Ferroan inserted");
    Ok(())
}

fn postgres_cross(dll: &Path, pin: &str, ports: &EstateRun) -> Result<(), String> {
    let (csharp, rust_url) = postgres_urls(ports.postgres_port);
    migrate(dll, "postgres-migrate", &["postgres-migrate", &csharp])?;
    run_oracle(dll, "postgres-store", &["postgres-store", &csharp])?;
    let stored = raw_rows(Backend::Postgres, &rust_url)?;
    let expected = load_pin(
        dll,
        "postgres-load",
        &["postgres-load", &csharp, REGION, pin],
        pin,
    )?;
    exchange(Backend::Postgres, &rust_url, &expected)?;
    println!("{LABEL}: PostgreSQL Pin8 load matches the Rust read");
    prove_decoy(
        dll,
        "postgres-dump",
        &["postgres-dump", &csharp, REGION, pin],
        pin,
        &expected,
        "PostgreSQL",
    )?;
    restore(Backend::Postgres, &rust_url, &expected)?;
    require_raw(
        "PostgreSQL",
        &stored,
        &raw_rows(Backend::Postgres, &rust_url)?,
    )?;
    println!("{LABEL}: PostgreSQL raw estate 120 matches the pin store");
    let again = load_pin(
        dll,
        "postgres-load",
        &["postgres-load", &csharp, REGION, pin],
        pin,
    )?;
    if !same_estate(&again, &expected) {
        return Err(format!(
            "Pin8 reread of the PostgreSQL store differs\n{again:?}\n{expected:?}"
        ));
    }
    println!("{LABEL}: Pin8 reopened the PostgreSQL store Ferroan wrote");
    prove_map(
        dll,
        pin,
        Backend::Postgres,
        &rust_url,
        "postgres-load",
        &csharp,
        &expected,
    )?;
    println!("{LABEL}: Pin8 read Ferroan's first PostgreSQL estate_map row");
    prove_missing(Backend::Postgres, &rust_url, &expected)?;
    println!("{LABEL}: PostgreSQL settings update reports no row");
    Ok(())
}

fn load_pin(dll: &Path, label: &str, args: &[&str], pin: &str) -> Result<StoredEstate, String> {
    let estate = load_dump(dll, label, args, pin)?;
    anchor(&estate)?;
    Ok(estate)
}

fn load_dump(dll: &Path, label: &str, args: &[&str], pin: &str) -> Result<StoredEstate, String> {
    let stdout = run_oracle(dll, label, args)?;
    let text = json_line(&stdout)?;
    let dump: PinEstate = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if dump.pin != pin {
        return Err(format!("oracle pin {} is not {pin}", dump.pin));
    }
    dump.into_estate()
}

fn prove_decoy(
    dll: &Path,
    label: &str,
    args: &[&str],
    pin: &str,
    expected: &StoredEstate,
    backend: &str,
) -> Result<(), String> {
    let dumped = load_dump(dll, label, args, pin)?;
    let decoy = flipped(expected);
    if !same_estate(&dumped, &decoy) {
        return Err(format!(
            "Pin8 read of the {backend} decoy differs\n{dumped:?}\n{decoy:?}"
        ));
    }
    println!("{LABEL}: Pin8 read the {backend} decoy Ferroan wrote");
    Ok(())
}

fn exchange(backend: Backend, connection: &str, expected: &StoredEstate) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(exchange_async(backend, connection, expected))
}

async fn exchange_async(
    backend: Backend,
    connection: &str,
    expected: &StoredEstate,
) -> Result<(), String> {
    let region = region_id()?;
    let pool = Pool::open(backend, connection, &["EstateStore"])
        .await
        .map_err(|error| error.to_string())?;
    let loaded = match load_estate(&pool, region).await {
        Ok(value) => value,
        Err(error) => {
            pool.close().await;
            return Err(error.to_string());
        }
    };
    let Some(loaded) = loaded else {
        pool.close().await;
        return Err("the pin store has no estate for the region".to_owned());
    };
    if !same_estate(&loaded, expected) {
        pool.close().await;
        return Err(format!(
            "Rust read differs from the Pin8 load\n{loaded:?}\n{expected:?}"
        ));
    }
    let decoy = flipped(expected);
    if let Err(error) = write_estate(&pool, &decoy).await {
        pool.close().await;
        return Err(error.to_string());
    }
    pool.close().await;
    Ok(())
}

fn restore(backend: Backend, connection: &str, expected: &StoredEstate) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(restore_async(backend, connection, expected))
}

async fn restore_async(
    backend: Backend,
    connection: &str,
    expected: &StoredEstate,
) -> Result<(), String> {
    let region = region_id()?;
    let pool = Pool::open(backend, connection, &["EstateStore"])
        .await
        .map_err(|error| error.to_string())?;
    if let Err(error) = write_estate(&pool, expected).await {
        pool.close().await;
        return Err(error.to_string());
    }
    if let Err(error) = link_region(&pool, region, expected.estate_id).await {
        pool.close().await;
        return Err(error.to_string());
    }
    pool.close().await;
    Ok(())
}

fn flipped(expected: &StoredEstate) -> StoredEstate {
    StoredEstate {
        estate_id: expected.estate_id,
        regions: expected.regions.clone(),
        name: " Decoy Estate ".to_owned(),
        owner: Uuid::from_u128(2),
        abuse_email: " decoy@example.com ".to_owned(),
        parent_estate_id: expected.parent_estate_id + 1,
        price_per_meter: expected.price_per_meter + 1,
        redirect_grid_x: expected.redirect_grid_x + 1,
        redirect_grid_y: expected.redirect_grid_y + 1,
        billable_factor: expected.billable_factor + 1.0,
        sun_position: expected.sun_position + 1.0,
        allow_landmark: !expected.allow_landmark,
        allow_parcel_changes: !expected.allow_parcel_changes,
        allow_set_home: !expected.allow_set_home,
        use_global_time: !expected.use_global_time,
        fixed_sun: !expected.fixed_sun,
        allow_voice: !expected.allow_voice,
        allow_direct_teleport: !expected.allow_direct_teleport,
        deny_anonymous: !expected.deny_anonymous,
        deny_identified: !expected.deny_identified,
        deny_transacted: !expected.deny_transacted,
        abuse_email_to_estate_owner: !expected.abuse_email_to_estate_owner,
        block_dwell: !expected.block_dwell,
        estate_skip_scripts: !expected.estate_skip_scripts,
        reset_home_on_teleport: !expected.reset_home_on_teleport,
        tax_free: !expected.tax_free,
        public_access: !expected.public_access,
        deny_minors: !expected.deny_minors,
        allow_environment_override: !expected.allow_environment_override,
        managers: vec![Uuid::from_u128(0xa1)],
        users: vec![Uuid::from_u128(0xa2)],
        groups: vec![Uuid::from_u128(0xa3)],
        allowed_experiences: vec![Uuid::from_u128(0xa4)],
        key_experiences: vec![Uuid::from_u128(0xa5)],
        blocked_experiences: vec![Uuid::from_u128(0xa6)],
        // Pin8 `LoadBanList` calls `AddBan` before the manager and access lists
        // load. With `DenyAnonymous` set, that keeps only a ban on the estate
        // owner (TB213). The decoy bans that owner so this Pin8 read returns
        // the stored row. The unit test still bans a different agent.
        bans: vec![EstateBan {
            banned: Uuid::from_u128(2),
            banner: Uuid::from_u128(0xa8),
            time: 42,
        }],
    }
}

fn same_estate(left: &StoredEstate, right: &StoredEstate) -> bool {
    sorted(left) == sorted(right)
}

fn sorted(estate: &StoredEstate) -> StoredEstate {
    let mut estate = estate.clone();
    let by_text = |ids: &mut Vec<Uuid>| {
        ids.sort_by_key(|id| id.as_hyphenated().to_string());
    };
    by_text(&mut estate.regions);
    by_text(&mut estate.managers);
    by_text(&mut estate.users);
    by_text(&mut estate.groups);
    by_text(&mut estate.allowed_experiences);
    by_text(&mut estate.key_experiences);
    by_text(&mut estate.blocked_experiences);
    estate.bans.sort_by(|left, right| {
        left.banned
            .as_hyphenated()
            .to_string()
            .cmp(&right.banned.as_hyphenated().to_string())
            .then(left.time.cmp(&right.time))
            .then(
                left.banner
                    .as_hyphenated()
                    .to_string()
                    .cmp(&right.banner.as_hyphenated().to_string()),
            )
    });
    estate
}

const ESTATE_TABLES: [&str; 9] = [
    "estate_settings",
    "estate_map",
    "estateban",
    "estate_managers",
    "estate_users",
    "estate_groups",
    "estate_allowed_experiences",
    "estate_key_experiences",
    "estate_blocked_experiences",
];

fn prove_map(
    dll: &Path,
    pin: &str,
    backend: Backend,
    rust: &str,
    load_label: &str,
    store: &str,
    expected: &StoredEstate,
) -> Result<(), String> {
    let estate_id = expected.estate_id;
    block_on(async {
        let pool = open_pool(backend, rust).await?;
        let result = async {
            exec(&pool, "DELETE FROM estate_map").await?;
            let region = region_id()?;
            link_region(&pool, region, estate_id)
                .await
                .map_err(|error| error.to_string())
        }
        .await;
        pool.close().await;
        result
    })?;
    let again = load_pin(dll, load_label, &[load_label, store, REGION, pin], pin)?;
    if !same_estate(&again, expected) {
        return Err(format!(
            "Pin8 did not read the estate_map row Ferroan inserted\n{again:?}\n{expected:?}"
        ));
    }
    Ok(())
}

fn prove_missing(backend: Backend, rust: &str, expected: &StoredEstate) -> Result<(), String> {
    let estate = expected.clone();
    block_on(async move {
        let pool = open_pool(backend, rust).await?;
        let result = async {
            wipe(&pool).await?;
            match write_estate(&pool, &estate).await {
                Err(EstateError::Missing) => {}
                Ok(()) => return Err("a missing settings row was inserted".to_owned()),
                Err(error) => return Err(error.to_string()),
            }
            if count_rows(&pool, "estate_settings").await? != 0 {
                return Err("the missing settings row was inserted".to_owned());
            }
            if count_rows(&pool, "estate_managers").await? != estate.managers.len() as i64 {
                return Err(
                    "the lists were not replaced when the settings row was missing".to_owned(),
                );
            }
            if count_rows(&pool, "estateban").await? != estate.bans.len() as i64 {
                return Err(
                    "the bans were not replaced when the settings row was missing".to_owned(),
                );
            }
            let region = region_id()?;
            link_region(&pool, region, estate.estate_id)
                .await
                .map_err(|error| error.to_string())?;
            if count_rows(&pool, "estate_map").await? != 1 {
                return Err("link_region did not insert the first estate_map row".to_owned());
            }
            Ok(())
        }
        .await;
        pool.close().await;
        result
    })
}

fn prove_insert(
    dll: &Path,
    pin: &str,
    backend: Backend,
    rust: &str,
    load_label: &str,
    store: &str,
    expected: &StoredEstate,
) -> Result<(), String> {
    let estate = expected.clone();
    block_on(async move {
        let pool = open_pool(backend, rust).await?;
        let result = async {
            wipe(&pool).await?;
            write_estate(&pool, &estate)
                .await
                .map_err(|error| error.to_string())?;
            let region = region_id()?;
            link_region(&pool, region, estate.estate_id)
                .await
                .map_err(|error| error.to_string())
        }
        .await;
        pool.close().await;
        result
    })?;
    let again = load_pin(dll, load_label, &[load_label, store, REGION, pin], pin)?;
    if !same_estate(&again, expected) {
        return Err(format!(
            "Pin8 did not read the settings row Ferroan inserted\n{again:?}\n{expected:?}"
        ));
    }
    Ok(())
}

fn block_on<T, F>(future: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>>,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(future)
}

const RAW_TABLES: [&str; 8] = [
    "estate_settings",
    "estateban",
    "estate_managers",
    "estate_users",
    "estate_groups",
    "estate_allowed_experiences",
    "estate_key_experiences",
    "estate_blocked_experiences",
];

struct RawTable {
    name: &'static str,
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
}

fn raw_rows(backend: Backend, connection: &str) -> Result<Vec<RawTable>, String> {
    let connection = connection.to_owned();
    block_on(async move {
        let pool = open_pool(backend, &connection).await?;
        let result = dump_raw(&pool, backend).await;
        pool.close().await;
        result
    })
}

fn require_raw(backend: &str, stored: &[RawTable], written: &[RawTable]) -> Result<(), String> {
    for table in stored {
        if table.rows.is_empty() {
            return Err(format!(
                "{backend} {} has no raw row for estate 120",
                table.name
            ));
        }
    }
    if same_raw(stored, written) {
        Ok(())
    } else {
        Err(format!(
            "{backend} raw estate rows differ after Ferroan wrote the pin estate\nstored:\n{}\nwrote:\n{}",
            show_raw(stored),
            show_raw(written)
        ))
    }
}

fn same_raw(stored: &[RawTable], written: &[RawTable]) -> bool {
    if stored.len() != written.len() {
        return false;
    }
    stored.iter().zip(written).all(|(left, right)| {
        left.name == right.name
            && left.columns == right.columns
            && sorted_rows(left) == sorted_rows(right)
    })
}

fn sorted_rows(table: &RawTable) -> Vec<Vec<Option<String>>> {
    let mut rows = table.rows.clone();
    rows.sort();
    rows
}

fn show_raw(tables: &[RawTable]) -> String {
    let mut out = String::new();
    for table in tables {
        out.push_str(table.name);
        out.push('\n');
        out.push_str(&table.columns.join("\t"));
        out.push('\n');
        for row in &sorted_rows(table) {
            for (index, cell) in row.iter().enumerate() {
                if index > 0 {
                    out.push('\t');
                }
                match cell {
                    Some(text) => out.push_str(text),
                    None => out.push_str("<null>"),
                }
            }
            out.push('\n');
        }
    }
    out
}

async fn dump_raw(pool: &Pool, backend: Backend) -> Result<Vec<RawTable>, String> {
    let mut tables = Vec::with_capacity(RAW_TABLES.len());
    for table in RAW_TABLES {
        tables.push(dump_table(pool, backend, table).await?);
    }
    Ok(tables)
}

async fn dump_table(
    pool: &Pool,
    backend: Backend,
    table: &'static str,
) -> Result<RawTable, String> {
    let columns = column_names(pool, backend, table).await?;
    let sql = dump_sql(backend, table, &columns)?;
    let rows = fetch_text(pool, &sql).await?;
    for row in &rows {
        if row.len() != columns.len() {
            return Err(format!(
                "{table} returned {} values, expected {}",
                row.len(),
                columns.len()
            ));
        }
    }
    Ok(RawTable {
        name: table,
        columns,
        rows,
    })
}

async fn column_names(pool: &Pool, backend: Backend, table: &str) -> Result<Vec<String>, String> {
    let sql = column_sql(backend, table)?;
    let rows = fetch_text(pool, &sql).await?;
    let mut names = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(Some(name)) = row.into_iter().next() else {
            return Err(format!("{table} column name was null"));
        };
        names.push(name);
    }
    if names.is_empty() {
        return Err(format!("{table} has no columns"));
    }
    Ok(names)
}

fn column_sql(backend: Backend, table: &str) -> Result<String, String> {
    sql_name(table)?;
    Ok(match backend {
        Backend::Sqlite => format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid"),
        Backend::Mysql => format!(
            "SELECT COLUMN_NAME FROM information_schema.COLUMNS \
             WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = '{table}' \
             ORDER BY ORDINAL_POSITION"
        ),
        Backend::Postgres => format!(
            "SELECT column_name FROM information_schema.columns \
             WHERE table_schema = 'public' AND table_name = '{table}' \
             ORDER BY ordinal_position"
        ),
    })
}

fn dump_sql(backend: Backend, table: &str, columns: &[String]) -> Result<String, String> {
    let table_sql = quoted(backend, table)?;
    let mut exprs = Vec::with_capacity(columns.len());
    for column in columns {
        exprs.push(cell_expr(backend, &quoted(backend, column)?));
    }
    let id = quoted(backend, "EstateID")?;
    Ok(format!(
        "SELECT {} FROM {table_sql} WHERE {id} = 120",
        exprs.join(", ")
    ))
}

fn cell_expr(backend: Backend, quoted: &str) -> String {
    match backend {
        Backend::Sqlite => {
            format!("typeof({quoted}) || ':' || ifnull(CAST({quoted} AS TEXT), '')")
        }
        Backend::Mysql => format!("CAST({quoted} AS CHAR)"),
        Backend::Postgres => format!("{quoted}::text"),
    }
}

fn quoted(backend: Backend, name: &str) -> Result<String, String> {
    sql_name(name)?;
    Ok(match backend {
        Backend::Mysql => format!("`{name}`"),
        Backend::Sqlite | Backend::Postgres => format!("\"{name}\""),
    })
}

fn sql_name(name: &str) -> Result<(), String> {
    if !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        Ok(())
    } else {
        Err(format!("refusing sql name {name}"))
    }
}

async fn fetch_text(pool: &Pool, sql: &str) -> Result<Vec<Vec<Option<String>>>, String> {
    if let Some(sqlite) = pool.sqlite() {
        let rows = sqlx::query(sql)
            .fetch_all(sqlite)
            .await
            .map_err(|error| error.to_string())?;
        return text_matrix(&rows);
    }
    if let Some(mysql) = pool.mysql() {
        let rows = sqlx::query(sql)
            .fetch_all(mysql)
            .await
            .map_err(|error| error.to_string())?;
        return text_matrix(&rows);
    }
    if let Some(postgres) = pool.postgres() {
        let rows = sqlx::query(sql)
            .fetch_all(postgres)
            .await
            .map_err(|error| error.to_string())?;
        return text_matrix(&rows);
    }
    Err("the estate store is not open".to_owned())
}

fn text_matrix<R>(rows: &[R]) -> Result<Vec<Vec<Option<String>>>, String>
where
    R: Row,
    usize: sqlx::ColumnIndex<R>,
    for<'a> Option<String>: sqlx::Decode<'a, R::Database>,
    Option<String>: sqlx::Type<R::Database>,
{
    let mut matrix = Vec::with_capacity(rows.len());
    for row in rows {
        let width = row.columns().len();
        let mut cells = Vec::with_capacity(width);
        for index in 0..width {
            cells.push(row.try_get(index).map_err(|error| error.to_string())?);
        }
        matrix.push(cells);
    }
    Ok(matrix)
}

async fn open_pool(backend: Backend, connection: &str) -> Result<Pool, String> {
    Pool::open(backend, connection, &["EstateStore"])
        .await
        .map_err(|error| error.to_string())
}

async fn wipe(pool: &Pool) -> Result<(), String> {
    for table in ESTATE_TABLES {
        exec(pool, &format!("DELETE FROM {table}")).await?;
    }
    Ok(())
}

async fn exec(pool: &Pool, sql: &str) -> Result<(), String> {
    if let Some(sqlite) = pool.sqlite() {
        sqlx::query(sql)
            .execute(sqlite)
            .await
            .map_err(|error| error.to_string())?;
    } else if let Some(mysql) = pool.mysql() {
        sqlx::query(sql)
            .execute(mysql)
            .await
            .map_err(|error| error.to_string())?;
    } else if let Some(postgres) = pool.postgres() {
        sqlx::query(sql)
            .execute(postgres)
            .await
            .map_err(|error| error.to_string())?;
    } else {
        return Err("the estate store is not open".to_owned());
    }
    Ok(())
}

async fn count_rows(pool: &Pool, table: &str) -> Result<i64, String> {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    if let Some(sqlite) = pool.sqlite() {
        let (count,): (i64,) = sqlx::query_as(&sql)
            .fetch_one(sqlite)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(count);
    }
    if let Some(mysql) = pool.mysql() {
        let (count,): (i64,) = sqlx::query_as(&sql)
            .fetch_one(mysql)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(count);
    }
    if let Some(postgres) = pool.postgres() {
        let (count,): (i64,) = sqlx::query_as(&sql)
            .fetch_one(postgres)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(count);
    }
    Err("the estate store is not open".to_owned())
}

fn anchor(estate: &StoredEstate) -> Result<(), String> {
    let region = region_id()?;
    let scalars = estate.estate_id == 120
        && estate.name == " North Estate "
        && estate.regions == [region]
        && estate.owner == Uuid::from_u128(1)
        && estate.abuse_email == " abuse@example.com "
        && estate.parent_estate_id == 7
        && estate.price_per_meter == 3
        && estate.redirect_grid_x == 4
        && estate.redirect_grid_y == 5
        // 1.1 is not exact in binary. SQLite stores the double nearest to
        // `float.ToString()`, which the raw dump compares.
        && estate.billable_factor == 1.1
        && estate.sun_position == 1.0 / 3.0
        && estate.managers.len() == 2
        && estate.users.len() == 2
        && estate.groups.len() == 2
        && estate.allowed_experiences.len() == 1
        && estate.key_experiences.len() == 1
        && estate.blocked_experiences.len() == 1
        && estate.bans.len() == 2;
    let flags = flags_match(estate);
    if scalars && flags {
        Ok(())
    } else {
        Err(format!("Pin8 load is not the canonical estate\n{estate:?}"))
    }
}

fn flags_match(estate: &StoredEstate) -> bool {
    !estate.allow_landmark
        && !estate.allow_parcel_changes
        && !estate.allow_set_home
        && estate.use_global_time
        && estate.fixed_sun
        && !estate.allow_voice
        && !estate.allow_direct_teleport
        && !estate.deny_anonymous
        && estate.deny_identified
        && estate.deny_transacted
        && estate.abuse_email_to_estate_owner
        && estate.block_dwell
        && estate.estate_skip_scripts
        && estate.reset_home_on_teleport
        && estate.tax_free
        && !estate.public_access
        && estate.deny_minors
        && estate.allow_environment_override
}

fn region_id() -> Result<Uuid, String> {
    Uuid::parse_str(REGION).map_err(|error| error.to_string())
}

fn json_line(stdout: &str) -> Result<&str, String> {
    let mut found = None;
    for line in stdout.lines() {
        let line = line.trim();
        if line.starts_with('{') {
            if found.is_some() {
                return Err("the oracle wrote more than one JSON line".to_owned());
            }
            found = Some(line);
        } else if !line.is_empty() {
            return Err(format!("unexpected oracle output: {line}"));
        }
    }
    found.ok_or_else(|| "the oracle wrote no JSON".to_owned())
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Deserialize)]
struct PinEstate {
    pin: String,
    estate_id: u32,
    regions: Vec<String>,
    name: String,
    owner: String,
    abuse_email: String,
    parent_estate_id: u32,
    price_per_meter: i32,
    redirect_grid_x: i32,
    redirect_grid_y: i32,
    billable_factor: f64,
    sun_position: f64,
    allow_landmark: bool,
    allow_parcel_changes: bool,
    allow_set_home: bool,
    use_global_time: bool,
    fixed_sun: bool,
    allow_voice: bool,
    allow_direct_teleport: bool,
    deny_anonymous: bool,
    deny_identified: bool,
    deny_transacted: bool,
    abuse_email_to_estate_owner: bool,
    block_dwell: bool,
    estate_skip_scripts: bool,
    reset_home_on_teleport: bool,
    tax_free: bool,
    public_access: bool,
    deny_minors: bool,
    allow_environment_override: bool,
    managers: Vec<String>,
    users: Vec<String>,
    groups: Vec<String>,
    allowed_experiences: Vec<String>,
    key_experiences: Vec<String>,
    blocked_experiences: Vec<String>,
    bans: Vec<PinBan>,
}

#[derive(Deserialize)]
struct PinBan {
    banned: String,
    banner: String,
    time: i32,
}

impl PinEstate {
    fn into_estate(self) -> Result<StoredEstate, String> {
        Ok(StoredEstate {
            estate_id: self.estate_id,
            regions: ids(&self.regions)?,
            name: self.name,
            owner: parse_id(&self.owner)?,
            abuse_email: self.abuse_email,
            parent_estate_id: self.parent_estate_id,
            price_per_meter: self.price_per_meter,
            redirect_grid_x: self.redirect_grid_x,
            redirect_grid_y: self.redirect_grid_y,
            billable_factor: self.billable_factor as f32,
            sun_position: self.sun_position,
            allow_landmark: self.allow_landmark,
            allow_parcel_changes: self.allow_parcel_changes,
            allow_set_home: self.allow_set_home,
            use_global_time: self.use_global_time,
            fixed_sun: self.fixed_sun,
            allow_voice: self.allow_voice,
            allow_direct_teleport: self.allow_direct_teleport,
            deny_anonymous: self.deny_anonymous,
            deny_identified: self.deny_identified,
            deny_transacted: self.deny_transacted,
            abuse_email_to_estate_owner: self.abuse_email_to_estate_owner,
            block_dwell: self.block_dwell,
            estate_skip_scripts: self.estate_skip_scripts,
            reset_home_on_teleport: self.reset_home_on_teleport,
            tax_free: self.tax_free,
            public_access: self.public_access,
            deny_minors: self.deny_minors,
            allow_environment_override: self.allow_environment_override,
            managers: ids(&self.managers)?,
            users: ids(&self.users)?,
            groups: ids(&self.groups)?,
            allowed_experiences: ids(&self.allowed_experiences)?,
            key_experiences: ids(&self.key_experiences)?,
            blocked_experiences: ids(&self.blocked_experiences)?,
            bans: self
                .bans
                .iter()
                .map(|ban| {
                    Ok(EstateBan {
                        banned: parse_id(&ban.banned)?,
                        banner: parse_id(&ban.banner)?,
                        time: ban.time,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
        })
    }
}

fn ids(values: &[String]) -> Result<Vec<Uuid>, String> {
    values.iter().map(|text| parse_id(text)).collect()
}

fn parse_id(text: &str) -> Result<Uuid, String> {
    Uuid::parse_str(text.trim()).map_err(|error| error.to_string())
}

fn mysql_urls(port: u16) -> (String, String) {
    let csharp = format!(
        "Server=127.0.0.1;Port={port};Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false"
    );
    let rust = format!(
        "Server=127.0.0.1;Port={port};Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None"
    );
    (csharp, rust)
}

fn postgres_urls(port: u16) -> (String, String) {
    let csharp = format!(
        "Host=127.0.0.1;Port={port};Database=ferroan;Username=ferroan;Password=ferroan;SSL Mode=Disable;Pooling=false"
    );
    let rust = format!(
        "Host=127.0.0.1;Port={port};Database=ferroan;Username=ferroan;Password=ferroan;SSL Mode=Disable"
    );
    (csharp, rust)
}

fn run_oracle(dll: &Path, label: &str, args: &[&str]) -> Result<String, String> {
    println!("$ dotnet {} {label}", dll.display());
    let mut command = crate::dotnet_ci::command("dotnet");
    command.arg(dll).args(args);
    match command.output() {
        Ok(output) if output.status.success() => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.trim().is_empty() {
                eprint!("{stderr}");
            }
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => Err(format!(
            "{label} exited with {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
        Err(error) => Err(format!("could not run dotnet: {error}")),
    }
}

/// A server that accepts TCP before it accepts queries is retried. A statement
/// error is not.
fn migrate(dll: &Path, label: &str, args: &[&str]) -> Result<(), String> {
    for attempt in 0..30 {
        match run_oracle(dll, label, args) {
            Ok(_) => return Ok(()),
            Err(error) => {
                let lower = error.to_ascii_lowercase();
                let retry = lower.contains("connect")
                    || lower.contains("starting up")
                    || lower.contains("timeout");
                if !retry || attempt == 29 {
                    return Err(error);
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
    }
    Err("migrate did not run".to_owned())
}

struct MysqlContainer {
    name: String,
}

impl Drop for MysqlContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn start_mysql(ports: &EstateRun) -> Result<MysqlContainer, String> {
    let name = &ports.mysql_name;
    let _ = Command::new("docker")
        .args(["rm", "-f", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    println!(
        "$ docker run --name {name} -p 127.0.0.1:{}:3306 mysql:8.4",
        ports.mysql_port
    );
    let status = Command::new("docker")
        .args([
            "run",
            "-d",
            "--name",
            name,
            "-e",
            "MYSQL_ROOT_PASSWORD=ferroan",
            "-e",
            "MYSQL_DATABASE=ferroan",
            "-e",
            "MYSQL_USER=ferroan",
            "-e",
            "MYSQL_PASSWORD=ferroan",
            "-p",
            &format!("127.0.0.1:{}:3306", ports.mysql_port),
            "mysql:8.4",
            "--character-set-server=utf8mb3",
            "--collation-server=utf8mb3_general_ci",
        ])
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("could not run docker: {error}"))?;
    if !status.success() {
        let _ = Command::new("docker")
            .args(["rm", "-f", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return Err(format!("docker run exited with {status}"));
    }
    let container = MysqlContainer { name: name.clone() };
    for _ in 0..90 {
        let ready = Command::new("docker")
            .args([
                "exec",
                name,
                "mysqladmin",
                "ping",
                "--protocol=TCP",
                "-h127.0.0.1",
                "-uroot",
                "-pferroan",
                "--silent",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if matches!(ready, Ok(status) if status.success()) && port_open(ports.mysql_port) {
            return Ok(container);
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err("MySQL container did not become ready".to_owned())
}

struct PostgresContainer {
    name: String,
}

impl Drop for PostgresContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn start_postgres(ports: &EstateRun) -> Result<PostgresContainer, String> {
    let name = &ports.postgres_name;
    let _ = Command::new("docker")
        .args(["rm", "-f", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    println!(
        "$ docker run --name {name} -p 127.0.0.1:{}:5432 postgres:16",
        ports.postgres_port
    );
    let status = Command::new("docker")
        .args([
            "run",
            "-d",
            "--name",
            name,
            "-e",
            "POSTGRES_USER=ferroan",
            "-e",
            "POSTGRES_PASSWORD=ferroan",
            "-e",
            "POSTGRES_DB=ferroan",
            "-p",
            &format!("127.0.0.1:{}:5432", ports.postgres_port),
            "postgres:16",
        ])
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("could not run docker: {error}"))?;
    if !status.success() {
        let _ = Command::new("docker")
            .args(["rm", "-f", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return Err(format!("docker run exited with {status}"));
    }
    let container = PostgresContainer { name: name.clone() };
    for _ in 0..90 {
        if port_open(ports.postgres_port) {
            return Ok(container);
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err("PostgreSQL container did not become ready".to_owned())
}

fn port_open(port: u16) -> bool {
    let address = SocketAddr::from((IpAddr::V4(Ipv4Addr::LOCALHOST), port));
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok()
}

fn build_oracle() -> Result<PathBuf, ExitCode> {
    let root = crate::repo_root();
    let source = match reference_root() {
        Ok(path) => path.join("OpenSim-Tranquillity"),
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let source_head = match git(&source, &["rev-parse", "HEAD"]) {
        Ok(head) => head,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let reference = match prepare(source.parent().unwrap_or(&source).to_path_buf()) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let pinned = match fs::read_to_string(root.join("docs/REFERENCES.md"))
        .map_err(|error| error.to_string())
        .and_then(|text| pinned_revision(&text))
    {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let clone = reference.join("OpenSim-Tranquillity");
    if let Err(error) = detach_at_pin(&clone, &source, &pinned) {
        eprintln!("{LABEL}: {error}");
        return Err(ExitCode::FAILURE);
    }
    if let Err(error) = pinned_and_checked(&root, &reference) {
        eprintln!("{LABEL}: {error}");
        return Err(ExitCode::FAILURE);
    }
    let artifacts = root.join(ARTIFACTS);
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!("{LABEL}: could not create {}: {error}", artifacts.display());
        return Err(ExitCode::FAILURE);
    }
    let project = root.join(PROJECT);
    if !dotnet(
        LABEL,
        &root,
        &reference,
        &artifacts,
        &project,
        "build",
        false,
        &[],
    ) {
        return Err(fail_if_dirty(LABEL, &reference));
    }
    if !checkout_is_clean(LABEL, &reference) {
        return Err(ExitCode::FAILURE);
    }
    if !source_unchanged(&source, &source_head) {
        return Err(ExitCode::FAILURE);
    }
    let dll = artifacts.join(DLL);
    if !dll.is_file() {
        eprintln!("{LABEL}: missing {}", dll.display());
        return Err(ExitCode::FAILURE);
    }
    Ok(dll)
}

fn detach_at_pin(clone: &Path, source: &Path, pin: &str) -> Result<(), String> {
    if git(clone, &["cat-file", "-e", &format!("{pin}^{{commit}}")]).is_err() {
        let remote = source.to_str().ok_or("reference path is not UTF-8")?;
        git(clone, &["fetch", remote, pin])?;
    }
    git(clone, &["checkout", "--detach", pin])?;
    Ok(())
}

fn source_unchanged(source: &Path, head: &str) -> bool {
    match git(source, &["rev-parse", "HEAD"]) {
        Ok(now) if now == head => {}
        Ok(now) => {
            eprintln!("{LABEL}: the reference checkout moved from {head} to {now}");
            return false;
        }
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return false;
        }
    }
    match git(source, &["status", "--porcelain"]) {
        Ok(status) if status.is_empty() => true,
        Ok(status) => {
            eprintln!("{LABEL}: the reference checkout is no longer clean:\n{status}");
            false
        }
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            false
        }
    }
}
