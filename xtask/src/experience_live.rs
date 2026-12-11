// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `cargo xtask live experience` (P5.51, Q640): the harness starts the
//! pinned C# Robust with `ExperienceServiceConnector` enabled — the
//! `[ServiceList]` line `GridServer.ini.example` 128 comments out at Pin10 —
//! and a MySQL `Experience` store, then replays the committed Pin10 capture
//! in `fixtures/experience/service-mysql.json` against the live process and
//! compares every recorded status, content type and body byte.
//!
//! No Ferroan store is built or started here. The Ferroan Experience service
//! is P1.12 and replays the same capture in `crates/ferroan-services`; this
//! command proves the harness can start the service the region rows below
//! (P5.51a onward) call through the remote connector. The store constructor
//! runs the pin's `Experience` migration, so a fresh database per run is the
//! whole of the store setup.
//!
//! The capture was recorded from the pinned handlers on a loopback
//! `BaseHttpServer`, the server class GridServer also serves through
//! (`Program.cs` 187), so the recorded steps include the three the server
//! answers from its own path and method lookup (`get method`, `put method`
//! and `prefix path`). This command runs the real Robust, so it replays
//! every recorded step.

use std::process::ExitCode;

use crate::live;

#[cfg(any(target_os = "linux", test))]
use std::fs;
#[cfg(target_os = "linux")]
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
#[cfg(any(target_os = "linux", test))]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;

#[cfg(any(target_os = "linux", test))]
use serde_json::Value;

#[cfg(any(target_os = "linux", test))]
use crate::form_compare;

/// `docs/LIMITS.md` `capture.file-bytes`. The committed capture is about
/// 57 KiB; a longer file fails the run.
#[cfg(any(target_os = "linux", test))]
const CAPTURE_LIMIT: u64 = 64 * 1024 * 1024;

/// The connector the shipped grid ini comments out
/// (`GridServer.ini.example` 128 at Pin10), its service module, and the
/// store: MySQL only, the only Experience store the pin has.
#[cfg(any(target_os = "linux", test))]
const CONNECTOR: &str = "ExperienceServiceConnector";
#[cfg(any(target_os = "linux", test))]
const SERVICE_MODULE: &str = "OpenSim.Services.ExperienceService.dll:ExperienceService";
#[cfg(any(target_os = "linux", test))]
const STORE: &str = "OpenSim.Data.MySQL.dll:MySqlExperienceData";

