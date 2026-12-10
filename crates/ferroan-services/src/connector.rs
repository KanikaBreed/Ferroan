// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Server/ServerMain.cs
//   Source/OpenSim.Framework/ServiceAuth/ServiceAuth.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Configuration shared by the estate, Experience and inventory connectors:
//! whether the connector is listed, the `AuthType`, and `AllowllHTTPRequestIn`.
//!
//! A section-only ini serves the connector when its section is present. An
//! ini with `[Startup] ServiceConnectors` or `[ServiceList]` serves it only
//! when that list names the connector, as Robust does. The shipped
//! `GridServer.ini.example` has `[EstateService]` and `[ExperienceService]`
//! and leaves both connector lines commented out, so neither is served; the
//! inventory line under the same `[ServiceList]` at 110 is not commented out,
//! and it and `[Network] port` at 158 are both `${Const|PrivatePort}`, so an ini
//! derived from the example serves the route rather than refusing the entry's
//! port. One that replaces the list without the line does not.

use ferroan_config::Config;

/// Whether this process serves `connector`, whose fixed section is `section`.
///
/// A list entry is `[port/]module` or `[section@port/]module`. The estate and
/// Experience connectors read their own section whatever the entry names. A
/// port other than empty, 0 or `[Network] port` would be a second listener,
/// which this build does not open for them, so it refuses to start.
pub(crate) fn selected(
    config: &Config,
    section: &str,
    connector: &str,
    listen_port: u16,
) -> Result<bool, String> {
    let startup = config.get("Startup", "ServiceConnectors");
    let has_list = config.section_names().any(|name| name == "ServiceList");
    if startup.is_none() && !has_list {
        return Ok(config.section_names().any(|name| name == section));
    }
    let entries = startup
        .into_iter()
        .chain(config.keys("ServiceList").map(|(_, value)| value));
    let mut found = false;
    for entry in entries.flat_map(|list| list.split([',', ' ', '\n', '\r', '\t'])) {
        if entry.is_empty() {
            continue;
        }
        let (prefix, module) = entry.split_once('/').unwrap_or(("", entry));
        if module != connector {
            continue;
        }
        let port = prefix.split_once('@').map_or(prefix, |(_, port)| port);
        if !port.is_empty() {
            let parsed = port
                .parse::<u16>()
                .map_err(|_| format!("{connector} port is not a port number"))?;
            if parsed != 0 && parsed != listen_port {
                return Err(format!(
                    "{connector} on its own port {parsed} is not served by this build"
                ));
            }
        }
        found = true;
    }
    if found && !config.section_names().any(|name| name == section) {
        return Err(format!("No section {section} in config file"));
    }
    Ok(found)
}

/// `ServiceAuth.Create`: the last non-empty `AuthType` of `[Network]` and the
/// service section. `BasicHttpAuthentication` is not implemented here, so it
/// refuses to start. `TrustedGridAuthentication` rejects nobody at the pin,
/// and any other value adds no authenticator.
pub(crate) fn require_no_auth(config: &Config, section: &str) -> Result<(), String> {
    let mut found = "None";
    for name in ["Network", section] {
        if let Some(value) = nonempty(config, name, "AuthType") {
            found = value;
        }
    }
    if found == "BasicHttpAuthentication" {
        Err(format!("AuthType {found} is not implemented"))
    } else {
        Ok(())
    }
}

/// `!AllowllHTTPRequestIn` over `[Network]` then the service section.
pub(crate) fn reject_shard_header(config: &Config, section: &str) -> Result<bool, String> {
    let mut value = false;
    for name in ["Network", section] {
        if config.get(name, "AllowllHTTPRequestIn").is_some() {
            value = config_bool(config, name, "AllowllHTTPRequestIn", value)?;
        }
    }
    Ok(!value)
}

/// `[Network] https_main`: this build serves HTTP only.
pub(crate) fn require_http(config: &Config) -> Result<(), String> {
    if config_bool(config, "Network", "https_main", false)? {
        Err("https_main is set and this build serves HTTP only".to_string())
    } else {
        Ok(())
    }
}

fn config_bool(config: &Config, section: &str, key: &str, default: bool) -> Result<bool, String> {
    let Some(text) = config.get(section, key) else {
        return Ok(default);
    };
    if text.is_empty() {
        return Ok(default);
    }
    match text.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Ok(true),
        "false" | "no" | "off" => Ok(false),
        _ => Err(format!("{section} {key} is not a boolean")),
    }
}

pub(crate) fn nonempty<'a>(config: &'a Config, section: &str, key: &str) -> Option<&'a str> {
    config.get(section, key).filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use ferroan_config::Config;

    use super::selected;

    const ESTATE: &str = "OpenSim.Server.Handlers.dll:EstateDataRobustConnector";

    #[test]
    fn a_section_alone_serves_without_a_list() {
        let mut config = Config::default();
        assert!(!selected(&config, "EstateService", ESTATE, 8003).unwrap());
        config.set("EstateService", "LocalServiceModule", "x");
        assert!(selected(&config, "EstateService", ESTATE, 8003).unwrap());
    }

    #[test]
    fn a_list_must_name_the_connector() {
        let mut config = Config::default();
        config.set("EstateService", "LocalServiceModule", "x");
        config.set(
            "ServiceList",
            "Other",
            "8003/OpenSim.Server.Handlers.dll:Other",
        );
        assert!(!selected(&config, "EstateService", ESTATE, 8003).unwrap());
        config.set(
            "ServiceList",
            "EstateDataService",
            &format!("8003/{ESTATE}"),
        );
        assert!(selected(&config, "EstateService", ESTATE, 8003).unwrap());
        config.set(
            "ServiceList",
            "EstateDataService",
            &format!("8004/{ESTATE}"),
        );
        assert!(selected(&config, "EstateService", ESTATE, 8003).is_err());
        config.set(
            "ServiceList",
            "EstateDataService",
            &format!("Other@0/{ESTATE}"),
        );
        assert!(selected(&config, "EstateService", ESTATE, 8003).unwrap());
    }

    #[test]
    fn a_listed_connector_needs_its_section() {
        let mut config = Config::default();
        config.set("Startup", "ServiceConnectors", ESTATE);
        assert!(selected(&config, "EstateService", ESTATE, 8003).is_err());
    }
}
