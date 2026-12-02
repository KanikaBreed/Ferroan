//
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// External process/API integration for D17, written for Ferroan. Ferrobot is
// neither a dependency nor a source of copied code. Its pinned README and
// HTTP API contract specify the command signature and response envelope.
// The companion IM packet follows OpenMetaverse/AgentManager.cs InstantMessage,
// OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.

#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::io::Read;
use std::net::SocketAddr;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ferroan_bot::{Agent, LoginRequest, Session, scenario::Harness};
use ferroan_capture::{Kind, Record};
use ferroan_protocol::msgs::{
    AgentMovementComplete, ChatFromSimulator, ChatFromViewer, CompleteAgentMovement,
    CompletePingCheck, ImprovedInstantMessage, LogoutReply, LogoutRequest, RegionHandshake,
    RegionHandshakeReply, StartPingCheck, UseCircuitCode,
};
use ferroan_protocol::{Msg, parse_packet};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use uuid::Uuid;

const MAX_LOG: usize = 4 * 1024 * 1024;
const MAX_CAPTURE: usize = 32 * 1024 * 1024;
const MAX_API_BODY: usize = 256 * 1024;
const CONNECTED: Duration = Duration::from_secs(120);
const STEP: Duration = Duration::from_millis(100);

pub(crate) struct Config {
    pub executable: PathBuf,
    pub root: PathBuf,
    pub region_name: String,
    pub ferroan: bool,
    pub udp_capture: PathBuf,
    pub http_captures: Vec<PathBuf>,
}

struct Process {
    child: Child,
    tracked: crate::grid_state::Tracked,
    log: PathBuf,
}

impl Process {
    fn running(&mut self) -> Result<(), String> {
        if self
            .child
            .try_wait()
            .map_err(|_| "could not inspect Ferrobot process")?
            .is_some()
        {
            return Err("Ferrobot exited before the check completed".into());
        }
        if fs::metadata(&self.log)
            .map_err(|_| "could not inspect Ferrobot log")?
            .len()
            > MAX_LOG as u64
        {
            return Err("Ferrobot log exceeded the harness limit".into());
        }
        Ok(())
    }

    async fn terminate(&mut self) -> Result<(), String> {
        self.running()?;
        let status = crate::signal::signal_pid(crate::signal::Signal::Term, self.child.id())
            .map_err(|_| "could not send SIGTERM to Ferrobot")?;
        if !status.success() {
            return Err("SIGTERM to Ferrobot failed".into());
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|_| "could not reap Ferrobot")?
            {
                self.tracked.forget()?;
                return if status.success() {
                    Ok(())
                } else {
                    Err("Ferrobot exited unsuccessfully after SIGTERM".into())
                };
            }
            if Instant::now() >= deadline {
                return Err("Ferrobot did not exit after SIGTERM".into());
            }
            tokio::time::sleep(STEP).await;
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Only this owned, unreaped Child is signalled. It cannot be a reused PID.
        let _ = self.child.kill();
        if self.child.wait().is_ok() {
            let _ = self.tracked.forget();
        }
    }
}

struct Api {
    http: reqwest::Client,
    url: String,
    secret: String,
}

