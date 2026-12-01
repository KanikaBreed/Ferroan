// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Avatar A/B.
//!
//! `cargo xtask live compare avatar` starts the C# avatar connector and
//! `ferroan-robust` against separate copies of the Avatar SQLite fixture,
//! sends the same forms, and compares the HTTP. A second copy is written by
//! one side and read by the other, after the writer has stopped. The grid
//! `--rust avatar` path does not use that shared file.

use std::process::ExitCode;

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(any(target_os = "linux", test))]
use std::io::Read;
#[cfg(target_os = "linux")]
use std::io::Write;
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

#[cfg(target_os = "linux")]
use crate::live;
#[cfg(target_os = "linux")]
use crate::repo_root;

#[cfg(any(target_os = "linux", test))]
const USER: &str = "11111111-1111-4111-8111-111111111111";
#[cfg(any(target_os = "linux", test))]
const OTHER: &str = "22222222-2222-4222-8222-222222222222";

pub fn compare() -> ExitCode {
    match compare_inner() {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("live: {error}");
            ExitCode::from(1)
        }
    }
}

fn compare_inner() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        compare_linux()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("cargo xtask live compare avatar runs on Linux".to_string())
    }
}

/// The forms, in order. Callers compare replies and do not log these bodies.
///
/// The bodies are the Pin9 cases in `fixtures/avatar/service.json` for a
/// missing user, a comma height, bake keys kept across `setavatar`, a
/// wearable replace, item removal, reset, a bad user, an unknown method and
/// a `setitems` length mismatch. Names the oracle refuses through a test
/// double are not in this list.
#[cfg(any(target_os = "linux", test))]
fn forms() -> Vec<String> {
    let id = USER;
    vec![
        "METHOD=getavatar".to_string(),
        "METHOD=setavatar&UserID=bad".to_string(),
        format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=GetAvatar&UserID={id}"),
        format!(
            "VERSIONMIN=0&VERSIONMAX=0&METHOD=setitems&UserID={id}&Names[]=Bake%3AHead&Values[]=cached&Names[]=BakeHash%3AHead&Values[]=hash&Names[]=BakeCOFVersion&Values[]=3&Names[]=BakeSize&Values[]=512&Names[]=BakeUpdated&Values[]=99&Names[]=bake&Values[]=old"
        ),
        format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=getavatar&UserID={id}"),
        format!(
            "VERSIONMIN=0&VERSIONMAX=0&METHOD=setavatar&UserID={id}&AvatarType=1&AvatarHeight=1%2C8&Wearable+4%3A0=shirt&_ap_1=item&Notes=A%26B%3C"
        ),
        format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=getavatar&UserID={id}"),
        format!(
            "VERSIONMIN=0&VERSIONMAX=0&METHOD=setavatar&UserID={id}&AvatarType=2&AvatarHeight=12&Bake%3AHead=new"
        ),
        format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=getavatar&UserID={id}"),
        format!(
            "VERSIONMIN=0&VERSIONMAX=0&METHOD=setitems&UserID={id}&Names[]=Extra&Names[]=Missing&Values[]=text"
        ),
        format!(
            "VERSIONMIN=0&VERSIONMAX=0&METHOD=setitems&UserID={id}&Names[]=Extra&Names[]=Other&Values[]=value&Values[]=abc"
        ),
        format!(
            "VERSIONMIN=0&VERSIONMAX=0&METHOD=removeitems&UserID={id}&Names[]=Other&Names[]=Missing&Names[]=BakeHash%3AHead"
        ),
        format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=getavatar&UserID={id}"),
        format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=resetavatar&UserID={id}"),
        format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=getavatar&UserID={id}"),
    ]
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug)]
struct Reply {
    status: u16,
    content_type: String,
    body: String,
}