#[cfg(target_os = "linux")]
pub(crate) fn run() -> ExitCode {
    live::finish(run_inner())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn run() -> ExitCode {
    live::finish(Err("cargo xtask live runs on Linux".to_string()))
}

#[cfg(target_os = "linux")]
fn run_inner() -> Result<String, String> {
    if let Some(pid) = live::standalone_is_up()? {
        return Err(format!(
            "the harness is already up (pid {pid}); cargo xtask live down stops an interrupted run"
        ));
    }
    let _state = crate::grid_state::claim()?;
    live::ensure_region_built()?;
    let (pin, steps) = read_capture()?;
    let run_dir = live::scratch_run();
    fs::create_dir_all(&run_dir)
        .map_err(|error| format!("could not create {}: {error}", run_dir.display()))?;
    let mysql_port = live::allocate_port()?;
    let mysql = start_mysql(mysql_port)?;
    let database = format!("q640_experience_{}", std::process::id());
    create_database(&mysql.name, &database)?;
    let port = live::allocate_port()?;
    let log = run_dir.join("experience-csharp.log");
    let mut server = start_robust(port, mysql_port, &database, &run_dir, &log)?;
    let outcome = (|| {
        form_compare::wait_listen(&mut server, "experience", port, &log)?;
        form_compare::wait_for_log(
            &mut server,
            &log,
            &format!("{CONNECTOR} loaded successfully"),
        )?;
        println!(
            "live: experience Robust on http://127.0.0.1:{port} (MySQL on 127.0.0.1:{mysql_port})"
        );
        let mut count = 0;
        for step in &steps {
            let headers: Vec<(&str, &str)> = if step.shard {
                vec![("X-SecondLife-Shard", "fixture")]
            } else {
                Vec::new()
            };
            let reply = form_compare::post_request(
                port,
                &step.target,
                &step.method,
                step.body.as_deref(),
                &headers,
            )
            .map_err(|error| {
                format!(
                    "step {} ({}) failed: {error}\n{}",
                    step.index,
                    step.label,
                    scrub(&form_compare::tail(&log))
                )
            })?;
            compare_step(step, reply.status, &reply.content_type, &reply.body)
                .map_err(|error| format!("{error}\n{}", scrub(&form_compare::tail(&log))))?;
            count += 1;
        }
        Ok(count)
    })();
    form_compare::stop_running(&mut server);
    // The container guard drops here and removes the database with it.
    outcome.map(|count| {
        format!("experience: match ({count} http records against the MySQL capture at {pin})")
    })
}

/// The Robust ini: the shipped grid ini's commented line, uncommented, over
/// a MySQL `Experience` store. `[ExperienceService]` overrides
/// `[DatabaseService]` when both exist (`ExperienceServiceBase.cs` 18–45);
/// no `[DatabaseService]` is present, so the section alone names the store.
#[cfg(any(target_os = "linux", test))]
fn robust_ini(port: u16, mysql_port: u16, database: &str) -> Result<String, String> {
    if !form_compare::valid_db_name(database) {
        return Err(format!("refusing database name {database:?}"));
    }
    let connection = connection_string(mysql_port, database);
    Ok(format!(
        "[Const]\n    BaseHostname = \"127.0.0.1\"\n    PublicPort = \"{port}\"\n    \
         PrivatePort = \"{port}\"\n\n[Startup]\n    RegistryLocation = \".\"\n    \
         ConsoleHistoryFileEnabled = false\n    EnableRobustSelfsignedCertSupport = false\n\n\
         [Network]\n    port = {port}\n    bind_ip_address = \"127.0.0.1\"\n\n\
         [ServiceList]\n    {CONNECTOR} = \
         \"{port}/OpenSim.Server.Handlers.dll:{CONNECTOR}\"\n\n\
         [ExperienceService]\n    LocalServiceModule = \"{SERVICE_MODULE}\"\n    \
         StorageProvider = \"{STORE}\"\n    ConnectionString = \"{connection}\""
    ))
}

#[cfg(any(target_os = "linux", test))]
fn connection_string(mysql_port: u16, database: &str) -> String {
    format!(
        "Server=127.0.0.1;Port={mysql_port};Database={database};User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false"
    )
}

/// One recorded request and reply of `fixtures/experience/service-mysql.json`.
#[cfg(any(target_os = "linux", test))]
struct Step {
    index: usize,
    label: String,
    method: String,
    target: String,
    body: Option<String>,
    shard: bool,
    status: u16,
    content_type: String,
    reply: Vec<u8>,
}

/// Read the committed capture, check it is the MySQL recording of the pin the
/// harness builds, and parse every step. The file is read under
/// `capture.file-bytes`.
#[cfg(any(target_os = "linux", test))]
fn read_capture() -> Result<(String, Vec<Step>), String> {
    let path = crate::repo_root().join("fixtures/experience/service-mysql.json");
    let text = read_capped_file(&path)?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("{} is not JSON: {error}", path.display()))?;
    let pin = live::read_pin()?;
    let steps_value = validate_capture(&value, &pin)?;
    let mut steps = Vec::with_capacity(steps_value.len());
    for (index, step) in steps_value.iter().enumerate() {
        steps.push(parse_step(index + 1, step)?);
    }
    Ok((pin, steps))
}