impl Api {
    async fn command(&self, command: &str, args: &[&str]) -> Result<String, String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "system clock precedes the Unix epoch")?
            .as_secs()
            .to_string();
        let joined = args.join("~#~");
        let signing = signature(command, &joined, &now, &self.secret);
        let mut form = ferroan_http::FieldMap::new();
        for (name, value) in [
            ("commandName", command),
            ("args", &joined),
            ("unixtime", &now),
            ("signing", &signing),
        ] {
            form.insert(name.into(), ferroan_http::Field::Str(value.into()));
        }
        let body = ferroan_http::build_query_string(&form)
            .map_err(|_| "could not encode Ferrobot command")?;
        let mut reply = self
            .http
            .post(&self.url)
            .header("content-type", "application/x-www-form-urlencoded")
            .timeout(api_timeout(command))
            .body(body)
            .send()
            .await
            .map_err(|_| "Ferrobot API request failed")?;
        if !reply.status().is_success() {
            return Err("Ferrobot API returned an HTTP error".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = reply
            .chunk()
            .await
            .map_err(|_| "could not read Ferrobot API response")?
        {
            if bytes.len() + chunk.len() > MAX_API_BODY {
                return Err("Ferrobot API response exceeded the limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        parse_reply(&bytes, command)
    }
}

/// `NearmeWithDetails` asks the region for names it has not cached and
/// waits up to Ferrobot's `REQUEST_TIMEOUT` (10 s) for the answer. The
/// Ferroan region does not answer `UUIDNameRequest` yet, so that command gets
/// longer than the client's 5 s.
fn api_timeout(command: &str) -> Duration {
    if command == "NearmeWithDetails" {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(5)
    }
}

fn signature(command: &str, arguments: &str, time: &str, secret: &str) -> String {
    let mut digest = Sha1::new();
    for part in [command, arguments, time, secret] {
        digest.update(part.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

fn parse_reply(bytes: &[u8], command: &str) -> Result<String, String> {
    if bytes == b"No bot connected yet" {
        return Err("Ferrobot API reports no bot connected yet".into());
    }
    let outer: Value = serde_json::from_slice(bytes)
        .map_err(|_| "Ferrobot API refused the command or returned invalid JSON")?;
    if outer.get("Key").and_then(Value::as_bool) != Some(true) {
        return Err("Ferrobot did not run the command".into());
    }
    let value = outer
        .get("Value")
        .and_then(Value::as_str)
        .ok_or("Ferrobot API envelope has no Value")?;
    let inner: Value =
        serde_json::from_str(value).map_err(|_| "Ferrobot command reply is invalid JSON")?;
    if inner.get("status").and_then(Value::as_bool) != Some(true)
        || inner.get("command").and_then(Value::as_str) != Some(command)
    {
        return Err("Ferrobot command reported failure".into());
    }
    inner
        .get("reply")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Ferrobot command has no reply".into())
}

fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|_| "could not open harness evidence")?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "could not read harness evidence")?;
    if bytes.len() > limit {
        return Err("harness evidence exceeded its size limit".into());
    }
    Ok(bytes)
}

fn api_port(log: &[u8]) -> Option<u16> {
    String::from_utf8_lossy(log).lines().find_map(|line| {
        let suffix = line.split_once("HTTP API on port ")?.1;
        let (port, address) = suffix.split_once(' ')?;
        if address.trim() != "(127.0.0.1)" {
            return None;
        }
        port.parse().ok().filter(|port| *port != 0)
    })
}

fn start(config: &Config, harness: &Harness, secret: &str) -> Result<Process, String> {
    fs::create_dir_all(&config.root).map_err(|_| "could not create Ferrobot run directory")?;
    // Unset keeps port 0 so Ferrobot picks its own listener. A port base
    // assigns the Ferrobot slot, which keeps two runs from sharing it.
    let http_port = if crate::ports::isolated() {
        crate::ports::alloc(crate::ports::Slot::FerrobotHttp)?.to_string()
    } else {
        "0".to_string()
    };
    let environment = json!({
        "FERRO_USERNAME": format!("{} {}", harness.owner.first_name, harness.owner.last_name),
        "FERRO_PASSWORD": harness.owner.password,
        "FERRO_LOGIN_URI": harness.login_uri,
        "FERRO_START": format!("{}/128/128/25", config.region_name),
        "FERRO_SHARED_SECRET": secret,
        "FERRO_HTTP": "true", "FERRO_HTTP_BIND": "127.0.0.1", "FERRO_HTTP_PORT": http_port,
        "FERRO_RELOG": "false", "FERRO_IM_COMMANDS": "false",
        "FERRO_HEALTH_FILE": config.root.join("health"),
        "RUST_LOG": "info",
    });
    let env_path = config.root.join("environment.json");
    crate::live::write_secret(&env_path, &environment.to_string())?;
    let saved: Value = serde_json::from_slice(&read_limited(&env_path, 16 * 1024)?)
        .map_err(|_| "could not read generated Ferrobot environment")?;
    let log = config.root.join("ferrobot.log");
    crate::live::write_secret(&log, "")?;
    let output = File::options()
        .append(true)
        .open(&log)
        .map_err(|_| "could not open Ferrobot log")?;
    let binary = fs::canonicalize(&config.executable)
        .map_err(|_| "could not resolve Ferrobot executable")?;
    let cwd =
        fs::canonicalize(&config.root).map_err(|_| "could not resolve Ferrobot run directory")?;
    let launch = crate::grid_state::prepare_spawn(&binary, &[], &cwd)?;
    let mut command = Command::new(&binary);
    command
        .env_clear()
        .current_dir(&cwd)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(
            output
                .try_clone()
                .map_err(|_| "could not clone Ferrobot log")?,
        )
        .stderr(output);
    for (name, value) in saved
        .as_object()
        .ok_or("invalid generated Ferrobot environment")?
    {
        command.env(
            name,
            value.as_str().ok_or("invalid generated Ferrobot setting")?,
        );
    }
    launch.configure(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => {
            launch.cancel()?;
            return Err("could not start Ferrobot".into());
        }
    };
    let tracked = match launch.record(&child) {
        Ok(tracked) => tracked,
        Err(error) => {
            let _ = child.kill();
            if child.wait().is_ok() {
                let _ = launch.cancel();
            }
            return Err(error);
        }
    };
    Ok(Process {
        child,
        tracked,
        log,
    })
}

pub(crate) async fn run(harness: &Harness, config: &Config) -> Result<String, String> {
    run_with(harness, config, None).await
}

/// `companion_udp` is the region's own UDP address when a relay in front of
/// it carries only Ferrobot's circuit. The companion connects there instead
/// of the address its login reply names.
pub(crate) async fn run_with(
    harness: &Harness,
    config: &Config,
    companion_udp: Option<SocketAddr>,
) -> Result<String, String> {
    // Ferrobot logs in from its own process. Settle the owner before it starts.
    (harness.before_login)(harness.owner.principal_id).await?;
    let secret = crate::live::generate_password()?;
    let mut process = start(config, harness, &secret)?;
    let result = checks(harness, config, &secret, &mut process, companion_udp).await;
    result.map_err(|error| {
        let tail = read_limited(&process.log, MAX_LOG)
            .map(|bytes| {
                let clean = crate::live::redact_secrets(
                    &String::from_utf8_lossy(&bytes),
                    &[&secret, &harness.owner.password, &harness.chat.password],
                );
                let mut lines: Vec<_> = clean.lines().rev().take(16).collect();
                lines.reverse();
                let tail = lines.join("\n");
                let start = tail
                    .char_indices()
                    .rev()
                    .nth(4095)
                    .map_or(0, |(index, _)| index);
                tail[start..].to_owned()
            })
            .unwrap_or_else(|_| "Ferrobot log unavailable or over limit".into());
        format!("{error}\n{tail}")
    })
}

async fn checks(
    harness: &Harness,
    config: &Config,
    secret: &str,
    process: &mut Process,
    companion_udp: Option<SocketAddr>,
) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(45);
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "could not create Ferrobot API client")?;
    let mut last_status = "Ferrobot API listener has not appeared".to_owned();
    let api = loop {
        process.running()?;
        if let Some(port) = api_port(&read_limited(&process.log, MAX_LOG)?) {
            let api = Api {
                http: http.clone(),
                url: format!("http://127.0.0.1:{port}/api/Run"),
                secret: secret.into(),
            };
            match api.command("SimName", &[]).await {
                Ok(name) if name == config.region_name => break api,
                Ok(_) => last_status = "Ferrobot reports a different region".into(),
                Err(error) => last_status = error,
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Ferrobot did not log into the expected region: {last_status}"
            ));
        }
        tokio::time::sleep(STEP).await;
    };
    let expected =
        Uuid::parse_str(crate::live::ESTATE_OWNER).map_err(|_| "invalid harness owner UUID")?;
    let agent = loop {
        if let Ok(agent) = records(&config.udp_capture)
            .and_then(|records| login_evidence(&records, expected, harness.region_id))
        {
            break agent;
        }
        process.running()?;
        if Instant::now() >= deadline {
            return Err("capture has no completed Ferrobot region arrival".into());
        }
        tokio::time::sleep(STEP).await;
    };
    let mut lines = vec!["ferrobot login: pass".to_owned()];
    println!("ferrobot: checking a 120-second connected session");
    let until = Instant::now() + CONNECTED;
    while Instant::now() < until {
        process.running()?;
        if api.command("SimName", &[]).await? != config.region_name {
            return Err("Ferrobot changed region or disconnected during the hold".into());
        }
        tokio::time::sleep(
            Duration::from_secs(2).min(until.saturating_duration_since(Instant::now())),
        )
        .await;
    }
    process.running()?;
    connected_evidence(config)?;
    lines.push("ferrobot connected: pass (120 s; pings and event-queue polls)".into());
    // Region IM stays out on Ferroan. Local chat runs on both.
    if config.ferroan {
        lines.push("ferrobot IM: pending (region IM support)".into());
    }
    companion(
        harness,
        config,
        &api,
        agent.agent_id,
        &mut lines,
        companion_udp,
    )
    .await?;
    process.terminate().await?;
    logout_evidence(&records(&config.udp_capture)?, agent)?;
    lines.push("ferrobot logout: pass (SIGTERM; LogoutReply)".into());
    Ok(lines.join("\n"))
}

