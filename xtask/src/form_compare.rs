// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! HTTP A/B for grid user, presence and agent preferences.
//!
//! Each compare follows `live compare accounts`: the C# connector and
//! `ferroan-robust` answer the same forms, and fields that are the current
//! time are folded before the bodies are compared. Presence on SQLite is the
//! Null provider, one store per process. MySQL and PostgreSQL compare a
//! separate table per side and then a shared table, where a report on one
//! side is what the other side reads.

use std::process::ExitCode;

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::io::{Read, Seek, Write};
#[cfg(target_os = "linux")]
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(target_os = "linux")]
use crate::live;
#[cfg(target_os = "linux")]
use crate::repo_root;

#[cfg(any(target_os = "linux", test))]
const GRID_USER: &str = "11111111-1111-4111-8111-111111111111";
#[cfg(any(target_os = "linux", test))]
const GRID_USER_2: &str = "22222222-2222-4222-8222-222222222222";
#[cfg(any(target_os = "linux", test))]
const GRID_REGION: &str = "33333333-3333-4333-8333-333333333333";
#[cfg(any(target_os = "linux", test))]
const PREFS_USER: &str = "11111111-1111-4111-8111-111111111111";
#[cfg(any(target_os = "linux", test))]
const PREFS_USER_2: &str = "22222222-2222-4222-8222-222222222222";
#[cfg(any(target_os = "linux", test))]
const SESSION: &str = "00000000-0000-4000-8000-000000000002";
#[cfg(any(target_os = "linux", test))]
const PRESENCE_USER: &str = "00000000-0000-4000-8000-000000000001";
#[cfg(target_os = "linux")]
const PRESENCE_REGION: &str = "00000000-0000-4000-8000-000000000004";
#[cfg(target_os = "linux")]
const PRESENCE_REGION_2: &str = "00000000-0000-4000-8000-000000000009";
#[cfg(any(target_os = "linux", test))]
const SECURE: &str = "00000000-0000-4000-8000-000000000005";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresenceDb {
    Sqlite,
    Mysql,
    Pgsql,
}

pub(crate) fn compare_griduser() -> ExitCode {
    finish("griduser", compare_griduser_inner())
}

pub(crate) fn compare_agentprefs() -> ExitCode {
    finish("agentprefs", compare_agentprefs_inner())
}

pub(crate) fn compare_presence(db: PresenceDb) -> ExitCode {
    finish("presence", compare_presence_inner(db))
}

fn finish(name: &str, result: Result<String, String>) -> ExitCode {
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("live: {name}: {error}");
            ExitCode::from(1)
        }
    }
}

fn compare_griduser_inner() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let records = compare_sqlite(SqliteCompare {
            name: "griduser",
            path: "/griduser",
            fixture: "fixtures/db/sqlite/GridUserStore.db",
            forms: griduser_forms,
            fold: fold_griduser_xml,
            connector: "GridUserServiceConnector",
            module: "OpenSim.Services.UserAccountService.dll:GridUserService",
            section: "GridUserService",
            null_storage: false,
        })?;
        Ok(format!("griduser: match ({} http records)", records))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("cargo xtask live compare griduser runs on Linux".to_string())
    }
}

fn compare_agentprefs_inner() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let records = compare_sqlite(SqliteCompare {
            name: "agentprefs",
            path: "/agentprefs",
            fixture: "fixtures/db/sqlite/AgentPrefs.db",
            forms: agentprefs_forms,
            fold: fold_none,
            connector: "AgentPreferencesServiceConnector",
            module: "OpenSim.Services.UserAccountService.dll:AgentPreferencesService",
            section: "AgentPreferencesService",
            null_storage: false,
        })?;
        Ok(format!("agentprefs: match ({} http records)", records))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("cargo xtask live compare agentprefs runs on Linux".to_string())
    }
}

fn compare_presence_inner(db: PresenceDb) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        match db {
            PresenceDb::Sqlite => {
                let records = compare_sqlite(SqliteCompare {
                    name: "presence",
                    path: "/presence",
                    fixture: "",
                    forms: presence_null_forms,
                    fold: fold_none,
                    connector: "PresenceServiceConnector",
                    module: "OpenSim.Services.PresenceService.dll:PresenceService",
                    section: "PresenceService",
                    null_storage: true,
                })?;
                let mysql = shared_engine(Engine::Mysql)?;
                let postgres = shared_engine(Engine::Postgres)?;
                Ok(format!(
                    "presence: match ({records} null http records); {mysql}; {postgres}"
                ))
            }
            PresenceDb::Mysql => shared_engine(Engine::Mysql),
            PresenceDb::Pgsql => shared_engine(Engine::Postgres),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = db;
        Err("cargo xtask live compare presence runs on Linux".to_string())
    }
}

#[cfg(any(target_os = "linux", test))]
fn griduser_forms() -> Vec<String> {
    let user = GRID_USER;
    let other = GRID_USER_2;
    let region = GRID_REGION;
    vec![
        "METHOD=loggedin".to_string(),
        format!("METHOD=loggedin&UserID={user}"),
        format!("METHOD=getgriduserinfo&UserID={user}"),
        format!(
            "METHOD=loggedout&UserID={user}&RegionID={region}&Position=%3C10%2C%2020%2C%2030%3E&LookAt=%3C0%2C%201%2C%200%3E"
        ),
        format!("METHOD=getgriduserinfo&UserID={user}"),
        format!(
            "METHOD=sethome&UserID={user}&RegionID={region}&Position=%3C64%2C%2064%2C%2025%3E&LookAt=%3C0%2C%200%2C%201%3E"
        ),
        format!(
            "METHOD=setposition&UserID={user}&RegionID={region}&Position=%3C1.5%2C%200.25%2C%2010%3E&LookAt=%3C0%2C%201%2C%200%3E"
        ),
        format!("METHOD=getgriduserinfo&UserID={user}"),
        format!("METHOD=loggedin&UserID={other}"),
        format!("METHOD=loggedoutregion&RegionID={region}"),
        format!("METHOD=getgriduserinfos&AgentIDs[]={user}&AgentIDs[]={other}"),
        "METHOD=loggedoutregion&RegionID=00000000-0000-0000-0000-000000000000".to_string(),
        "METHOD=nope".to_string(),
    ]
}