#[cfg(any(target_os = "linux", test))]
fn parse_response(bytes: &[u8]) -> Result<Reply, String> {
    let Some(split) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err("avatar response has no header end".to_string());
    };
    let head = std::str::from_utf8(&bytes[..split])
        .map_err(|_| "avatar response headers are not utf-8".to_string())?;
    let rest = &bytes[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if version != "HTTP/1.0" && version != "HTTP/1.1" {
        return Err(format!("avatar response is not HTTP/1: {status_line}"));
    }
    let status = parts
        .next()
        .unwrap_or("")
        .parse::<u16>()
        .map_err(|_| format!("avatar response has no status: {status_line}"))?;
    let mut content_type = String::new();
    let mut content_length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(format!("avatar response has a bad header: {line}"));
        };
        if name.eq_ignore_ascii_case("content-type") {
            content_type = value.trim().to_string();
        } else if name.eq_ignore_ascii_case("content-length") {
            content_length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| format!("avatar response has a bad content length: {value}"))?,
            );
        } else if name.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            return Err("avatar response is chunked".to_string());
        }
    }
    if let Some(length) = content_length
        && length > ferroan_http::MAX_QUERY_BYTES
    {
        return Err(format!(
            "avatar response declares more than http.query-bytes ({} bytes)",
            ferroan_http::MAX_QUERY_BYTES
        ));
    }
    let body_bytes = match content_length {
        Some(length) if rest.len() < length => {
            return Err(format!(
                "avatar response body is short: {length} bytes expected, {} present",
                rest.len()
            ));
        }
        Some(length) => &rest[..length],
        None => rest,
    };
    let body = std::str::from_utf8(body_bytes)
        .map_err(|_| "avatar response body is not utf-8".to_string())?
        .to_string();
    Ok(Reply {
        status,
        content_type,
        body,
    })
}

/// Pin9's constructor default, with the first byte set to a value the empty
/// store cannot produce. The avatar service stores these bytes before login.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn stored_visual_params() -> Vec<u8> {
    let mut params = ferroan_types::DEFAULT_VISUAL_PARAMS.to_vec();
    if let Some(first) = params.first_mut() {
        *first = 200;
    }
    params
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn stored_visual_param_text() -> String {
    let mut text = String::new();
    for byte in stored_visual_params() {
        if !text.is_empty() {
            text.push(',');
        }
        text.push_str(&byte.to_string());
    }
    text
}

#[cfg(any(target_os = "linux", test))]
fn canonical(reply: &Reply) -> String {
    format!("{}\n{}\n{}", reply.status, reply.content_type, reply.body)
}

#[cfg(target_os = "linux")]
fn compare_linux() -> Result<String, String> {
    if let Some(pid) = live::standalone_is_up()? {
        return Err(format!(
            "the harness is already up (pid {pid}); run cargo xtask live down first"
        ));
    }
    let _state = crate::grid_state::claim()?;
    live::ensure_region_built()?;
    let fixture = repo_root().join("fixtures/db/sqlite/Avatar.db");
    if !fixture.is_file() {
        return Err(format!("missing {}", fixture.display()));
    }
    let csharp = run_side("csharp", &fixture)?;
    let ferroan = run_side("ferroan", &fixture)?;
    if csharp.len() != ferroan.len() {
        return Err(format!(
            "avatar HTTP count differs: csharp {}, ferroan {}",
            csharp.len(),
            ferroan.len()
        ));
    }
    for (index, (left, right)) in csharp.iter().zip(ferroan.iter()).enumerate() {
        if left != right {
            return Err(format!(
                "avatar HTTP differs at form {}\ncsharp:\n{}\nferroan:\n{}",
                index + 1,
                clip(left),
                clip(right)
            ));
        }
    }
    cross_read(&fixture)?;
    Ok(format!(
        "avatar: match ({} http records, cross-read both ways)",
        csharp.len()
    ))
}