fn records(path: &Path) -> Result<Vec<Record>, String> {
    ferroan_capture::read_complete_prefix(&read_limited(path, MAX_CAPTURE)?)
        .map_err(|_| "invalid Ferrobot traffic capture".into())
}

fn login_evidence(records: &[Record], expected: Uuid, region: Uuid) -> Result<Agent, String> {
    let mut agent = None;
    let mut movement = false;
    let mut handshake = false;
    let mut handshake_reply = false;
    let mut arrival = false;
    for record in records
        .iter()
        .filter(|record| matches!(record.kind, Kind::UdpIn | Kind::UdpOut))
    {
        let packet = parse_packet(&record.bytes).map_err(|_| "invalid captured UDP packet")?;
        if record.kind == Kind::UdpIn && packet.id == UseCircuitCode::ID {
            let message = packet
                .decode::<UseCircuitCode>()
                .map_err(|_| "invalid captured UseCircuitCode")?;
            if message.circuit_code.id == expected {
                let opened = Agent {
                    agent_id: expected,
                    session_id: message.circuit_code.session_id,
                    circuit_code: message.circuit_code.code,
                };
                if agent != Some(opened) {
                    movement = false;
                    handshake = false;
                    handshake_reply = false;
                    arrival = false;
                }
                agent = Some(opened);
            }
        }
        let Some(agent) = agent else {
            continue;
        };
        if record.kind == Kind::UdpIn && packet.id == CompleteAgentMovement::ID {
            let value = packet
                .decode::<CompleteAgentMovement>()
                .map_err(|_| "invalid captured movement request")?;
            movement |= value.agent_data.agent_id == agent.agent_id
                && value.agent_data.session_id == agent.session_id
                && value.agent_data.circuit_code == agent.circuit_code;
        }
        if record.kind == Kind::UdpOut && packet.id == RegionHandshake::ID {
            let value = packet
                .decode::<RegionHandshake>()
                .map_err(|_| "invalid captured region handshake")?;
            handshake |= value.region_info2.region_id == region;
        }
        if record.kind == Kind::UdpIn && packet.id == RegionHandshakeReply::ID {
            let message = packet
                .decode::<RegionHandshakeReply>()
                .map_err(|_| "invalid captured RegionHandshakeReply")?;
            if message.agent_data.agent_id == agent.agent_id
                && message.agent_data.session_id == agent.session_id
            {
                handshake_reply = true;
            }
        }
        if record.kind == Kind::UdpOut && packet.id == AgentMovementComplete::ID && movement {
            let value = packet
                .decode::<AgentMovementComplete>()
                .map_err(|_| "invalid captured arrival")?;
            arrival |= packet.reliable()
                && value.agent_data.agent_id == agent.agent_id
                && value.agent_data.session_id == agent.session_id;
        }
        if movement && handshake && handshake_reply && arrival {
            return Ok(agent);
        }
    }
    Err("capture has no completed Ferrobot region arrival".into())
}