/// The capture-level checks, split out of the file reader so the refusals take
/// a parsed value and are testable: the capture must be the MySQL recording of
/// the pin the harness builds, with at least one recorded step. Returns the
/// steps for [`parse_step`].
#[cfg(any(target_os = "linux", test))]
fn validate_capture<'a>(value: &'a Value, expected_pin: &str) -> Result<&'a [Value], String> {
    let backend = value
        .get("backend")
        .and_then(Value::as_str)
        .ok_or("the capture has no backend")?;
    if backend != "mysql" {
        return Err(format!(
            "the capture backend is {backend}; the experience service is MySQL only"
        ));
    }
    let recorded = value
        .get("pin")
        .and_then(Value::as_str)
        .ok_or("the capture has no pin")?;
    if recorded != expected_pin {
        return Err(format!(
            "the capture was recorded at {recorded}; the harness builds {expected_pin}; regenerate it with cargo xtask experience service-generate"
        ));
    }
    let steps = value
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("the capture has no steps")?;
    if steps.is_empty() {
        return Err("the capture has no steps".to_string());
    }
    Ok(steps)
}

#[cfg(any(target_os = "linux", test))]
fn parse_step(index: usize, value: &Value) -> Result<Step, String> {
    let text = |name: &str| -> Result<String, String> {
        value
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("step {index} has no usable {name}"))
    };
    let label = text("label")?;
    if label.is_empty() || label.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(format!("step {index} has an unusable label"));
    }
    let at = format!(" ({label})");
    let method = text("method")?;
    if method.is_empty() || !method.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(format!(
            "step {index}{at} has an unusable method {method:?}"
        ));
    }
    let target = text("target")?;
    if !target.starts_with('/')
        || target
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
    {
        return Err(format!(
            "step {index}{at} has an unusable target {target:?}"
        ));
    }
    let body = match value.get("body") {
        None | Some(Value::Null) => None,
        Some(Value::String(body)) => Some(body.clone()),
        _ => return Err(format!("step {index}{at} has an unusable body")),
    };
    let shard = value
        .get("shard")
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("step {index}{at} has no shard flag"))?;
    let status = value
        .get("status")
        .and_then(Value::as_u64)
        .and_then(|status| u16::try_from(status).ok())
        .ok_or_else(|| format!("step {index}{at} has an unusable status"))?;
    let content_type = text("contentType")?;
    let reply_text = text("reply")?;
    let reply = hex_decode(&reply_text, &format!("step {index}{at}"))?;
    Ok(Step {
        index,
        label,
        method,
        target,
        body,
        shard,
        status,
        content_type,
        reply,
    })
}

