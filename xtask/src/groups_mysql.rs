// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The throwaway MySQL container `cargo xtask groups cross mysql` reads both
//! directions over.
//!
//! The container is this task's own: its name and its published port carry the
//! port base, so a run never shares a container with another lane and never
//! touches the `ferroan-q20-mysql` schema server the other cross-reads use.
//! The database starts empty and the pinned plugin's constructor runs the
//! `os_groups_Store` migration, which is what puts the database at version 5.
//! `Drop` removes the container, so a failed run leaves nothing behind.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The image and the credentials the repository's other local MySQL containers
/// use. They are throwaway values for a container on 127.0.0.1.
const IMAGE: &str = "mysql:8.4";
const USER: &str = "ferroan";
const PASSWORD: &str = "ferroan";
const DATABASE: &str = "ferroan";

/// The longest a cold `mysql:8.4` container takes to answer a ping.
const READY_TIMEOUT: Duration = Duration::from_secs(180);

/// The most [`start`] walks past the port base before it gives up. The base
/// leaves room for all of it, so no step adds past the end of a `u16`.
const LAST_OFFSET: u16 = 64;

/// A running container and the host port it publishes 3306 on.
pub struct Container {
    name: String,
    port: u16,
}

impl Container {
    /// The host port, for a connection string.
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// The container's name, for the log line and for `docker rm`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The sqlx URL the Rust store opens.
    pub fn url(&self) -> String {
        format!(
            "mysql://{USER}:{PASSWORD}@127.0.0.1:{}/{DATABASE}?ssl-mode=disabled",
            self.port
        )
    }

    /// The ADO connection string the pinned plugin opens. `Pooling=false`
    /// keeps a closed pool from holding the container's connections.
    pub fn ado(&self) -> String {
        format!(
            "Server=127.0.0.1;Port={};Database={DATABASE};User ID={USER};Password={PASSWORD};SslMode=None;Pooling=false",
            self.port
        )
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// The port base a run takes: `FERROAN_LIVE_PORT_BASE` when it is set and a
/// number, otherwise a value derived from this process id. The name and the
/// port both carry it, so two runs do not share a container.
fn port_base() -> u16 {
    env_base(std::env::var(crate::ports::ENV).ok().as_deref())
        .unwrap_or_else(|| derived_base(std::process::id()))
}

/// The base a run derives when `FERROAN_LIVE_PORT_BASE` is unset or unusable:
/// the process id spread over the 20_000 block, so two concurrent runs differ.
/// The widest derivation is 29_999, which leaves `LAST_OFFSET` inside a `u16`.
fn derived_base(pid: u32) -> u16 {
    20_000 + (pid % 10_000) as u16
}

/// The base of `FERROAN_LIVE_PORT_BASE`, or `None` for anything that is not a
/// number leaving room for `LAST_OFFSET` past it. The estate and regionstore
/// cross-reads step one port past their base and so stop at `u16::MAX`; this
/// task steps `LAST_OFFSET`, so it stops `LAST_OFFSET` short of it.
fn env_base(value: Option<&str>) -> Option<u16> {
    let base: u32 = value?.parse().ok()?;
    if base < 1024 || base > u32::from(u16::MAX) - u32::from(LAST_OFFSET) {
        return None;
    }
    Some(base as u16)
}

/// Start a container and wait until it answers a ping and accepts TCP.
///
/// A port something else already holds is skipped, so a second run on the same
/// base finds the next free one instead of failing.
pub fn start(label: &str) -> Result<Container, String> {
    // The throwaway credentials of a container on 127.0.0.1. Each one is its
    // own `-e`: a bare `KEY=value` argument is read as an image reference.
    let environment = [
        ("MYSQL_ROOT_PASSWORD", PASSWORD),
        ("MYSQL_DATABASE", DATABASE),
        ("MYSQL_USER", USER),
        ("MYSQL_PASSWORD", PASSWORD),
    ];
    let base = port_base();
    let mut offset = 0u16;
    loop {
        if offset > LAST_OFFSET {
            return Err("no free port for the MySQL container".to_string());
        }
        let Some(port) = base.checked_add(offset) else {
            return Err("no free port for the MySQL container".to_string());
        };
        if port_open(port) {
            offset += 2;
            continue;
        }
        let name = format!("ferroan-{label}-mysql-{port}");
        let _ = Command::new("docker")
            .args(["rm", "-f", &name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        println!(
            "$ docker run --name {name} -p 127.0.0.1:{port}:3306 {IMAGE} \
             --character-set-server=utf8mb3 --collation-server=utf8mb3_general_ci"
        );
        let mut command = Command::new("docker");
        command.args([
            "run",
            "-d",
            "--name",
            &name,
            "-p",
            &format!("127.0.0.1:{port}:3306"),
        ]);
        for (key, value) in environment {
            command.args(["-e", &format!("{key}={value}")]);
        }
        let status = command
            .args([
                IMAGE,
                // The estate cross-read starts its container the same way: the
                // server default charset matches what `os_groups_Store`'s
                // latin1 and utf8mb3 columns are compared in.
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
        let container = Container { name, port };
        if wait_ready(&container) {
            return Ok(container);
        }
        drop(container);
        offset += 2;
    }
}

/// A server that accepts TCP before it accepts queries is retried until
/// `READY_TIMEOUT` passes.
fn wait_ready(container: &Container) -> bool {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        let ping = Command::new("docker")
            .args([
                "exec",
                &container.name,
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
        if matches!(ping, Ok(status) if status.success()) && port_open(container.port) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn port_open(port: u16) -> bool {
    let address = SocketAddr::from((IpAddr::V4(Ipv4Addr::LOCALHOST), port));
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::{LAST_OFFSET, derived_base, env_base};

    /// `start` walks `LAST_OFFSET` past the base in steps of two, so a base
    /// within `LAST_OFFSET` of `u16::MAX` would add past the end of a `u16`.
    /// A filter that stops at `u16::MAX` rather than at the ceiling answers
    /// `Some` for `ceiling + 1` and fails this.
    #[test]
    fn the_port_base_leaves_room_for_the_last_offset() {
        let ceiling = u32::from(u16::MAX) - u32::from(LAST_OFFSET);
        assert_eq!(env_base(None), None);
        assert_eq!(env_base(Some("")), None);
        assert_eq!(env_base(Some("os_groups")), None);
        assert_eq!(env_base(Some("1023")), None);
        assert_eq!(env_base(Some("1024")), Some(1024));
        assert_eq!(env_base(Some("24832")), Some(24832));
        assert_eq!(env_base(Some(&ceiling.to_string())), Some(ceiling as u16));
        assert_eq!(env_base(Some(&(ceiling + 1).to_string())), None);
        assert_eq!(env_base(Some(&u16::MAX.to_string())), None);
        assert_eq!(env_base(Some("70000")), None);
    }

    /// The base a run derives when the variable is unset or unusable. The
    /// widest derivation is 29_999 and `LAST_OFFSET` past it is still inside a
    /// `u16`; a block or a modulus that grows past that fails this.
    #[test]
    fn the_derived_base_leaves_room_for_the_last_offset() {
        assert_eq!(derived_base(0), 20_000);
        assert_eq!(derived_base(9_999), 29_999);
        assert_eq!(derived_base(10_000), 20_000, "the modulus wraps");
        assert_eq!(derived_base(u32::MAX), 27_295);
        let widest = derived_base(9_999);
        assert!(u32::from(widest) + u32::from(LAST_OFFSET) <= u32::from(u16::MAX));
    }
}