fn connected_evidence(config: &Config) -> Result<(), String> {
    let captured = records(&config.udp_capture)?;
    ping_evidence(&captured)?;
    let mut queue_found = false;
    for path in &config.http_captures {
        queue_found |= event_queue_evidence(&records(path)?)?;
    }
    if !queue_found {
        return Err(
            "capture has no completed repeated Ferrobot event-queue polls during the hold".into(),
        );
    }
    Ok(())
}

fn ping_evidence(captured: &[Record]) -> Result<(), String> {
    let mut starts = Vec::new();
    let mut completions = Vec::new();
    for record in captured {
        if !matches!(record.kind, Kind::UdpIn | Kind::UdpOut) {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|_| "invalid captured UDP packet")?;
        if packet.id == StartPingCheck::ID {
            let ping = packet
                .decode::<StartPingCheck>()
                .map_err(|_| "invalid captured ping")?;
            starts.push((record.kind, record.time_ms, ping.ping_id.ping_id));
        } else if packet.id == CompletePingCheck::ID {
            let ping = packet
                .decode::<CompletePingCheck>()
                .map_err(|_| "invalid captured ping reply")?;
            completions.push((record.kind, record.time_ms, ping.ping_id.ping_id));
        }
    }
    let mut matched: Vec<_> = starts
        .iter()
        .filter(|(direction, time, id)| {
            completions.iter().any(|(other, reply_time, reply_id)| {
                direction != other
                    && id == reply_id
                    && reply_time >= time
                    && reply_time - time <= 10_000
            })
        })
        .map(|entry| entry.1)
        .collect();
    matched.sort_unstable();
    matched.dedup();
    if matched.len() < 20
        || matched
            .last()
            .copied()
            .unwrap_or(0)
            .saturating_sub(matched.first().copied().unwrap_or(0))
            < 110_000
        || matched.windows(2).any(|pair| pair[1] - pair[0] > 15_000)
    {
        return Err("capture does not prove ping replies throughout the 120-second session".into());
    }
    Ok(())
}

fn event_queue_evidence(records: &[Record]) -> Result<bool, String> {
    // Ferrobot runs one sequential EQ poll loop. Other CAPS requests may
    // interleave in this capture, so do not blindly pair adjacent HTTP records.
    let polls: Vec<_> = records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| {
            if record.kind != Kind::HttpRequest {
                return None;
            }
            let (headers, _) = http_parts(&record.bytes)?;
            let line = headers.lines().next()?;
            let path = line.strip_prefix("POST /CE/")?.split_whitespace().next()?;
            Some((index, record.time_ms, path))
        })
        .collect();
    if polls.is_empty() {
        return Ok(false);
    }
    if polls.len() < 3
        || polls
            .last()
            .map(|poll| poll.1)
            .unwrap_or(0)
            .saturating_sub(polls[0].1)
            < 55_000
    {
        return Err("capture has too few completed Ferrobot event-queue polls".into());
    }
    for pair in polls.windows(2) {
        let (start, time, path) = pair[0];
        let (next, _, next_path) = pair[1];
        if path != next_path {
            return Err("Ferrobot replaced its event queue during the connected check".into());
        }
        let replied = records[start + 1..next].iter().any(|record| {
            if record.kind != Kind::HttpResponse || record.time_ms < time {
                return false;
            }
            let Some((headers, body)) = http_parts(&record.bytes) else {
                return false;
            };
            let status = headers
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1));
            let mime = headers.lines().skip(1).find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-type")
                    .then_some(value.trim())
            });
            match (status, mime) {
                (Some("502"), Some("text/html")) => {
                    body.is_empty() && record.time_ms - time >= 55_000
                }
                (Some("200"), Some("application/xml")) => {
                    ferroan_llsd::from_xml(body).is_ok_and(|value| {
                        matches!(value.get("events"), ferroan_llsd::Llsd::Array(_))
                            && matches!(value.get("id"), ferroan_llsd::Llsd::Integer(_))
                    })
                }
                _ => false,
            }
        });
        if !replied {
            return Err(
                "Ferrobot poll restarted without a captured valid event-queue reply".into(),
            );
        }
    }
    Ok(true)
}

fn http_parts(bytes: &[u8]) -> Option<(&str, &[u8])> {
    let end = bytes.windows(4).position(|part| part == b"\r\n\r\n")?;
    Some((std::str::from_utf8(&bytes[..end]).ok()?, &bytes[end + 4..]))
}