#[cfg(any(target_os = "linux", test))]
fn agentprefs_forms() -> Vec<String> {
    let user = PREFS_USER;
    let other = PREFS_USER_2;
    vec![
        format!("METHOD=getagentprefs&UserID={user}"),
        format!("METHOD=getagentlang&UserID={user}"),
        format!(
            "METHOD=setagentprefs&PrincipalID={user}&AccessPrefs=A&HoverHeight=1.25&Language=fr&LanguageIsPublic=True&PermEveryone=1&PermGroup=2&PermNextOwner=4"
        ),
        format!("METHOD=getagentprefs&UserID={user}"),
        format!("METHOD=getagentlang&UserID={user}"),
        format!(
            "METHOD=setagentprefs&PrincipalID={other}&AccessPrefs=M&HoverHeight=0&Language=en-us&LanguageIsPublic=False&PermEveryone=0&PermGroup=0&PermNextOwner=532480"
        ),
        format!("METHOD=getagentprefs&UserID={other}"),
        "METHOD=nope".to_string(),
        "METHOD=setagentprefs&PrincipalID={11111111-1111-4111-8111-111111111111}&AccessPrefs=Z&HoverHeight=9&Language=es&LanguageIsPublic=True&PermEveryone=1&PermGroup=1&PermNextOwner=1".to_string(),
        format!("METHOD=getagentprefs&UserID={user}"),
    ]
}

#[cfg(any(target_os = "linux", test))]
fn presence_null_forms() -> Vec<String> {
    let session = SESSION;
    let user = PRESENCE_USER;
    vec![
        format!(
            "VERSIONMIN=1&VERSIONMAX=1&METHOD=login&UserID={user}&SessionID={session}&SecureSessionID={SECURE}"
        ),
        format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagent&SessionID={session}"),
        format!("SessionID={session}"),
        "METHOD[]=getagent".to_string(),
        "METHOD=LOGIN".to_string(),
        "METHOD=getagents".to_string(),
        format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagents&uuids={user}"),
        format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagents&uuids[]={user}"),
        "VERSIONMIN=1&VERSIONMAX=1&METHOD=logout&SessionID=bad".to_string(),
        format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=report&SessionID={session}"),
        "VERSIONMIN=1&VERSIONMAX=1&METHOD=logoutregion&RegionID=bad".to_string(),
        "VERSIONMIN=1&VERSIONMAX=1&METHOD=logoutregion&RegionID=00000000-0000-4000-8000-000000000099"
            .to_string(),
    ]
}

#[cfg(target_os = "linux")]
fn fold_none(body: &str) -> String {
    body.to_string()
}

/// Login and logout are the current time, or the epoch when that field was
/// never set. Both spellings of the epoch fold to one token (D37). Text that
/// is not one of those spellings is left unchanged, so it does not compare
/// equal to a real clock.
#[cfg(any(target_os = "linux", test))]
fn fold_griduser_xml(body: &str) -> String {
    let folded = fold_tag(body, "Login");
    fold_tag(&folded, "Logout")
}

#[cfg(any(target_os = "linux", test))]
fn fold_tag(body: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find(&open) {
        let value_at = start + open.len();
        let Some(end) = rest[value_at..].find(&close) else {
            out.push_str(rest);
            return out;
        };
        let text = &rest[value_at..value_at + end];
        out.push_str(&rest[..start]);
        out.push_str(&open);
        out.push_str(&time_token(text));
        out.push_str(&close);
        rest = &rest[value_at + end + close.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(any(target_os = "linux", test))]
fn time_token(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        return match text.parse::<u64>() {
            Ok(0) => "epoch".to_string(),
            Ok(value) if value >= 1_000_000_000 => "clock".to_string(),
            _ => text.to_string(),
        };
    }
    match clock_instant(text) {
        Some(true) => "epoch".to_string(),
        Some(false) => "clock".to_string(),
        None => text.to_string(),
    }
}

/// `Some(true)` is the epoch. `Some(false)` is another valid clock.
/// `None` is not a supported spelling.
#[cfg(any(target_os = "linux", test))]
fn clock_instant(text: &str) -> Option<bool> {
    let compact: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if compact == "01/01/197000:00:00"
        || compact == "1/1/197012:00:00am"
        || compact == "1970-01-0100:00:00"
    {
        return Some(true);
    }
    let spaced: String = text
        .chars()
        .map(|ch| match ch {
            '\u{202f}' | '\u{00a0}' => ' ',
            _ => ch,
        })
        .collect();
    let spaced = spaced.trim();
    parse_invariant_clock(spaced).or_else(|| parse_en_us_clock(spaced))
}

#[cfg(any(target_os = "linux", test))]
fn parse_invariant_clock(text: &str) -> Option<bool> {
    let (date, time) = text.split_once(' ')?;
    if time.contains(' ') {
        return None;
    }
    let (month, day, year) = slash_date(date)?;
    let (hour, minute, second) = hms(time)?;
    if !real_date(year, month, day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(year == 1970 && month == 1 && day == 1 && hour == 0 && minute == 0 && second == 0)
}

#[cfg(any(target_os = "linux", test))]
fn parse_en_us_clock(text: &str) -> Option<bool> {
    let (date, rest) = text.split_once(' ')?;
    let (time, suffix) = rest.split_once(' ')?;
    if !suffix.eq_ignore_ascii_case("am") && !suffix.eq_ignore_ascii_case("pm") {
        return None;
    }
    let (month, day, year) = slash_date(date)?;
    let (hour, minute, second) = hms(time)?;
    if !real_date(year, month, day) || hour == 0 || hour > 12 || minute > 59 || second > 59 {
        return None;
    }
    Some(
        year == 1970
            && month == 1
            && day == 1
            && hour == 12
            && minute == 0
            && second == 0
            && suffix.eq_ignore_ascii_case("am"),
    )
}

#[cfg(any(target_os = "linux", test))]
fn slash_date(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split('/');
    let month = digits(parts.next()?)?;
    let day = digits(parts.next()?)?;
    let year = digits(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((month, day, year))
}

#[cfg(any(target_os = "linux", test))]
fn hms(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split(':');
    let hour = digits(parts.next()?)?;
    let minute = digits(parts.next()?)?;
    let second = digits(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((hour, minute, second))
}

#[cfg(any(target_os = "linux", test))]
fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A date `DateTime` can hold. February has 29 days in a Gregorian leap year.
#[cfg(any(target_os = "linux", test))]
fn real_date(year: u32, month: u32, day: u32) -> bool {
    if !(1..=9999).contains(&year) {
        return false;
    }
    let limit = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => return false,
    };
    day >= 1 && day <= limit
}

#[cfg(target_os = "linux")]
struct SqliteCompare {
    name: &'static str,
    path: &'static str,
    fixture: &'static str,
    forms: fn() -> Vec<String>,
    fold: fn(&str) -> String,
    connector: &'static str,
    module: &'static str,
    section: &'static str,
    null_storage: bool,
}

#[cfg(target_os = "linux")]
fn compare_sqlite(spec: SqliteCompare) -> Result<usize, String> {
    if let Some(pid) = live::standalone_is_up()? {
        return Err(format!(
            "the harness is already up (pid {pid}); run cargo xtask live down first"
        ));
    }
    let _state = crate::grid_state::claim()?;
    live::ensure_region_built()?;
    let fixture = if spec.fixture.is_empty() {
        None
    } else {
        let path = repo_root().join(spec.fixture);
        if !path.is_file() {
            return Err(format!("missing {}", path.display()));
        }
        Some(path)
    };
    let csharp = run_side(&spec, "csharp", fixture.as_deref())?;
    let ferroan = run_side(&spec, "ferroan", fixture.as_deref())?;
    if csharp.len() != ferroan.len() {
        return Err(format!(
            "HTTP count differs: csharp {}, ferroan {}",
            csharp.len(),
            ferroan.len()
        ));
    }
    for (index, (left, right)) in csharp.iter().zip(ferroan.iter()).enumerate() {
        if left != right {
            return Err(format!(
                "HTTP differs at form {}\ncsharp:\n{}\nferroan:\n{}",
                index + 1,
                clip(left),
                clip(right)
            ));
        }
    }
    Ok(csharp.len())
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn clip(text: &str) -> String {
    const LIMIT: usize = 2000;
    if text.len() <= LIMIT {
        return text.to_string();
    }
    let mut end = LIMIT;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

#[cfg(target_os = "linux")]
fn run_side(
    spec: &SqliteCompare,
    name: &str,
    fixture: Option<&Path>,
) -> Result<Vec<String>, String> {
    let run = live::scratch_run();
    fs::create_dir_all(&run)
        .map_err(|error| format!("could not create {}: {error}", run.display()))?;
    let database = if spec.null_storage {
        None
    } else {
        let fixture = fixture.ok_or("the compare needs a SQLite fixture")?;
        let database = run.join(format!("{}-{name}.db", spec.name));
        copy_database(fixture, &database)?;
        Some(database)
    };
    let port = live::allocate_port()?;
    let log = run.join(format!("{}-{name}.log", spec.name));
    let mut server = if name == "csharp" {
        start_csharp(spec, database.as_deref(), port, &log)?
    } else if name == "ferroan" {
        start_robust(spec, database.as_deref(), port, &log)?
    } else {
        return Err(format!("unknown side {name}"));
    };
    if let Err(error) = wait_listen(&mut server, name, port, &log) {
        stop_running(&mut server);
        return Err(error);
    }
    if name == "csharp" {
        let needle = format!("{} loaded successfully", spec.connector);
        if let Err(error) = wait_for_log(&mut server, &log, &needle) {
            stop_running(&mut server);
            return Err(error);
        }
    }
    println!("live: {} {name} on http://127.0.0.1:{port}", spec.name);
    let mut records = Vec::new();
    for body in (spec.forms)() {
        match post_form(port, spec.path, &body) {
            Ok(reply) => records.push(canonical(&reply, spec.fold)),
            Err(error) => {
                stop_running(&mut server);
                return Err(format!("form failed: {error}\n{}", tail(&log)));
            }
        }
    }
    stop_running(&mut server);
    Ok(records)
}

#[cfg(target_os = "linux")]
fn copy_database(source: &Path, dest: &Path) -> Result<(), String> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = dest.with_file_name(format!(
            "{}{suffix}",
            dest.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("service.db")
        ));
        match fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("could not remove {}: {error}", sidecar.display()));
            }
        }
    }
    fs::copy(source, dest).map(|_| ()).map_err(|error| {
        format!(
            "could not copy {} to {}: {error}",
            source.display(),
            dest.display()
        )
    })
}