#[cfg(any(target_os = "linux", test))]
fn clip(text: &str) -> String {
    const KEEP: usize = 2000;
    if text.len() <= KEEP {
        return text.to_string();
    }
    let mut end = KEEP;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

#[cfg(target_os = "linux")]
fn run_side(name: &str, fixture: &Path) -> Result<Vec<String>, String> {
    let run = live::scratch_run();
    fs::create_dir_all(&run)
        .map_err(|error| format!("could not create {}: {error}", run.display()))?;
    let database = run.join(format!("avatar-{name}.db"));
    copy_database(fixture, &database)?;
    let port = live::allocate_port()?;
    let log = run.join(format!("avatar-{name}.log"));
    let mut server = start_named(name, &database, port, &log)?;
    if let Err(error) = wait_service(&mut server, name, port, &log) {
        stop_running(&mut server);
        return Err(error);
    }
    // GridServer accepts TCP before the connector is registered.
    if name == "csharp" {
        wait_for_log(
            &mut server,
            &log,
            "AvatarServiceConnector loaded successfully",
        )?;
    }
    println!("live: avatar {name} on http://127.0.0.1:{port}");
    let mut records = Vec::new();
    for body in forms() {
        match post_form(port, "/avatar", &body) {
            Ok(reply) => records.push(canonical(&reply)),
            Err(error) => {
                stop_running(&mut server);
                return Err(format!(
                    "avatar {name} form failed: {error}\n{}",
                    tail(&log)
                ));
            }
        }
    }
    stop_running(&mut server);
    Ok(records)
}

/// Rust writes principal A. C# reads it, then writes principal B. Rust reads B.
/// The processes are not open at the same time.
#[cfg(target_os = "linux")]
fn cross_read(fixture: &Path) -> Result<(), String> {
    let database = live::scratch_run().join("avatar-cross.db");
    copy_database(fixture, &database)?;
    write_then_read("ferroan", "csharp", &database, USER, "from-rust")?;
    write_then_read("csharp", "ferroan", &database, OTHER, "from-csharp")?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn write_then_read(
    writer: &str,
    reader: &str,
    database: &Path,
    user: &str,
    note: &str,
) -> Result<(), String> {
    let port = live::allocate_port()?;
    let log = live::scratch_run().join(format!("avatar-cross-{writer}.log"));
    let mut server = start_named(writer, database, port, &log)?;
    if let Err(error) = wait_service(&mut server, writer, port, &log) {
        stop_running(&mut server);
        return Err(error);
    }
    if writer == "csharp" {
        wait_for_log(
            &mut server,
            &log,
            "AvatarServiceConnector loaded successfully",
        )?;
    }
    let set = format!(
        "VERSIONMIN=0&VERSIONMAX=0&METHOD=setavatar&UserID={user}&AvatarType=1&AvatarHeight=1%2C8&Notes={note}"
    );
    let wrote = post_form(port, "/avatar", &set);
    stop_running(&mut server);
    let wrote = wrote?;
    if !wrote.body.contains("Success") {
        return Err(format!(
            "avatar cross-read {writer} setavatar failed\n{}",
            clip(&canonical(&wrote))
        ));
    }
    let port = live::allocate_port()?;
    let log = live::scratch_run().join(format!("avatar-cross-{reader}.log"));
    let mut server = start_named(reader, database, port, &log)?;
    if let Err(error) = wait_service(&mut server, reader, port, &log) {
        stop_running(&mut server);
        return Err(error);
    }
    if reader == "csharp" {
        wait_for_log(
            &mut server,
            &log,
            "AvatarServiceConnector loaded successfully",
        )?;
    }
    let get = format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=getavatar&UserID={user}");
    let read = post_form(port, "/avatar", &get);
    stop_running(&mut server);
    let read = read?;
    if !read.body.contains(note) {
        return Err(format!(
            "avatar cross-read {reader} did not return the appearance stored by {writer}\n{}",
            clip(&canonical(&read))
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn start_named(name: &str, database: &Path, port: u16, log: &Path) -> Result<Running, String> {
    if name == "csharp" {
        start_csharp(database, port, log)
    } else if name == "ferroan" {
        start_robust(database, port, log)
    } else {
        Err(format!("unknown avatar side {name}"))
    }
}

#[cfg(target_os = "linux")]
fn copy_database(source: &Path, dest: &Path) -> Result<(), String> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = dest.with_file_name(format!(
            "{}{suffix}",
            dest.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("avatar.db")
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
struct Running {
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
fn start_csharp(database: &Path, port: u16, log: &Path) -> Result<Running, String> {
    let binary = live::grid_server_binary();
    if !binary.is_file() {
        return Err("run cargo xtask live build first".to_string());
    }
    let run = live::scratch_run();
    let empty = run.join("avatar-empty");
    fs::create_dir_all(&empty)
        .map_err(|error| format!("could not create {}: {error}", empty.display()))?;
    let ini_path = run.join("avatar-csharp.ini");
    let db = database
        .to_str()
        .ok_or("avatar database path is not utf-8")?;
    let ini = format!(
        "[Const]\n    BaseHostname = \"127.0.0.1\"\n    PublicPort = \"{port}\"\n    \
         PrivatePort = \"{port}\"\n\n[Startup]\n    RegistryLocation = \".\"\n    \
         ConsoleHistoryFileEnabled = false\n    EnableRobustSelfsignedCertSupport = false\n\n\
         [Network]\n    port = {port}\n    bind_ip_address = \"127.0.0.1\"\n\n\
         [ServiceList]\n    AvatarServiceConnector = \
         \"{port}/OpenSim.Server.Handlers.dll:AvatarServiceConnector\"\n\n\
         [DatabaseService]\n    StorageProvider = \"OpenSim.Data.SQLite.dll\"\n    \
         ConnectionString = \"Data Source={db};Version=3;\"\n\n[AvatarService]\n    \
         LocalServiceModule = \"OpenSim.Services.AvatarService.dll:AvatarService\"\n    \
         StorageProvider = \"OpenSim.Data.SQLite.dll\"\n    \
         ConnectionString = \"Data Source={db};Version=3;\"\n"
    );
    live::write_secret(&ini_path, &ini)?;
    spawn_running(
        &binary,
        &[
            "--inimaster",
            ini_path.to_str().ok_or("avatar ini path is not utf-8")?,
            "--inidirectory",
            empty.to_str().ok_or("avatar config path is not utf-8")?,
            "--console",
            "basic",
        ],
        binary.parent().unwrap_or(Path::new(".")),
        log,
        true,
    )
}

#[cfg(target_os = "linux")]
fn start_robust(database: &Path, port: u16, log: &Path) -> Result<Running, String> {
    let binary = live::build_binary("ferroan-robust")?;
    let run = live::scratch_run();
    let empty = run.join("avatar-empty");
    fs::create_dir_all(&empty)
        .map_err(|error| format!("could not create {}: {error}", empty.display()))?;
    let ini_path = run.join("avatar-rust.ini");
    let db = database
        .to_str()
        .ok_or("avatar database path is not utf-8")?;
    let ini = format!(
        "[Network]\n    port = {port}\n    bind_ip_address = \"127.0.0.1\"\n\n\
         [AvatarService]\n    \
         LocalServiceModule = \"OpenSim.Services.AvatarService.dll:AvatarService\"\n    \
         StorageProvider = \"OpenSim.Data.SQLite.dll\"\n    \
         ConnectionString = \"Data Source={db};Version=3;\"\n"
    );
    live::write_secret(&ini_path, &ini)?;
    spawn_running(
        &binary,
        &[
            "--inimaster",
            ini_path.to_str().ok_or("avatar ini path is not utf-8")?,
            "--inidirectory",
            empty.to_str().ok_or("avatar config path is not utf-8")?,
        ],
        &repo_root(),
        log,
        false,
    )
}

#[cfg(target_os = "linux")]
fn spawn_running(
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
fn wait_for_log(server: &mut Running, log: &Path, needle: &str) -> Result<(), String> {
    let started = std::time::Instant::now();
    loop {
        if server
            .child
            .try_wait()
            .map_err(|error| format!("could not check the avatar service: {error}"))?
            .is_some()
        {
            return Err(format!("the avatar service exited\n{}", tail(log)));
        }
        match read_log(log) {
            Ok(bytes) => {
                if String::from_utf8_lossy(&bytes).contains(needle) {
                    return Ok(());
                }
            }
            Err(error) if error.starts_with("missing ") => {}
            Err(error) => return Err(error),
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!(
                "the avatar service did not report {needle}\n{}",
                tail(log)
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(target_os = "linux")]
fn wait_service(server: &mut Running, name: &str, port: u16, log: &Path) -> Result<(), String> {
    let started = std::time::Instant::now();
    loop {
        if server
            .child
            .try_wait()
            .map_err(|error| format!("could not check {name}: {error}"))?
            .is_some()
        {
            return Err(format!("the {name} avatar service exited\n{}", tail(log)));
        }
        if live::require_http_loopback(server.child.id(), port).is_ok() {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!(
                "the {name} avatar service did not listen on 127.0.0.1:{port}\n{}",
                tail(log)
            ));
        }
        thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(target_os = "linux")]
fn post_form(port: u16, path: &str, body: &str) -> Result<Reply, String> {
    post_form_at(SocketAddr::from((Ipv4Addr::LOCALHOST, port)), path, body)
}

#[cfg(target_os = "linux")]
fn post_form_at(address: SocketAddr, path: &str, body: &str) -> Result<Reply, String> {
    if body.len() > ferroan_http::MAX_QUERY_BYTES {
        return Err(format!(
            "avatar request exceeds http.query-bytes ({} bytes)",
            ferroan_http::MAX_QUERY_BYTES
        ));
    }
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(10))
        .map_err(|error| format!("could not connect to {address}: {error}"))?;
    stream
        .set_nodelay(true)
        .map_err(|error| format!("could not set TCP_NODELAY: {error}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .map_err(|error| format!("could not set the read timeout: {error}"))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| format!("could not set the write timeout: {error}"))?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("could not write the avatar request: {error}"))?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    let cap = ferroan_http::MAX_QUERY_BYTES;
    loop {
        let read = stream
            .read(&mut chunk)
            .map_err(|error| format!("could not read the avatar response: {error}"))?;
        if read == 0 {
            break;
        }
        if bytes.len().saturating_add(read) > cap {
            return Err(format!(
                "avatar response exceeds http.query-bytes ({cap} bytes)"
            ));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    parse_response(&bytes)
}

#[cfg(target_os = "linux")]
fn stop_running(owned: &mut Running) {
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
        eprintln!("live: avatar process cleanup: {error}");
    }
}

#[cfg(any(target_os = "linux", test))]
fn read_log_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("missing {}", path.display()));
        }
        Err(error) => {
            return Err(format!("could not read {}: {error}", path.display()));
        }
    };
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "{} exceeds {} ({limit} bytes)",
            path.display(),
            ferroan_diag::LIVE_LOG_BYTES
        ));
    }
    Ok(bytes)
}

#[cfg(any(target_os = "linux", test))]
fn read_log(path: &Path) -> Result<Vec<u8>, String> {
    read_log_limited(path, 64 * 1024 * 1024)
}

#[cfg(any(target_os = "linux", test))]
fn tail(path: &Path) -> String {
    let bytes = match read_log(path) {
        Ok(bytes) => bytes,
        Err(error) => return error,
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut start = text.len().saturating_sub(2000);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_string()
}

/// Store the distinctive appearance, then require the service to return it.
#[cfg(target_os = "linux")]
pub(crate) fn seed_stored_appearance(address: SocketAddr, user: &str) -> Result<Vec<u8>, String> {
    let params = stored_visual_params();
    let text = stored_visual_param_text();
    let set = format!(
        "VERSIONMIN=0&VERSIONMAX=0&METHOD=setavatar&UserID={user}&AvatarType=1&VisualParams={text}"
    );
    let reply = post_form_at(address, "/avatar", &set)?;
    if reply.status != 200 || !reply.body.contains("Success") {
        return Err(format!(
            "setavatar did not succeed: status {} {}",
            reply.status,
            clip(&reply.body)
        ));
    }
    let get = format!("VERSIONMIN=0&VERSIONMAX=0&METHOD=getavatar&UserID={user}");
    let reply = post_form_at(address, "/avatar", &get)?;
    if reply.status != 200 || !reply.body.contains(&text) {
        return Err(format!(
            "getavatar did not return the stored visual parameters: status {} {}",
            reply.status,
            clip(&reply.body)
        ));
    }
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::{
        canonical, clip, forms, parse_response, read_log_limited, stored_visual_params, tail,
    };

    #[test]
    fn the_avatar_script_has_fifteen_forms() {
        let forms = forms();
        assert_eq!(forms.len(), 15);
        assert!(forms.iter().any(|body| body.contains("AvatarHeight=1%2C8")));
        assert!(forms.iter().any(|body| body.contains("Bake%3AHead")));
        assert!(
            forms
                .iter()
                .any(|body| body.contains("Names[]=Extra&Names[]=Missing&Values[]=text"))
        );
        assert!(forms.iter().any(|body| body.contains("METHOD=GetAvatar")));
        assert!(forms.iter().any(|body| body.contains("UserID=bad")));
        assert_eq!(
            forms
                .iter()
                .filter(|body| body.contains("resetavatar"))
                .count(),
            1
        );
    }

    #[test]
    fn a_content_length_response_is_read_and_chunked_is_refused() {
        let bytes = b"HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: 5\r\n\r\nhelloEXTRA";
        let reply = parse_response(bytes).unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(reply.content_type, "application/xml");
        assert_eq!(reply.body, "hello");
        assert_eq!(canonical(&reply), "200\napplication/xml\nhello");
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        assert!(parse_response(chunked).unwrap_err().contains("chunked"));
        let over = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            ferroan_http::MAX_QUERY_BYTES + 1
        );
        assert!(
            parse_response(over.as_bytes())
                .unwrap_err()
                .contains("http.query-bytes")
        );
    }

    #[test]
    fn a_content_length_cut_inside_a_character_is_refused() {
        let split = b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n\xc3\xa9";
        assert!(parse_response(split).unwrap_err().contains("not utf-8"));
        let whole = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n\xc3\xa9EXTRA";
        let reply = parse_response(whole).unwrap();
        assert_eq!(reply.body, "é");
    }

    #[test]
    fn stored_visual_params_change_only_the_first_default_byte() {
        let default = ferroan_types::DEFAULT_VISUAL_PARAMS;
        let stored = stored_visual_params();
        assert_eq!(default.first().copied(), Some(33));
        assert_eq!(stored.first().copied(), Some(200));
        assert_eq!(stored.len(), default.len());
        assert_eq!(&stored[1..], &default[1..]);
    }

    #[test]
    fn clip_and_tail_stay_on_character_boundaries() {
        let mut long = "a".repeat(1999);
        long.push('é');
        long.push('b');
        let clipped = clip(&long);
        assert!(clipped.ends_with('…'));
        assert!(!clipped.contains('é'));
        assert!(clipped.chars().count() > 0);

        let mut text = "a".repeat(1999);
        text.push('é');
        text.push_str(&"b".repeat(1999));
        let path = std::env::temp_dir().join(format!("ferroan-avatar-log-{}", std::process::id()));
        std::fs::write(&path, text.as_bytes()).unwrap();
        let tailed = tail(&path);
        let _ = std::fs::remove_file(&path);
        assert!(tailed.starts_with('é') || tailed.starts_with('b'));
        assert!(!tailed.contains('\u{FFFD}'));

        let over =
            std::env::temp_dir().join(format!("ferroan-avatar-log-cap-{}", std::process::id()));
        std::fs::write(&over, b"12345").unwrap();
        let error = read_log_limited(&over, 4).unwrap_err();
        let _ = std::fs::remove_file(&over);
        assert!(error.contains(ferroan_diag::LIVE_LOG_BYTES));
    }
}