fn logout_evidence(records: &[Record], agent: Agent) -> Result<(), String> {
    let mut requested = false;
    let mut matching_requests = 0;
    let mut matching_replies = 0;
    let mut other_requests = 0;
    let mut other_replies = 0;
    let mut completed = false;
    for record in records {
        if !matches!(record.kind, Kind::UdpIn | Kind::UdpOut) {
            continue;
        }
        let packet = parse_packet(&record.bytes).map_err(|_| "invalid captured UDP packet")?;
        if record.kind == Kind::UdpIn && packet.id == LogoutRequest::ID {
            let value = packet
                .decode::<LogoutRequest>()
                .map_err(|_| "invalid captured logout request")?;
            if value.agent_data.agent_id == agent.agent_id
                && value.agent_data.session_id == agent.session_id
            {
                matching_requests += 1;
                requested = true;
            } else {
                other_requests += 1;
            }
        }
        if record.kind == Kind::UdpOut && packet.id == LogoutReply::ID {
            let value = packet
                .decode::<LogoutReply>()
                .map_err(|_| "invalid captured logout reply")?;
            if value.agent_data.agent_id == agent.agent_id
                && value.agent_data.session_id == agent.session_id
            {
                matching_replies += 1;
                completed |= requested;
            } else {
                other_replies += 1;
            }
        }
    }
    if completed {
        return Ok(());
    }
    // Counts diagnose missing wire evidence without printing any identities,
    // credentials or packet contents. An unrelated circuit cannot reset the
    // selected circuit's request or satisfy its reply requirement.
    Err(format!(
        "Ferrobot SIGTERM has no matching captured LogoutRequest and LogoutReply (matching requests={matching_requests}, replies={matching_replies}; other requests={other_requests}, replies={other_replies})"
    ))
}

async fn companion(
    harness: &Harness,
    config: &Config,
    api: &Api,
    ferrobot: Uuid,
    lines: &mut Vec<String>,
    direct: Option<SocketAddr>,
) -> Result<(), String> {
    let http =
        ferroan_bot::login::http_client().map_err(|_| "could not create companion HTTP client")?;
    let login = crate::grid::login_probe::login_when_settled(
        &harness.service_probe,
        &harness.chat.principal_id.to_string(),
        &http,
        &LoginRequest {
            login_uri: harness.login_uri.clone(),
            username: format!("{} {}", harness.chat.first_name, harness.chat.last_name),
            password: harness.chat.password.clone(),
            start: "last".into(),
        },
    )
    .await
    .map_err(|error| format!("companion login failed: {error}"))?;
    let mut session = Session::connect(
        direct.unwrap_or_else(|| SocketAddr::from((login.sim_ip, login.sim_port))),
        Agent {
            agent_id: login.agent_id,
            session_id: login.session_id,
            circuit_code: login.circuit_code,
        },
    )
    .await
    .map_err(|_| "companion circuit failed")?;
    session
        .run_until_ready(&http, &login.seed_capability, Duration::from_secs(30))
        .await
        .map_err(|_| "companion handshake failed")?;
    if let Err(error) = ferroan_bot::scan_login(
        &harness.chat.password,
        &login.session_id.to_string(),
        &login.secure_session_id.to_string(),
        &login.seed_capability,
        &harness.region_log,
    ) {
        let _ = session.logout(Duration::from_secs(10)).await;
        return Err(error);
    }
    let companion = session.agent().agent_id;
    let mut result = wait_nearby(&mut session, api, companion).await.map(|timing| {
        lines.push(format!(
            "ferrobot nearby avatar: pass (the companion's ObjectUpdate; NearmeWithDetails took {} ms, {} ms after the companion was ready)",
            timing.call.as_millis(),
            timing.listed.as_millis()
        ));
    });
    let mut observed = None;
    if result.is_ok() {
        match exchange(&mut session, harness, api, ferrobot, lines, !config.ferroan).await {
            Ok(value) => observed = Some(value),
            Err(error) => result = Err(error),
        }
    }
    if let Some(observed) = observed.as_ref() {
        match records(&config.udp_capture)
            .and_then(|captured| crate::ferrobot_chat::prove(&captured, observed, config.ferroan))
        {
            Ok(line) => lines.push(line),
            Err(error) => result = Err(error),
        }
    }
    let logout = session.logout(Duration::from_secs(10)).await;
    result?;
    logout.map_err(|_| "companion LogoutReply was not received")?;
    wait_gone(api, companion).await?;
    lines.push("ferrobot nearby avatar gone: pass (KillObject on the companion's logout)".into());
    Ok(())
}

/// Ferrobot's `NearmeWithDetails` lists the avatars its object updates
/// place, by id.
async fn nearby(api: &Api) -> Result<Vec<Uuid>, String> {
    let reply = api.command("NearmeWithDetails", &[]).await?;
    let list: Vec<Value> =
        serde_json::from_str(&reply).map_err(|_| "Ferrobot returned an invalid avatar list")?;
    Ok(list
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str))
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect())
}

/// How long Ferrobot took to list the companion.
struct NearbyTiming {
    /// The `NearmeWithDetails` call that listed it. Ferrobot waits there for
    /// the avatar names it asked the region for.
    call: Duration,
    /// From the companion's handshake to that answer.
    listed: Duration,
}