#[cfg(target_os = "linux")]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) content_type: String,
    pub(crate) body: String,
}

#[cfg(target_os = "linux")]
fn canonical(reply: &Reply, fold: fn(&str) -> String) -> String {
    format!(
        "{}\n{}\n{}",
        reply.status,
        reply.content_type,
        fold(&reply.body)
    )
}

#[cfg(target_os = "linux")]
fn parse_response(bytes: &[u8]) -> Result<Reply, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "response is not utf-8".to_string())?;
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return Err("response has no header end".to_string());
    };
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if version != "HTTP/1.0" && version != "HTTP/1.1" {
        return Err(format!("response is not HTTP/1: {status_line}"));
    }
    let status = parts
        .next()
        .unwrap_or("")
        .parse::<u16>()
        .map_err(|_| format!("response has no status: {status_line}"))?;
    let mut content_type = String::new();
    let mut content_length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(format!("response has a bad header: {line}"));
        };
        if name.eq_ignore_ascii_case("content-type") {
            content_type = value.trim().to_string();
        } else if name.eq_ignore_ascii_case("content-length") {
            content_length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| format!("response has a bad content length: {value}"))?,
            );
        } else if name.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            return Err("response is chunked".to_string());
        }
    }
    let body = match content_length {
        Some(length) if body.len() < length => {
            return Err(format!(
                "response body is short: {length} bytes expected, {} present",
                body.len()
            ));
        }
        Some(length) => body[..length].to_string(),
        None => body.to_string(),
    };
    Ok(Reply {
        status,
        content_type,
        body,
    })
}

#[cfg(target_os = "linux")]
fn storage_lines(database: Option<&Path>, null_storage: bool) -> Result<String, String> {
    if null_storage {
        return Ok("    StorageProvider = \"OpenSim.Data.Null.dll\"\n".to_string());
    }
    let database = database.ok_or("the service needs a database path")?;
    let db = database.to_str().ok_or("database path is not utf-8")?;
    Ok(format!(
        "    StorageProvider = \"OpenSim.Data.SQLite.dll\"\n    \
         ConnectionString = \"Data Source={db};Version=3;\"\n"
    ))
}