/// The capture stores .NET's `ContentType.ToString()`, which joins the type
/// and its parameters with `"; "`. The wire header may omit that space (the
/// `put method` step answers `text/html;charset=UTF-8`). Whitespace around
/// `;` carries no meaning in a content type, so both sides are normalized
/// before the comparison; every other character still has to match.
#[cfg(any(target_os = "linux", test))]
fn canonical_content_type(value: &str) -> String {
    value
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Compare one live reply with the recorded one. Every field the capture
/// records is compared, and the bodies are compared as bytes.
#[cfg(any(target_os = "linux", test))]
fn compare_step(step: &Step, status: u16, content_type: &str, body: &str) -> Result<(), String> {
    if status != step.status {
        return Err(format!(
            "step {} ({}) status: the capture says {}, the live service answered {}",
            step.index, step.label, step.status, status
        ));
    }
    if canonical_content_type(content_type) != canonical_content_type(&step.content_type) {
        return Err(format!(
            "step {} ({}) content type: the capture says {:?}, the live service answered {:?}",
            step.index, step.label, step.content_type, content_type
        ));
    }
    if body.as_bytes() != step.reply.as_slice() {
        return Err(format!(
            "step {} ({}) body differs\ncapture: {}\nlive: {}",
            step.index,
            step.label,
            form_compare::clip(&String::from_utf8_lossy(&step.reply)),
            form_compare::clip(body),
        ));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn hex_decode(text: &str, what: &str) -> Result<Vec<u8>, String> {
    if text.len() > 2 * ferroan_http::MAX_QUERY_BYTES {
        return Err(format!(
            "{what} reply exceeds http.query-bytes ({} bytes)",
            ferroan_http::MAX_QUERY_BYTES
        ));
    }
    if !text.len().is_multiple_of(2) {
        return Err(format!("{what} reply hex has an odd length"));
    }
    let mut bytes = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().chunks(2) {
        let high = nibble(pair[0]).ok_or_else(|| format!("{what} reply hex is not hex"))?;
        let low = nibble(pair[1]).ok_or_else(|| format!("{what} reply hex is not hex"))?;
        bytes.push(high * 16 + low);
    }
    Ok(bytes)
}

#[cfg(any(target_os = "linux", test))]
fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Cut an error text at the first `password`, as the oracle's `Steps.Scrub`
/// does, so a connection string never reaches the report.
#[cfg(any(target_os = "linux", test))]
fn scrub(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    match lower.find("password") {
        Some(at) => format!("{}password=redacted", &text[..at]),
        None => text.to_string(),
    }
}

#[cfg(any(target_os = "linux", test))]
fn read_capped_file(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path)
        .map_err(|error| format!("could not open {}: {error}", path.display()))?;
    let bytes = read_capped(file, CAPTURE_LIMIT, path)?;
    String::from_utf8(bytes).map_err(|error| format!("{} is not utf-8: {error}", path.display()))
}

/// Read a whole reader under a byte cap: at most `limit + 1` bytes are read,
/// and a reader holding more than `limit` fails with the `capture.file-bytes`
/// limit id. The cap is a parameter so the oversize refusal runs in the tests
/// on a small file; [`read_capped_file`] passes [`CAPTURE_LIMIT`].
#[cfg(any(target_os = "linux", test))]
fn read_capped(reader: impl std::io::Read, limit: u64, what: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read {}: {error}", what.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "{} exceeds {} ({limit} bytes)",
            what.display(),
            ferroan_diag::CAPTURE_FILE_BYTES
        ));
    }
    Ok(bytes)
}

/// The MySQL container this run owns. Its drop removes it, and the database
/// inside it with it.
#[cfg(target_os = "linux")]
struct Mysql {
    name: String,
}