/// Await `call` while the companion's circuit is driven. A region that does
/// not answer `UUIDNameRequest` (Ferroan before P2.3d) holds a
/// `NearmeWithDetails` call for Ferrobot's 10 s name timeout. An undriven
/// companion stops acknowledging, the region's arrival burst and its resends fill the
/// socket's receive buffer, and the kernel drops the `LogoutReply` that
/// follows; the region does not resend it once the circuit closes (QR32).
async fn driven<T>(
    session: &mut Session,
    call: impl std::future::Future<Output = T>,
) -> Result<T, String> {
    tokio::pin!(call);
    loop {
        tokio::select! {
            done = &mut call => return Ok(done),
            step = session.drive(STEP) => {
                step.map_err(|_| "companion circuit failed while Ferrobot answered")?;
                while session.poll_inbox().is_some() {}
            }
        }
    }
}

/// The companion arrived: Ferrobot got its full avatar update.
async fn wait_nearby(
    session: &mut Session,
    api: &Api,
    companion: Uuid,
) -> Result<NearbyTiming, String> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(30);
    loop {
        let asked = Instant::now();
        let listed = driven(session, nearby(api)).await?;
        match listed {
            Ok(list) if list.contains(&companion) => {
                return Ok(NearbyTiming {
                    call: asked.elapsed(),
                    listed: started.elapsed(),
                });
            }
            Ok(_) => {}
            // One slow name lookup is not a failure until the deadline.
            Err(error) => println!("ferrobot: NearmeWithDetails attempt failed: {error}"),
        }
        if Instant::now() >= deadline {
            return Err("Ferrobot did not list the companion avatar nearby".into());
        }
    }
}

/// The companion left: Ferrobot got the kill and dropped it.
async fn wait_gone(api: &Api, companion: Uuid) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match nearby(api).await {
            Ok(list) if !list.contains(&companion) => return Ok(()),
            Ok(_) => {}
            Err(error) => println!("ferrobot: NearmeWithDetails attempt failed: {error}"),
        }
        if Instant::now() >= deadline {
            return Err("Ferrobot still lists the companion avatar after it left".into());
        }
        tokio::time::sleep(STEP).await;
    }
}