#[cfg(target_os = "linux")]
fn start_csharp(
    spec: &SqliteCompare,
    database: Option<&Path>,
    port: u16,
    log: &Path,
) -> Result<Running, String> {
    let binary = live::grid_server_binary();
    if !binary.is_file() {
        return Err("run cargo xtask live build first".to_string());
    }
    let run = live::scratch_run();
    let empty = run.join(format!("{}-empty-csharp", spec.name));
    fs::create_dir_all(&empty)
        .map_err(|error| format!("could not create {}: {error}", empty.display()))?;
    let ini_path = run.join(format!("{}-csharp.ini", spec.name));
    let storage = storage_lines(database, spec.null_storage)?;
    let ini = format!(
        "[Const]\n    BaseHostname = \"127.0.0.1\"\n    PublicPort = \"{port}\"\n    \
         PrivatePort = \"{port}\"\n\n[Startup]\n    RegistryLocation = \".\"\n    \
         ConsoleHistoryFileEnabled = false\n    EnableRobustSelfsignedCertSupport = false\n\n\
         [Network]\n    port = {port}\n    bind_ip_address = \"127.0.0.1\"\n\n\
         [ServiceList]\n    {connector} = \
         \"{port}/OpenSim.Server.Handlers.dll:{connector}\"\n\n\
         [{section}]\n    \
         LocalServiceModule = \"{module}\"\n\
         {storage}",
        connector = spec.connector,
        section = spec.section,
        module = spec.module,
    );
    live::write_secret(&ini_path, &ini)?;
    spawn_running(
        &binary,
        &[
            "--inimaster",
            ini_path.to_str().ok_or("service ini path is not utf-8")?,
            "--inidirectory",
            empty.to_str().ok_or("service config path is not utf-8")?,
            "--console",
            "basic",
        ],
        binary.parent().unwrap_or(Path::new(".")),
        log,
        true,
    )
}

#[cfg(target_os = "linux")]
fn start_robust(
    spec: &SqliteCompare,
    database: Option<&Path>,
    port: u16,
    log: &Path,
) -> Result<Running, String> {
    let binary = live::build_binary("ferroan-robust")?;
    let run = live::scratch_run();
    let empty = run.join(format!("{}-empty-rust", spec.name));
    fs::create_dir_all(&empty)
        .map_err(|error| format!("could not create {}: {error}", empty.display()))?;
    let ini_path = run.join(format!("{}-rust.ini", spec.name));
    let storage = storage_lines(database, spec.null_storage)?;
    let ini = format!(
        "[Network]\n    port = {port}\n    bind_ip_address = \"127.0.0.1\"\n\n\
         [{section}]\n    \
         LocalServiceModule = \"{module}\"\n\
         {storage}",
        section = spec.section,
        module = spec.module,
    );
    live::write_secret(&ini_path, &ini)?;
    spawn_running(
        &binary,
        &[
            "--inimaster",
            ini_path.to_str().ok_or("service ini path is not utf-8")?,
            "--inidirectory",
            empty.to_str().ok_or("service config path is not utf-8")?,
        ],
        &repo_root(),
        log,
        false,
    )
}

#[cfg(target_os = "linux")]
pub(crate) struct Running {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    tracked: Option<crate::grid_state::Tracked>,
    stop_on_drop: bool,
}