#[cfg(target_os = "linux")]
impl Drop for Mysql {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(target_os = "linux")]
fn start_mysql(port: u16) -> Result<Mysql, String> {
    let name = format!("ferroan-experience-mysql-{port}");
    let _ = Command::new("docker")
        .args(["rm", "-f", &name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    println!("$ docker run --name {name} -p 127.0.0.1:{port}:3306 mysql:8.4");
    let status = Command::new("docker")
        .args([
            "run",
            "-d",
            "--name",
            &name,
            "-e",
            "MYSQL_ROOT_PASSWORD=ferroan",
            "-e",
            "MYSQL_DATABASE=ferroan",
            "-e",
            "MYSQL_USER=ferroan",
            "-e",
            "MYSQL_PASSWORD=ferroan",
            "-p",
            &format!("127.0.0.1:{port}:3306"),
            "mysql:8.4",
            "--character-set-server=utf8mb3",
            "--collation-server=utf8mb3_general_ci",
        ])
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("could not run docker: {error}"))?;
    if !status.success() {
        let _ = Command::new("docker")
            .args(["rm", "-f", &name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return Err(format!("docker run exited with {status}"));
    }
    let mysql = Mysql { name };
    // Over TCP: the image's first-start server answers on its socket only
    // (`--skip-networking`) and then restarts, so a socket ping can pass
    // before the published port accepts the seed.
    for _ in 0..90 {
        let ready = Command::new("docker")
            .args([
                "exec",
                &mysql.name,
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
        if matches!(ready, Ok(status) if status.success()) && port_open(port) {
            return Ok(mysql);
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err("the MySQL container did not become ready".to_string())
}

#[cfg(target_os = "linux")]
fn port_open(port: u16) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok()
}

#[cfg(target_os = "linux")]
fn create_database(container: &str, database: &str) -> Result<(), String> {
    if !form_compare::valid_db_name(database) {
        return Err(format!("refusing database name {database:?}"));
    }
    form_compare::docker_exec(
        container,
        &[
            "mysql",
            "-uroot",
            "--batch",
            "--skip-column-names",
            "-e",
            &format!(
                "CREATE DATABASE {database} CHARACTER SET utf8mb3 COLLATE utf8mb3_general_ci; \
                 GRANT ALL ON {database}.* TO 'ferroan'@'%'; FLUSH PRIVILEGES;"
            ),
        ],
        true,
    )
    .map(|_| ())
}

#[cfg(target_os = "linux")]
fn start_robust(
    port: u16,
    mysql_port: u16,
    database: &str,
    run_dir: &Path,
    log: &Path,
) -> Result<form_compare::Running, String> {
    let binary = live::grid_server_binary();
    if !binary.is_file() {
        return Err("run cargo xtask live build first".to_string());
    }
    let empty = run_dir.join("experience-empty");
    fs::create_dir_all(&empty)
        .map_err(|error| format!("could not create {}: {error}", empty.display()))?;
    let ini_path = run_dir.join("experience-csharp.ini");
    let ini = robust_ini(port, mysql_port, database)?;
    live::write_secret(&ini_path, &ini)?;
    form_compare::spawn_running(
        &binary,
        &[
            "--inimaster",
            ini_path.to_str().ok_or("robust ini path is not utf-8")?,
            "--inidirectory",
            empty
                .to_str()
                .ok_or("empty config directory path is not utf-8")?,
            "--console",
            "basic",
        ],
        binary.parent().unwrap_or(Path::new(".")),
        log,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn robust_ini_names_the_commented_line_and_the_mysql_store() {
        let ini = robust_ini(35750, 13306, "q640_experience_4242").unwrap();
        assert!(
            ini.contains(
                "[ServiceList]\n    ExperienceServiceConnector = \"35750/OpenSim.Server.Handlers.dll:ExperienceServiceConnector\""
            ),
            "{ini}"
        );
        assert!(
            ini.contains("[ExperienceService]\n    LocalServiceModule = \"OpenSim.Services.ExperienceService.dll:ExperienceService\"\n    StorageProvider = \"OpenSim.Data.MySQL.dll:MySqlExperienceData\"\n    ConnectionString = \"Server=127.0.0.1;Port=13306;Database=q640_experience_4242;User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false\""),
            "{ini}"
        );
        assert_eq!(
            ini.matches("ExperienceServiceConnector =").count(),
            1,
            "{ini}"
        );
        assert!(
            !ini.contains("OpenSim.Data.SQLite"),
            "the pin has no SQLite Experience store: {ini}"
        );
    }

    #[test]
    fn robust_ini_refuses_an_unusable_database_name() {
        for name in ["", "Q640", "q640 experience", "a;b", &"x".repeat(41)] {
            assert!(robust_ini(35750, 13306, name).is_err(), "accepted {name:?}");
        }
    }

    #[test]
    fn the_committed_capture_is_the_mysql_recording_of_the_pin() {
        let (pin, steps) = read_capture().unwrap();
        assert_eq!(pin, live::read_pin().unwrap());
        assert_eq!(steps.len(), 80);
        let posts = steps
            .iter()
            .filter(|step| step.method == "POST" && step.target == "/experience")
            .count();
        assert_eq!(posts, 77);
        assert_eq!(steps.iter().filter(|step| step.shard).count(), 1);
        let mut labels: Vec<&str> = steps.iter().map(|step| step.label.as_str()).collect();
        let count = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), count, "duplicate step labels");
        for step in &steps {
            assert!(
                std::str::from_utf8(&step.reply).is_ok(),
                "step {} reply is not utf-8",
                step.index
            );
        }
    }

    /// The capture-level refusals, which `validate_capture` takes as a parsed
    /// value so they need no file: a capture from another backend, another
    /// pin or no steps stops the command. The pin refusal names both revisions
    /// and the regenerate command, as `docs/LIVE.md` promises.
    #[test]
    fn validate_capture_refuses_the_wrong_backend_pin_or_steps() {
        let harness_pin = "7".repeat(40);
        let base = serde_json::json!({
            "backend": "mysql",
            "pin": harness_pin,
            "steps": [
                {
                    "label": "step", "method": "POST", "target": "/experience",
                    "body": "METHOD=getpermissions", "shard": false, "status": 200,
                    "contentType": "application/xml", "reply": "3c3f"
                }
            ]
        });
        let steps = validate_capture(&base, &harness_pin).unwrap();
        assert_eq!(steps.len(), 1);
        for (key, value) in [
            ("backend", serde_json::json!("sqlite")),
            ("backend", serde_json::json!("")),
            ("backend", serde_json::json!(7)),
            ("pin", serde_json::json!("8".repeat(40))),
            ("pin", serde_json::json!("")),
            ("steps", serde_json::json!([])),
            ("steps", serde_json::json!("mysql")),
            ("steps", serde_json::json!(null)),
        ] {
            let mut bad = base.clone();
            let rendered = format!("{key}={value}");
            bad[key] = value;
            assert!(
                validate_capture(&bad, &harness_pin).is_err(),
                "accepted {rendered}"
            );
        }
        for key in ["backend", "pin", "steps"] {
            let mut missing = base.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(
                validate_capture(&missing, &harness_pin).is_err(),
                "accepted a capture without {key}"
            );
        }
        let mut wrong_pin = base.clone();
        wrong_pin["pin"] = serde_json::json!("8".repeat(40));
        let error = validate_capture(&wrong_pin, &harness_pin).unwrap_err();
        assert!(
            error.contains(&"8".repeat(40))
                && error.contains(&harness_pin)
                && error.contains("service-generate"),
            "{error}"
        );
        let mut wrong_backend = base.clone();
        wrong_backend["backend"] = serde_json::json!("sqlite");
        let error = validate_capture(&wrong_backend, &harness_pin).unwrap_err();
        assert!(
            error.contains("sqlite") && error.contains("MySQL only"),
            "{error}"
        );
        let mut empty_steps = base.clone();
        empty_steps["steps"] = serde_json::json!([]);
        let error = validate_capture(&empty_steps, &harness_pin).unwrap_err();
        assert!(error.contains("no steps"), "{error}");
    }

    /// The capture file's byte cap: the same read path the committed capture
    /// takes, on a small file with a small cap. A file one byte over the cap
    /// fails the run with the `capture.file-bytes` limit id, and the cap the
    /// production path passes is the 64 MiB `docs/LIMITS.md` documents.
    #[test]
    fn the_capture_cap_refuses_an_oversize_file_with_its_limit_id() {
        assert_eq!(
            CAPTURE_LIMIT,
            64 * 1024 * 1024,
            "docs/LIMITS.md capture.file-bytes says 64 MiB"
        );
        let dir = crate::repo_root()
            .join(".scratch")
            .join(format!("experience-cap-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("capture.json");
        fs::write(&path, b"0123456789").unwrap();
        let at_cap = read_capped(fs::File::open(&path).unwrap(), 10, &path).unwrap();
        assert_eq!(at_cap, b"0123456789");
        let error = read_capped(fs::File::open(&path).unwrap(), 9, &path).unwrap_err();
        assert!(
            error.contains(ferroan_diag::CAPTURE_FILE_BYTES) && error.contains("9 bytes"),
            "{error}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parse_step_refuses_unusable_requests() {
        let base = serde_json::json!({
            "label": "step", "method": "POST", "target": "/experience",
            "body": "METHOD=getpermissions", "shard": false, "status": 200,
            "contentType": "application/xml", "reply": "3c3f"
        });
        let step = parse_step(1, &base).unwrap();
        assert_eq!(step.body.as_deref(), Some("METHOD=getpermissions"));
        for (key, value) in [
            ("method", serde_json::json!("fetch")),
            ("method", serde_json::json!("")),
            ("target", serde_json::json!("experience")),
            ("target", serde_json::json!("/ex perience")),
            ("target", serde_json::json!("/ex\nperience")),
            ("label", serde_json::json!("")),
            ("status", serde_json::json!("200")),
            ("reply", serde_json::json!("3c3")),
            ("reply", serde_json::json!("3czz")),
            ("shard", serde_json::json!("yes")),
        ] {
            let mut bad = base.clone();
            let rendered = format!("{key}={value}");
            bad[key] = value;
            assert!(parse_step(1, &bad).is_err(), "accepted {rendered}");
        }
        let mut missing = base.clone();
        missing.as_object_mut().unwrap().remove("contentType");
        assert!(parse_step(1, &missing).is_err());
        let mut null_body = base.clone();
        null_body["body"] = Value::Null;
        assert_eq!(parse_step(1, &null_body).unwrap().body, None);
    }

    #[test]
    fn compare_step_catches_status_content_type_and_body() {
        let step = Step {
            index: 1,
            label: "step".to_string(),
            method: "POST".to_string(),
            target: "/experience".to_string(),
            body: None,
            shard: false,
            status: 200,
            content_type: "application/xml".to_string(),
            reply: b"<a/>".to_vec(),
        };
        assert!(compare_step(&step, 200, "application/xml", "<a/>").is_ok());
        let error = compare_step(&step, 500, "application/xml", "<a/>").unwrap_err();
        assert!(error.contains("status"), "{error}");
        let error = compare_step(&step, 200, "text/html", "<a/>").unwrap_err();
        assert!(error.contains("content type"), "{error}");
        let error = compare_step(&step, 200, "application/xml", "<b/>").unwrap_err();
        assert!(error.contains("body differs"), "{error}");
    }

    /// The `put method` step recorded .NET's `text/html; charset=UTF-8`
    /// while the wire header carries no space after the `;`.
    #[test]
    fn compare_step_ignores_whitespace_around_the_content_type_semicolon() {
        let step = Step {
            index: 76,
            label: "put method".to_string(),
            method: "PUT".to_string(),
            target: "/experience".to_string(),
            body: Some("METHOD=getagentexperiences".to_string()),
            shard: false,
            status: 200,
            content_type: "text/html; charset=UTF-8".to_string(),
            reply: Vec::new(),
        };
        assert!(compare_step(&step, 200, "text/html;charset=UTF-8", "").is_ok());
        assert!(compare_step(&step, 200, "text/html;charset=UTF-16", "").is_err());
        let error = compare_step(&step, 200, "text/html", "").unwrap_err();
        assert!(error.contains("content type"), "{error}");
    }

    #[test]
    fn canonical_content_type_joins_parameters_with_one_space() {
        assert_eq!(
            canonical_content_type("text/html;charset=UTF-8"),
            "text/html; charset=UTF-8"
        );
        assert_eq!(
            canonical_content_type("  text/html ;  charset=UTF-8 "),
            "text/html; charset=UTF-8"
        );
        assert_eq!(canonical_content_type("application/xml"), "application/xml");
        assert_eq!(canonical_content_type("text/plain;"), "text/plain");
    }

    #[test]
    fn hex_decode_takes_pairs_and_refuses_the_rest() {
        assert_eq!(hex_decode("", "step").unwrap(), Vec::<u8>::new());
        assert_eq!(hex_decode("3c3f78", "step").unwrap(), b"<?x");
        assert_eq!(hex_decode("3C3F78", "step").unwrap(), b"<?x");
        assert!(hex_decode("3c3", "step").is_err());
        assert!(hex_decode("3czz", "step").is_err());
        let long = "3".repeat(2 * ferroan_http::MAX_QUERY_BYTES + 2);
        assert!(hex_decode(&long, "step").is_err());
    }

    #[test]
    fn scrub_cuts_at_the_first_password() {
        assert_eq!(
            scrub("Server=x;Password=secret;Database=y"),
            "Server=x;password=redacted"
        );
        assert_eq!(scrub("PASSWORD=secret"), "password=redacted");
        assert_eq!(scrub("no secret here"), "no secret here");
    }
}