fn string_field(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

async fn exchange(
    session: &mut Session,
    harness: &Harness,
    api: &Api,
    ferrobot: Uuid,
    lines: &mut Vec<String>,
    im: bool,
) -> Result<crate::ferrobot_chat::CompanionExchange, String> {
    let outgoing = format!(
        "{}{}",
        crate::ferrobot_chat::COMPANION_PREFIX,
        Uuid::new_v4()
    );
    let incoming = format!(
        "{}{}",
        crate::ferrobot_chat::FERROBOT_PREFIX,
        Uuid::new_v4()
    );
    let agent = session.agent();
    let mut chat = ChatFromViewer::default();
    chat.agent_data.agent_id = agent.agent_id;
    chat.agent_data.session_id = agent.session_id;
    chat.chat_data.message = string_field(&outgoing);
    chat.chat_data.type_ = 1;
    chat.chat_data.channel = 0;
    let sent = crate::ferrobot_chat::viewer_sent(&chat)?;
    session
        .send(&chat, true)
        .await
        .map_err(|_| "companion chat send failed")?;
    wait_history(session, api, "LocalChatHistory", &[], &outgoing).await?;
    lines.push("ferrobot chat receive: pass".into());
    driven(session, api.command("Say", &["0", &incoming])).await??;
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut heard_packets = Vec::new();
    loop {
        session
            .drive(STEP)
            .await
            .map_err(|_| "companion receive failed")?;
        let mut heard = false;
        while let Some(packet) = session.poll_inbox() {
            if packet.id != ChatFromSimulator::ID {
                continue;
            }
            let value = packet
                .decode::<ChatFromSimulator>()
                .map_err(|_| "invalid companion chat packet")?;
            let message = ferroan_protocol::field_str(&value.chat_data.message);
            if value.chat_data.source_id == ferrobot && message == incoming {
                heard = true;
            }
            if let Some(item) = crate::ferrobot_chat::heard_simulator(&packet)? {
                crate::ferrobot_chat::keep_heard(&mut heard_packets, item, &outgoing, &incoming)?;
            }
        }
        if heard {
            break;
        }
        if Instant::now() >= deadline {
            return Err("companion did not hear Ferrobot local chat".into());
        }
    }
    lines.push("ferrobot chat send: pass".into());
    if !im {
        return Ok(crate::ferrobot_chat::CompanionExchange {
            sent,
            heard: heard_packets,
        });
    }
    let text = format!("ferroan-im-to-ferrobot-{}", Uuid::new_v4());
    let mut im = ImprovedInstantMessage::default();
    im.agent_data.agent_id = agent.agent_id;
    im.agent_data.session_id = agent.session_id;
    im.message_block.to_agent_id = ferrobot;
    im.message_block.id = Uuid::from_u128(agent.agent_id.as_u128() ^ ferrobot.as_u128());
    im.message_block.from_agent_name = string_field(&format!(
        "{} {}",
        harness.chat.first_name, harness.chat.last_name
    ));
    im.message_block.message = string_field(&text);
    im.message_block.offline = 1;
    session
        .send(&im, true)
        .await
        .map_err(|_| "companion IM send failed")?;
    wait_history(
        session,
        api,
        "getimchat",
        &[&agent.agent_id.to_string()],
        &text,
    )
    .await?;
    lines.push("ferrobot IM: pass".into());
    Ok(crate::ferrobot_chat::CompanionExchange {
        sent,
        heard: heard_packets,
    })
}

async fn wait_history(
    session: &mut Session,
    api: &Api,
    command: &str,
    args: &[&str],
    text: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        session
            .drive(STEP)
            .await
            .map_err(|_| "companion circuit failed while awaiting history")?;
        while session.poll_inbox().is_some() {}
        let reply = api.command(command, args).await?;
        let history: Vec<String> =
            serde_json::from_str(&reply).map_err(|_| "Ferrobot returned invalid chat history")?;
        if history.iter().any(|line| line.ends_with(text)) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Ferrobot did not receive the companion message".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A companion that keeps receiving reliable packets during a long
    /// Ferrobot call still gets its `LogoutReply` when it is driven. The fake
    /// region resends a stream of reliable datagrams, about ten times what a
    /// default receive buffer holds over the call, as a region does to a
    /// viewer that does not acknowledge. It answers `LogoutRequest` once and
    /// stops, as a region that closes the circuit after the reply does. An
    /// undriven companion's buffer is full then, and the reply is lost.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_driven_companion_gets_its_logout_reply_after_a_long_call() {
        use ferroan_protocol::msgs::{ImprovedTerseObjectUpdate, LogoutReply, LogoutRequest};
        let region = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let agent = Agent {
            agent_id: Uuid::from_u128(1),
            session_id: Uuid::from_u128(2),
            circuit_code: 3,
        };
        let mut session = Session::connect(region.local_addr().unwrap(), agent)
            .await
            .unwrap();
        let bot = session.local_addr().unwrap();
        let fake = tokio::spawn(async move {
            let mut sequence = 1u32;
            let mut buf = [0u8; 4096];
            let mut tick = tokio::time::interval(Duration::from_millis(50));
            loop {
                tokio::select! {
                    received = region.recv_from(&mut buf) => {
                        let (len, _) = received.unwrap();
                        if parse_packet(&buf[..len]).is_ok_and(|packet| packet.id == LogoutRequest::ID) {
                            let mut bytes = Vec::new();
                            ferroan_protocol::build_packet(
                                &LogoutReply::default(),
                                sequence,
                                true,
                                false,
                                &[],
                                &mut bytes,
                            );
                            region.send_to(&bytes, bot).await.unwrap();
                            return;
                        }
                    }
                    _ = tick.tick() => {
                        for _ in 0..100 {
                            let mut bytes = Vec::new();
                            ferroan_protocol::build_packet(
                                &ImprovedTerseObjectUpdate::default(),
                                sequence,
                                true,
                                false,
                                &[],
                                &mut bytes,
                            );
                            sequence += 1;
                            let _ = region.send_to(&bytes, bot).await;
                        }
                    }
                }
            }
        });
        // Ferrobot's name lookup.
        driven(
            &mut session,
            tokio::time::sleep(Duration::from_millis(1_500)),
        )
        .await
        .unwrap();
        session.logout(Duration::from_secs(3)).await.unwrap();
        fake.await.unwrap();
    }

    fn datagram<M: Msg>(kind: Kind, time_ms: u64, message: &M) -> Record {
        let mut bytes = Vec::new();
        ferroan_protocol::build_packet(message, 1, true, false, &[], &mut bytes);
        Record {
            kind,
            time_ms,
            bytes,
        }
    }

    #[test]
    fn login_capture_requires_movement_and_arrival_for_the_current_session() {
        let mut records =
            ferroan_capture::read_capture(include_bytes!("../../fixtures/arrival/sequence.cap"))
                .unwrap();
        let region = records
            .iter()
            .find_map(|record| {
                let packet = parse_packet(&record.bytes).unwrap();
                (packet.id == RegionHandshake::ID).then(|| {
                    packet
                        .decode::<RegionHandshake>()
                        .unwrap()
                        .region_info2
                        .region_id
                })
            })
            .unwrap();
        let agent = Uuid::from_u128(1);
        assert!(
            login_evidence(&records, agent, region).is_err(),
            "no handshake reply yet"
        );
        let mut reply = RegionHandshakeReply::default();
        reply.agent_data.agent_id = agent;
        reply.agent_data.session_id = Uuid::from_u128(2);
        records.push(datagram(Kind::UdpIn, 100, &reply));
        assert!(login_evidence(&records, agent, region).is_ok());
        assert!(login_evidence(&records, agent, Uuid::nil()).is_err());
        records
            .retain(|record| parse_packet(&record.bytes).unwrap().id != AgentMovementComplete::ID);
        assert!(login_evidence(&records, agent, region).is_err());
        let mut arrival = AgentMovementComplete::default();
        arrival.agent_data.agent_id = agent;
        arrival.agent_data.session_id = Uuid::from_u128(99);
        records.push(datagram(Kind::UdpOut, 101, &arrival));
        assert!(login_evidence(&records, agent, region).is_err());
    }

    #[test]
    fn ping_evidence_rejects_only_endpoints_or_a_long_gap() {
        let exchange = |time, id| {
            let mut start = StartPingCheck::default();
            start.ping_id.ping_id = id;
            let mut reply = CompletePingCheck::default();
            reply.ping_id.ping_id = id;
            [
                datagram(Kind::UdpIn, time, &start),
                datagram(Kind::UdpOut, time + 10, &reply),
            ]
        };
        let regular: Vec<_> = (0..24)
            .flat_map(|id| exchange(u64::from(id) * 5000, id))
            .collect();
        assert!(ping_evidence(&regular).is_ok());
        let endpoints: Vec<_> = [exchange(0, 0), exchange(115_000, 1)]
            .into_iter()
            .flatten()
            .collect();
        assert!(ping_evidence(&endpoints).is_err());
        let gap: Vec<_> = regular
            .into_iter()
            .filter(|record| !(45_000..60_000).contains(&record.time_ms))
            .collect();
        assert!(ping_evidence(&gap).is_err());
    }

    #[test]
    fn logout_evidence_keeps_circuits_separate_and_reports_missing_wire_reply() {
        let captured =
            ferroan_capture::read_capture(include_bytes!("../../fixtures/circuit/sequence.cap"))
                .unwrap();
        let agent = Agent {
            agent_id: Uuid::from_u128(1),
            session_id: Uuid::from_u128(2),
            circuit_code: 1,
        };
        let request = captured
            .iter()
            .find(|record| {
                record.kind == Kind::UdpIn
                    && parse_packet(&record.bytes).unwrap().id == LogoutRequest::ID
            })
            .unwrap()
            .clone();
        let reply = captured
            .iter()
            .find(|record| {
                record.kind == Kind::UdpOut
                    && parse_packet(&record.bytes).unwrap().id == LogoutReply::ID
            })
            .unwrap()
            .clone();
        assert!(logout_evidence(&[request.clone(), reply.clone()], agent).is_ok());
        let error = logout_evidence(std::slice::from_ref(&request), agent).unwrap_err();
        assert!(error.contains("matching requests=1, replies=0"));
        assert!(!error.contains(&agent.agent_id.to_string()));
        assert!(logout_evidence(&[reply.clone(), request.clone()], agent).is_err());
        let other_request = datagram(Kind::UdpIn, 1, &LogoutRequest::default());
        let other_reply = datagram(Kind::UdpOut, 2, &LogoutReply::default());
        assert!(logout_evidence(&[request.clone(), other_reply], agent).is_err());
        assert!(logout_evidence(&[request, other_request, reply], agent).is_ok());
    }

    fn http_record(kind: Kind, time_ms: u64, text: &str) -> Record {
        Record {
            kind,
            time_ms,
            bytes: text.as_bytes().to_vec(),
        }
    }

    #[test]
    fn event_queue_evidence_requires_completed_valid_replies_between_polls() {
        const POLL: &str = "POST /CE/test HTTP/1.1\r\n\r\n";
        const EMPTY: &str = "HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/html\r\n\r\n";
        let mut records = vec![
            http_record(Kind::HttpRequest, 0, POLL),
            http_record(Kind::HttpResponse, 58_000, EMPTY),
            http_record(Kind::HttpRequest, 58_010, POLL),
            // An unrelated response may interleave with the held EQ response.
            http_record(Kind::HttpResponse, 60_000, "HTTP/1.1 404 Not Found\r\n\r\n"),
            http_record(Kind::HttpResponse, 116_010, EMPTY),
            http_record(Kind::HttpRequest, 116_020, POLL),
        ];
        assert!(event_queue_evidence(&records).unwrap());
        records[4].bytes = b"HTTP/1.1 503 Service Unavailable\r\n\r\n".to_vec();
        assert!(event_queue_evidence(&records).is_err());
        records[4].bytes = b"HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\n\r\n<llsd><map><key>caps</key><string>unrelated</string></map></llsd>".to_vec();
        assert!(
            event_queue_evidence(&records).is_err(),
            "unrelated successful CAPS response is not EQ evidence"
        );
        records[4].bytes = b"HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\n\r\n<llsd><map><key>events</key><array/><key>id</key><integer>7</integer></map></llsd>".to_vec();
        assert!(event_queue_evidence(&records).unwrap());
        records[4] = http_record(Kind::HttpResponse, 59_000, EMPTY);
        assert!(
            event_queue_evidence(&records).is_err(),
            "quick empty error is not a held poll"
        );
        assert!(!event_queue_evidence(&[]).unwrap());
    }

    #[test]
    fn command_reply_requires_both_envelopes_and_never_echoes_untrusted_text() {
        let valid = json!({"Key":true,"Value":json!({"command":"SimName","status":true,"reply":"Fixture Region"}).to_string()});
        assert_eq!(
            parse_reply(valid.to_string().as_bytes(), "SimName").unwrap(),
            "Fixture Region"
        );
        for value in [
            json!({"Key":false,"Value":"private"}),
            json!({"Key":true,"Value":json!({"command":"SimName","status":false,"reply":"private"}).to_string()}),
            json!({"Key":true,"Value":json!({"command":"Name","status":true,"reply":"private"}).to_string()}),
        ] {
            let error = parse_reply(value.to_string().as_bytes(), "SimName").unwrap_err();
            assert!(!error.contains("private"));
        }
        assert!(parse_reply(b"No bot connected yet", "SimName").is_err());
    }

    #[test]
    fn api_port_requires_a_loopback_listener_and_valid_port() {
        assert_eq!(
            api_port(b"[INFO] HTTP API on port 43123 (127.0.0.1)\n"),
            Some(43123)
        );
        assert_eq!(api_port(b"HTTP API on port 43123 (0.0.0.0)"), None);
        assert_eq!(api_port(b"HTTP API on port 0 (127.0.0.1)"), None);
    }
}