#[cfg(target_os = "linux")]
impl Drop for Running {
    fn drop(&mut self) {
        if self.stop_on_drop {
            stop_running(self);
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn spawn_running(
    binary: &Path,
    args: &[&str],
    cwd: &Path,
    log: &Path,
    pipe_stdin: bool,
) -> Result<Running, String> {
    use std::os::unix::process::CommandExt;
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    let log_file = fs::File::create(log)
        .map_err(|error| format!("could not create {}: {error}", log.display()))?;
    let err_file = log_file
        .try_clone()
        .map_err(|error| format!("could not open {}: {error}", log.display()))?;
    let mut command = Command::new(binary);
    command
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(err_file));
    if pipe_stdin {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    command.process_group(0);
    let (mut child, tracked) = live::spawn_tracked(&mut command, binary, args, cwd)?;
    let stdin = child.stdin.take();
    Ok(Running {
        child,
        stdin,
        tracked: Some(tracked),
        stop_on_drop: true,
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn wait_for_log(server: &mut Running, log: &Path, needle: &str) -> Result<(), String> {
    let started = std::time::Instant::now();
    let cap = ferroan_http::MAX_QUERY_BYTES;
    let mut carried = String::new();
    let mut offset = 0u64;
    loop {
        if server
            .child
            .try_wait()
            .map_err(|error| format!("could not check the service: {error}"))?
            .is_some()
        {
            return Err(format!("the service exited\n{}", tail(log)));
        }
        match read_log_since(log, offset, cap) {
            Ok(None) => {}
            Ok(Some((next, chunk))) => {
                if next < offset {
                    carried.clear();
                }
                offset = next;
                carried.push_str(&chunk);
                if carried.contains(needle) {
                    return Ok(());
                }
            }
            Err(error) => return Err(format!("{error}\n{}", tail(log))),
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!(
                "the service did not report {needle}\n{}",
                tail(log)
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// New log bytes since `offset`, stopping at `http.query-bytes`.
#[cfg(target_os = "linux")]
fn read_log_since(path: &Path, offset: u64, cap: usize) -> Result<Option<(u64, String)>, String> {
    let Ok(mut file) = fs::File::open(path) else {
        return Ok(None);
    };
    let len = file
        .metadata()
        .map_err(|error| format!("could not read {}: {error}", path.display()))?
        .len();
    if len > cap as u64 {
        return Err(format!(
            "service log exceeds http.query-bytes ({cap} bytes)"
        ));
    }
    if len < offset {
        return Ok(Some((0, String::new())));
    }
    if len == offset {
        return Ok(None);
    }
    file.seek(std::io::SeekFrom::Start(offset))
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let mut bytes = vec![0u8; (len - offset) as usize];
    file.read_exact(&mut bytes)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    Ok(Some((len, String::from_utf8_lossy(&bytes).into_owned())))
}

#[cfg(target_os = "linux")]
pub(crate) fn wait_listen(
    server: &mut Running,
    name: &str,
    port: u16,
    log: &Path,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    loop {
        if server
            .child
            .try_wait()
            .map_err(|error| format!("could not check {name}: {error}"))?
            .is_some()
        {
            return Err(format!("the {name} service exited\n{}", tail(log)));
        }
        if live::require_http_loopback(server.child.id(), port).is_ok() {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!(
                "the {name} service did not listen on 127.0.0.1:{port}\n{}",
                tail(log)
            ));
        }
        thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(target_os = "linux")]
fn post_form(port: u16, path: &str, body: &str) -> Result<Reply, String> {
    post_request(port, path, "POST", Some(body), &[])
}

/// One HTTP exchange over a fresh connection, read to `http.query-bytes`.
///
/// `body` is `None` for a request without a body, and `extra_headers` carries
/// any further request headers. The method, path and header text are checked
/// before the request is written, so capture text cannot put control
/// characters into the request line.
#[cfg(target_os = "linux")]
pub(crate) fn post_request(
    port: u16,
    path: &str,
    method: &str,
    body: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Result<Reply, String> {
    if method.is_empty() || !method.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(format!("refusing method {method:?}"));
    }
    if !path.starts_with('/')
        || path
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
    {
        return Err(format!("refusing path {path:?}"));
    }
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (name, value) in extra_headers {
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            || value.bytes().any(|byte| byte.is_ascii_control())
        {
            return Err(format!("refusing header {name:?}: {value:?}"));
        }
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = body {
        request.push_str(&format!(
            "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    request.push_str("Connection: close\r\n\r\n");
    if let Some(body) = body {
        request.push_str(body);
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(10))
        .map_err(|error| format!("could not connect to 127.0.0.1:{port}: {error}"))?;
    stream
        .set_nodelay(true)
        .map_err(|error| format!("could not set TCP_NODELAY: {error}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|error| format!("could not set the read timeout: {error}"))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| format!("could not set the write timeout: {error}"))?;
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("could not write the request: {error}"))?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    let cap = ferroan_http::MAX_QUERY_BYTES;
    loop {
        let read = stream
            .read(&mut chunk)
            .map_err(|error| format!("could not read the response: {error}"))?;
        if read == 0 {
            break;
        }
        if bytes.len().saturating_add(read) > cap {
            return Err(format!("response exceeds http.query-bytes ({cap} bytes)"));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    parse_response(&bytes)
}

#[cfg(target_os = "linux")]
pub(crate) fn stop_running(owned: &mut Running) {
    owned.stop_on_drop = false;
    if matches!(owned.child.try_wait(), Ok(Some(_))) {
        if let Some(tracked) = owned.tracked.take() {
            let _ = tracked.forget();
        }
        return;
    }
    let pid = owned.child.id();
    drop(owned.stdin.take());
    let _ = crate::signal::signal_group(crate::signal::Signal::Term, pid);
    let started = std::time::Instant::now();
    while matches!(owned.child.try_wait(), Ok(None)) && started.elapsed() < Duration::from_secs(20)
    {
        thread::sleep(Duration::from_millis(200));
    }
    if matches!(owned.child.try_wait(), Ok(None)) {
        let _ = crate::signal::signal_group(crate::signal::Signal::Kill, pid);
    }
    let _ = owned.child.wait();
    if let Some(tracked) = owned.tracked.take()
        && let Err(error) = tracked.forget()
    {
        eprintln!("live: service process cleanup: {error}");
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn tail(path: &Path) -> String {
    const LIMIT: usize = 2000;
    let Ok(mut file) = fs::File::open(path) else {
        return format!("missing {}", path.display());
    };
    let Ok(len) = file.metadata().map(|meta| meta.len()) else {
        return format!("missing {}", path.display());
    };
    let start = len.saturating_sub(LIMIT as u64);
    if file.seek(std::io::SeekFrom::Start(start)).is_err() {
        return format!("missing {}", path.display());
    }
    let mut bytes = [0u8; LIMIT];
    let Ok(read) = file.read(&mut bytes) else {
        return format!("missing {}", path.display());
    };
    let mut skip = 0;
    if start > 0 {
        while skip < read && (bytes[skip] & 0b1100_0000) == 0b1000_0000 {
            skip += 1;
        }
    }
    String::from_utf8_lossy(&bytes[skip..read]).into_owned()
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum Engine {
    Mysql,
    Postgres,
}

#[cfg(target_os = "linux")]
impl Engine {
    fn label(self) -> &'static str {
        match self {
            Engine::Mysql => "mysql",
            Engine::Postgres => "postgres",
        }
    }

    fn provider(self) -> &'static str {
        match self {
            Engine::Mysql => "OpenSim.Data.MySQL.dll:MySQLPresenceData",
            Engine::Postgres => "OpenSim.Data.PGSQL.dll:PGSQLPresenceData",
        }
    }
}

#[cfg(target_os = "linux")]
fn shared_engine(engine: Engine) -> Result<String, String> {
    // The SQLite compare releases its claim before SQL starts.
    let _state = crate::grid_state::claim()?;
    let run = live::scratch_run().join(format!("presence-{}", engine.label()));
    fs::create_dir_all(&run)
        .map_err(|error| format!("could not create {}: {error}", run.display()))?;
    let names = presence_database_names(engine.label(), std::process::id());
    let mut created = Vec::new();
    let outcome = (|| {
        for name in &names {
            create_database(engine, name)?;
            created.push(name.clone());
            install_presence_schema(engine, name)?;
        }
        let [left, right, shared] = &names;
        seed_session(engine, left)?;
        seed_session(engine, right)?;
        let csharp = presence_sequence(engine, left, "csharp", &run)?;
        let ferroan = presence_sequence(engine, right, "ferroan", &run)?;
        if csharp != ferroan {
            return Err(format!(
                "separate {} rows differ\ncsharp:\n{csharp}\nferroan:\n{ferroan}",
                engine.label()
            ));
        }
        seed_session(engine, shared)?;
        shared_report(engine, shared, &run)?;
        Ok(format!(
            "{}: separate rows match and the shared table was read from the other side",
            engine.label()
        ))
    })();
    for name in &created {
        if let Err(error) = drop_database(engine, name) {
            eprintln!("live: presence cleanup {name}: {error}");
        }
    }
    outcome
}

/// One database per side, plus the shared table, named for this process.
#[cfg(any(target_os = "linux", test))]
fn presence_database_names(label: &str, run_id: u32) -> [String; 3] {
    ["c", "r", "s"].map(|role| format!("q26fp_{label}_{run_id}_{role}"))
}

#[cfg(target_os = "linux")]
fn presence_sequence(
    engine: Engine,
    database: &str,
    name: &str,
    run: &Path,
) -> Result<String, String> {
    let port = live::allocate_port()?;
    let log = run.join(format!("{name}.log"));
    let mut server = start_sql_presence(engine, database, name, port, &log, run)?;
    let result = (|| {
        wait_listen(&mut server, name, port, &log)?;
        if name == "csharp" {
            wait_for_log(
                &mut server,
                &log,
                "PresenceServiceConnector loaded successfully",
            )?;
        }
        let before = post_form(
            port,
            "/presence",
            &format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagent&SessionID={SESSION}"),
        )?;
        let reported = post_form(
            port,
            "/presence",
            &format!(
                "VERSIONMIN=1&VERSIONMAX=1&METHOD=report&SessionID={SESSION}&RegionID={PRESENCE_REGION_2}"
            ),
        )?;
        let after = post_form(
            port,
            "/presence",
            &format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagent&SessionID={SESSION}"),
        )?;
        let row = dump_presence(engine, database)?;
        let logged_out = post_form(
            port,
            "/presence",
            &format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=logout&SessionID={SESSION}"),
        )?;
        let gone = post_form(
            port,
            "/presence",
            &format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagent&SessionID={SESSION}"),
        )?;
        let left = count_presence(engine, database)?;
        Ok(format!(
            "{}\n{}\n{}\n{row}\n{}\n{}\nleft {left}",
            canonical(&before, fold_none),
            canonical(&reported, fold_none),
            canonical(&after, fold_none),
            canonical(&logged_out, fold_none),
            canonical(&gone, fold_none),
        ))
    })();
    stop_running(&mut server);
    result
}

#[cfg(target_os = "linux")]
fn shared_report(engine: Engine, database: &str, run: &Path) -> Result<(), String> {
    let rust_port = live::allocate_port()?;
    let csharp_port = live::allocate_port()?;
    let mut rust = start_sql_presence(
        engine,
        database,
        "shared-rust",
        rust_port,
        &run.join("shared-rust.log"),
        run,
    )?;
    let mut csharp = start_sql_presence(
        engine,
        database,
        "shared-csharp",
        csharp_port,
        &run.join("shared-csharp.log"),
        run,
    )?;
    let result = (|| {
        wait_listen(
            &mut rust,
            "ferroan",
            rust_port,
            &run.join("shared-rust.log"),
        )?;
        wait_listen(
            &mut csharp,
            "csharp",
            csharp_port,
            &run.join("shared-csharp.log"),
        )?;
        wait_for_log(
            &mut csharp,
            &run.join("shared-csharp.log"),
            "PresenceServiceConnector loaded successfully",
        )?;
        let reported = post_form(
            rust_port,
            "/presence",
            &format!(
                "VERSIONMIN=1&VERSIONMAX=1&METHOD=report&SessionID={SESSION}&RegionID={PRESENCE_REGION_2}"
            ),
        )?;
        if !reported.body.contains("Success") {
            return Err(format!(
                "rust report did not succeed: {}",
                clip(&reported.body)
            ));
        }
        let seen = post_form(
            csharp_port,
            "/presence",
            &format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagent&SessionID={SESSION}"),
        )?;
        if !seen.body.contains(PRESENCE_REGION_2) {
            return Err(format!(
                "csharp did not read the rust report: {}",
                clip(&seen.body)
            ));
        }
        let logged_out = post_form(
            csharp_port,
            "/presence",
            &format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=logout&SessionID={SESSION}"),
        )?;
        if !logged_out.body.contains("Success") {
            return Err(format!(
                "csharp logout did not succeed: {}",
                clip(&logged_out.body)
            ));
        }
        let left = count_presence(engine, database)?;
        if left != "0" {
            return Err(format!(
                "shared table still has {left} rows after csharp logout"
            ));
        }
        // The reporter keeps its session cache for 300 seconds. A new process
        // reads the shared table.
        stop_running(&mut rust);
        let again = live::allocate_port()?;
        let again_log = run.join("shared-rust-again.log");
        let mut fresh = start_sql_presence(
            engine,
            database,
            "shared-rust-again",
            again,
            &again_log,
            run,
        )?;
        let fresh_result = (|| {
            wait_listen(&mut fresh, "ferroan", again, &again_log)?;
            let gone = post_form(
                again,
                "/presence",
                &format!("VERSIONMIN=1&VERSIONMAX=1&METHOD=getagent&SessionID={SESSION}"),
            )?;
            if !gone.body.contains(">null<") {
                return Err(format!(
                    "a fresh rust process still sees the session csharp logged out: {}",
                    clip(&gone.body)
                ));
            }
            Ok(())
        })();
        stop_running(&mut fresh);
        fresh_result
    })();
    stop_running(&mut rust);
    stop_running(&mut csharp);
    result
}

#[cfg(target_os = "linux")]
fn start_sql_presence(
    engine: Engine,
    database: &str,
    name: &str,
    port: u16,
    log: &Path,
    run: &Path,
) -> Result<Running, String> {
    let empty = run.join(format!("{name}-empty"));
    fs::create_dir_all(&empty)
        .map_err(|error| format!("could not create {}: {error}", empty.display()))?;
    let ini_path = run.join(format!("{name}.ini"));
    let connection = if name.contains("csharp") {
        csharp_connection(engine, database)
    } else {
        ferroan_connection(engine, database)
    };
    let module = "OpenSim.Services.PresenceService.dll:PresenceService";
    let storage = format!(
        "    StorageProvider = \"{}\"\n    ConnectionString = \"{connection}\"\n",
        engine.provider()
    );
    let ini = if name.contains("csharp") {
        let binary_ready = live::grid_server_binary();
        if !binary_ready.is_file() {
            return Err("run cargo xtask live build first".to_string());
        }
        format!(
            "[Const]\n    BaseHostname = \"127.0.0.1\"\n    PublicPort = \"{port}\"\n    \
             PrivatePort = \"{port}\"\n\n[Startup]\n    RegistryLocation = \".\"\n    \
             ConsoleHistoryFileEnabled = false\n    EnableRobustSelfsignedCertSupport = false\n\n\
             [Network]\n    port = {port}\n    bind_ip_address = \"127.0.0.1\"\n\n\
             [ServiceList]\n    PresenceServiceConnector = \
             \"{port}/OpenSim.Server.Handlers.dll:PresenceServiceConnector\"\n\n\
             [PresenceService]\n    LocalServiceModule = \"{module}\"\n{storage}"
        )
    } else {
        format!(
            "[Network]\n    port = {port}\n    bind_ip_address = \"127.0.0.1\"\n\n\
             [PresenceService]\n    LocalServiceModule = \"{module}\"\n{storage}"
        )
    };
    live::write_secret(&ini_path, &ini)?;
    if name.contains("csharp") {
        let binary = live::grid_server_binary();
        spawn_running(
            &binary,
            &[
                "--inimaster",
                ini_path.to_str().ok_or("service ini path is not utf-8")?,
                "--inidirectory",
                empty.to_str().ok_or("service config path is not utf-8")?,
                "--console",
                "basic",
            ],
            binary.parent().unwrap_or(Path::new(".")),
            log,
            true,
        )
    } else {
        let binary = live::build_binary("ferroan-robust")?;
        spawn_running(
            &binary,
            &[
                "--inimaster",
                ini_path.to_str().ok_or("service ini path is not utf-8")?,
                "--inidirectory",
                empty.to_str().ok_or("service config path is not utf-8")?,
            ],
            &repo_root(),
            log,
            false,
        )
    }
}

#[cfg(target_os = "linux")]
fn csharp_connection(engine: Engine, database: &str) -> String {
    match engine {
        Engine::Mysql => format!(
            "Server=127.0.0.1;Port=13306;Database={database};User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false"
        ),
        Engine::Postgres => format!(
            "Server=127.0.0.1;Port=15432;Database={database};User Id=ferroan;Password=ferroan;SSL Mode=Disable;Pooling=false"
        ),
    }
}

#[cfg(target_os = "linux")]
fn ferroan_connection(engine: Engine, database: &str) -> String {
    match engine {
        Engine::Mysql => format!(
            "Server=127.0.0.1;Port=13306;Database={database};User ID=ferroan;Password=ferroan;SslMode=None"
        ),
        Engine::Postgres => format!(
            "Server=127.0.0.1;Port=15432;Database={database};User Id=ferroan;Password=ferroan;SSL Mode=Disable"
        ),
    }
}

#[cfg(target_os = "linux")]
fn create_database(engine: Engine, name: &str) -> Result<(), String> {
    if !valid_db_name(name) {
        return Err(format!("refusing database name {name}"));
    }
    match engine {
        Engine::Mysql => docker_mysql(&format!(
            "CREATE DATABASE {name} CHARACTER SET utf8mb3 COLLATE utf8mb3_general_ci; GRANT ALL ON {name}.* TO 'ferroan'@'%'; FLUSH PRIVILEGES;"
        )),
        Engine::Postgres => docker_psql("postgres", &format!("CREATE DATABASE {name};")),
    }
}

#[cfg(target_os = "linux")]
fn install_presence_schema(engine: Engine, name: &str) -> Result<(), String> {
    match engine {
        Engine::Mysql => docker_mysql_db(
            name,
            "CREATE TABLE migrations (name varchar(100), version int);\n\
             INSERT INTO migrations VALUES ('migrations', 1), ('Presence', 4);\n\
             CREATE TABLE Presence (\n\
               UserID varchar(255) NOT NULL,\n\
               RegionID char(36) NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000',\n\
               SessionID char(36) NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000',\n\
               SecureSessionID char(36) NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000',\n\
               LastSeen timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,\n\
               UNIQUE KEY SessionID (SessionID)\n\
             ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb3;",
        ),
        Engine::Postgres => docker_psql(
            name,
            "CREATE TABLE migrations (name varchar(100), version int);\n\
             INSERT INTO migrations VALUES ('migrations', 1), ('Presence', 4);\n\
             CREATE TABLE presence (\n\
               \"UserID\" character varying(255) NOT NULL,\n\
               \"RegionID\" uuid NOT NULL,\n\
               \"SessionID\" uuid NOT NULL,\n\
               \"SecureSessionID\" uuid NOT NULL,\n\
               \"LastSeen\" timestamp without time zone\n\
             );\n\
             CREATE UNIQUE INDEX sessionid ON presence (\"SessionID\");",
        ),
    }
}

#[cfg(target_os = "linux")]
fn seed_session(engine: Engine, database: &str) -> Result<(), String> {
    let sql = match engine {
        Engine::Mysql => format!(
            "INSERT INTO Presence (UserID, RegionID, SessionID, SecureSessionID) VALUES ('{PRESENCE_USER}', '{PRESENCE_REGION}', '{SESSION}', '{SECURE}');"
        ),
        Engine::Postgres => format!(
            "INSERT INTO presence (\"UserID\", \"RegionID\", \"SessionID\", \"SecureSessionID\") VALUES ('{PRESENCE_USER}', '{PRESENCE_REGION}', '{SESSION}', '{SECURE}');"
        ),
    };
    match engine {
        Engine::Mysql => docker_mysql_db(database, &sql),
        Engine::Postgres => docker_psql(database, &sql),
    }
}

#[cfg(target_os = "linux")]
fn dump_presence(engine: Engine, database: &str) -> Result<String, String> {
    let sql = match engine {
        Engine::Mysql => {
            "SELECT CONCAT(UserID, ' ', RegionID, ' ', SessionID, ' ', IF(LastSeen IS NULL, 'empty', 'clock')) FROM Presence ORDER BY SessionID;"
        }
        Engine::Postgres => {
            "SELECT \"UserID\" || ' ' || \"RegionID\" || ' ' || \"SessionID\" || ' ' || CASE WHEN \"LastSeen\" IS NULL THEN 'empty' ELSE 'clock' END FROM presence ORDER BY \"SessionID\";"
        }
    };
    match engine {
        Engine::Mysql => docker_mysql_query(database, sql),
        Engine::Postgres => docker_psql_query(database, sql),
    }
}

#[cfg(target_os = "linux")]
fn count_presence(engine: Engine, database: &str) -> Result<String, String> {
    let sql = match engine {
        Engine::Mysql => "SELECT COUNT(*) FROM Presence;",
        Engine::Postgres => "SELECT COUNT(*) FROM presence;",
    };
    match engine {
        Engine::Mysql => docker_mysql_query(database, sql),
        Engine::Postgres => docker_psql_query(database, sql),
    }
}

#[cfg(target_os = "linux")]
fn drop_database(engine: Engine, name: &str) -> Result<(), String> {
    if !valid_db_name(name) {
        return Err(format!("refusing database name {name}"));
    }
    match engine {
        Engine::Mysql => docker_mysql(&format!("DROP DATABASE IF EXISTS {name};")),
        Engine::Postgres => docker_psql(
            "postgres",
            &format!("DROP DATABASE IF EXISTS {name} WITH (FORCE);"),
        ),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn valid_db_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

#[cfg(target_os = "linux")]
fn docker_mysql(sql: &str) -> Result<(), String> {
    docker_exec(
        "ferroan-q20-mysql",
        &[
            "mysql",
            "-uroot",
            "--batch",
            "--skip-column-names",
            "-e",
            sql,
        ],
        true,
    )
    .map(|_| ())
}

#[cfg(target_os = "linux")]
fn docker_mysql_db(database: &str, sql: &str) -> Result<(), String> {
    docker_exec(
        "ferroan-q20-mysql",
        &[
            "mysql",
            "-uroot",
            "--batch",
            "--skip-column-names",
            database,
            "-e",
            sql,
        ],
        true,
    )
    .map(|_| ())
}

#[cfg(target_os = "linux")]
fn docker_mysql_query(database: &str, sql: &str) -> Result<String, String> {
    docker_exec(
        "ferroan-q20-mysql",
        &[
            "mysql",
            "-uroot",
            "--batch",
            "--skip-column-names",
            database,
            "-e",
            sql,
        ],
        true,
    )
}

#[cfg(target_os = "linux")]
fn docker_psql(database: &str, sql: &str) -> Result<(), String> {
    docker_exec(
        "ferroan-q20-postgres",
        &[
            "psql",
            "-U",
            "ferroan",
            "-d",
            database,
            "-v",
            "ON_ERROR_STOP=1",
            "-c",
            sql,
        ],
        false,
    )
    .map(|_| ())
}

#[cfg(target_os = "linux")]
fn docker_psql_query(database: &str, sql: &str) -> Result<String, String> {
    docker_exec(
        "ferroan-q20-postgres",
        &[
            "psql",
            "-U",
            "ferroan",
            "-d",
            database,
            "-v",
            "ON_ERROR_STOP=1",
            "-tA",
            "-c",
            sql,
        ],
        false,
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn docker_exec(
    container: &str,
    args: &[&str],
    mysql_password: bool,
) -> Result<String, String> {
    let mut command = Command::new("docker");
    command.arg("exec");
    if mysql_password {
        command.arg("-e").arg("MYSQL_PWD=ferroan");
    }
    command.arg(container).args(args);
    let (stdout, stderr, status) = capped_command(&mut command)?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        return Err(format!(
            "docker exec failed: {}",
            stderr.chars().take(500).collect::<String>()
        ));
    }
    Ok(String::from_utf8_lossy(&stdout).trim().to_string())
}

/// Read both pipes until `http.query-bytes`. Past that, drain and refuse.
#[cfg(target_os = "linux")]
fn capped_command(
    command: &mut Command,
) -> Result<(Vec<u8>, Vec<u8>, std::process::ExitStatus), String> {
    let cap = ferroan_http::MAX_QUERY_BYTES;
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not run command: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "command has no stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "command has no stderr".to_string())?;
    let out_thread = thread::spawn(move || read_capped(stdout, cap));
    let err_thread = thread::spawn(move || read_capped(stderr, cap));
    let status = child
        .wait()
        .map_err(|error| format!("could not wait for command: {error}"))?;
    let stdout = out_thread
        .join()
        .map_err(|_| "stdout reader stopped".to_string())?;
    let stderr = err_thread
        .join()
        .map_err(|_| "stderr reader stopped".to_string())?;
    Ok((stdout?, stderr?, status))
}

#[cfg(target_os = "linux")]
fn read_capped(mut reader: impl Read, cap: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let read = match reader.read(&mut buf) {
            Ok(0) => return Ok(out),
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("could not read command output: {error}")),
        };
        if out.len().saturating_add(read) > cap {
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            return Err(format!("command output exceeds http.query-bytes ({cap})"));
        }
        out.extend_from_slice(&buf[..read]);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        agentprefs_forms, clip, fold_griduser_xml, griduser_forms, presence_database_names,
        presence_null_forms, time_token, valid_db_name,
    };

    #[test]
    fn the_three_scripts_cover_the_handler_methods() {
        let griduser = griduser_forms();
        assert_eq!(griduser.len(), 13);
        assert!(
            griduser
                .iter()
                .any(|body| body.contains("METHOD=loggedin&"))
        );
        assert!(griduser.iter().any(|body| body.contains("loggedoutregion")));
        assert!(griduser.iter().any(|body| body.contains("AgentIDs[]=")));
        assert!(
            griduser
                .iter()
                .any(|body| body.contains("RegionID=00000000-0000-0000-0000-000000000000"))
        );

        let prefs = agentprefs_forms();
        assert_eq!(prefs.len(), 10);
        assert!(
            prefs
                .iter()
                .any(|body| body.contains("METHOD=setagentprefs"))
        );
        assert!(
            prefs
                .iter()
                .any(|body| body.contains("METHOD=getagentlang"))
        );
        assert!(prefs.iter().any(|body| body.contains("PrincipalID={")));

        let presence = presence_null_forms();
        assert!(presence.iter().any(|body| body.contains("METHOD=login")));
        assert!(presence.iter().any(|body| body.contains("METHOD=report")));
        assert!(presence.iter().any(|body| body.contains("METHOD=logout&")));
        assert!(
            presence
                .iter()
                .any(|body| body.contains("METHOD=logoutregion"))
        );
        assert!(
            presence
                .iter()
                .any(|body| body.contains("METHOD=getagents"))
        );
    }

    #[test]
    fn griduser_clocks_fold_and_the_epoch_stays_one_token() {
        let body = "<Login>11/22/2026 5:14:43\u{202f}AM</Login><Logout>1/1/1970 12:00:00\u{202f}AM</Logout>";
        assert_eq!(
            fold_griduser_xml(body),
            "<Login>clock</Login><Logout>epoch</Logout>"
        );
        assert_eq!(time_token("01/01/1970 00:00:00"), "epoch");
        assert_eq!(time_token("1/1/1970 12:00:00 AM"), "epoch");
        assert_eq!(time_token("1970-01-01 00:00:00"), "epoch");
        assert_eq!(time_token("1700000000"), "clock");
        assert_eq!(time_token("0"), "epoch");
        assert_eq!(time_token("11/22/2026 5:14:43 AM"), "clock");
        assert_ne!(time_token("not-a-date"), "clock");
        assert_ne!(time_token("11/22/2026 99:99:99 AM"), "clock");
        assert_ne!(time_token("999999999999999999999"), "epoch");
        assert_ne!(time_token("12"), "clock");
        assert_ne!(time_token("02/31/2026 12:34:56"), "clock");
        assert_ne!(time_token("2/31/2026 12:34:56 AM"), "clock");
        assert_ne!(time_token("02/29/2026 12:34:56"), "clock");
        assert_ne!(time_token("02/29/1900 00:00:00"), "clock");
        assert_eq!(time_token("02/29/2024 12:34:56"), "clock");
        assert_eq!(time_token("02/29/2000 12:34:56"), "clock");
        assert_eq!(time_token("4/30/2026 1:02:03 PM"), "clock");
        assert_ne!(time_token("4/31/2026 1:02:03 PM"), "clock");

        let mut body = "a".repeat(1999);
        body.push('é');
        body.push_str("tail");
        let clipped = clip(&body);
        assert!(clipped.ends_with('…'));
        assert!(!clipped.contains('é'));
    }

    #[test]
    fn presence_databases_are_named_for_the_run() {
        let first = presence_database_names("mysql", 4242);
        let second = presence_database_names("mysql", 4243);
        assert_ne!(first, second);
        assert!(first.iter().all(|name| valid_db_name(name)));
        assert!(second.iter().all(|name| valid_db_name(name)));
        assert!(first.iter().all(|name| name.contains("_4242_")));
        assert!(!first.iter().any(|name| name == "q26fp_mysql_c"));
    }
}
