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
//   Source/OpenSim.Server.Handlers/Login/LLLoginServiceInConnector.cs (80-103)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `[LoginService]`: the reads the pin's connector constructor makes, and
//! what this build serves them with.
//!
//! `LLLoginServiceInConnector`'s `ReadLocalServiceFromConfig`
//! (LLLoginServiceInConnector.cs 80–103) requires the section (86–88),
//! requires a non-empty `LocalServiceModule`, reads `HasProxy` (90) and the
//! four DoS-protection options (91–99) whose registration is commented out
//! (108–110). The reads are Nini's, and the Q36a probe of the pin's own
//! `nini-core.dll` settled their exact tolerance: `GetBoolean` strips every
//! NUL from the value, trims trailing white at Unicode width, trims a
//! leading space or tab, and then compares case-insensitively — `on`,
//! `yes`, `1`, the empty value, a leading NBSP or VT and a `TRUE` padded
//! with a leading ideographic space all threw. `GetInt` is `Int32.Parse`
//! over the value's `TrimEnd()`: the parser's own white set and NUL-tail
//! rule inside, the Unicode trailing trim outside — a `5` with a trailing
//! NBSP reads 5, a leading one does not. The estate lane's lenient booleans
//! are not Nini's, so this module has its own.
//!
//! The login connector never calls `ServiceAuth.Create` — the inventory,
//! presence, authentication, grid-user, friends, alias and avatar connectors
//! do — so no `AuthType` and no shard-header gate apply to this surface.
//! What does apply is the build's own HTTP-only rule: `https_main` refuses,
//! as it does for the estate connector.
//!
//! The native login service — `LLLoginService` itself — is the next part of
//! the row (P1.13b, Q36b). [`LoginSetup::open`] validates every read and
//! hands the process what the section names; the refusal of a module this
//! build cannot serve yet is the process's, so the validation here stays
//! unchanged when the service lands.

use ferroan_config::Config;

use crate::connector;
use ferroan_http::{Int32Error, parse_int32};

/// The connector's fixed section (LLLoginServiceInConnector.cs 85).
pub const SECTION: &str = "LoginService";

/// The connector as `[ServiceList]` or `[Startup] ServiceConnectors` names
/// it; the harness Robust ini lists it on the public port.
pub const CONNECTOR: &str = "OpenSim.Server.Handlers.dll:LLLoginServiceInConnector";

/// The module the pin's grid ini names, and the one this build will serve
/// when the native login service lands.
pub const PIN_MODULE: &str = "OpenSim.Services.LLLoginService.dll:LLLoginService";

/// What the section could not answer.
#[derive(Debug, thiserror::Error)]
pub enum LoginError {
    /// A section, module, flag or option the ini cannot answer the pin's
    /// way, or a build rule the section breaks.
    #[error("{0}")]
    Config(String),
}

/// The DoS-protection options the connector reads (91–99) and leaves inert:
/// its `XmlRpcBasicDOSProtector` registration is commented out (108–110), so
/// the pin serves login unprotector'd. `ReportingName` is the pin's constant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DosOptions {
    /// `DOSAllowXForwardedForHeader` (93), default false.
    pub allow_x_forwarded_for: bool,
    /// `DOSRequestTimeFrameMS` (94–95), default 10000.
    pub request_time_frame_ms: i32,
    /// `DOSMaxRequestsInTimeFrame` (96), default 5.
    pub max_requests_in_time_frame: i32,
    /// `DOSForgiveClientAfterMS` (97–98), default 120000.
    pub forgive_client_after_ms: i32,
}

impl DosOptions {
    /// The pin's `ReportingName` (99).
    pub const REPORTING_NAME: &'static str = "LOGINDOSPROTECTION";
}

/// What `[LoginService]` names and what the connector reads from it.
#[derive(Debug, Clone)]
pub struct LoginSetup {
    /// `LocalServiceModule` (89–91), non-empty.
    pub module: String,
    /// `HasProxy` (90): the classified address is the forwarded-for one.
    pub proxy: bool,
    /// The inert DoS options (91–99).
    pub dos: DosOptions,
}

impl LoginSetup {
    /// Whether this process serves the connector (see [`crate::connector`]).
    pub fn selected(config: &Config, listen_port: u16) -> Result<bool, LoginError> {
        connector::selected(config, SECTION, CONNECTOR, listen_port).map_err(LoginError::Config)
    }

    /// `ReadLocalServiceFromConfig` (80–103), read in the pin's order.
    pub fn open(config: &Config) -> Result<Self, LoginError> {
        if !config.section_names().any(|name| name == SECTION) {
            return Err(LoginError::Config(format!(
                "No section {SECTION} in config file"
            )));
        }
        let module =
            connector::nonempty(config, SECTION, "LocalServiceModule").ok_or_else(|| {
                LoginError::Config(format!(
                    "No LocalServiceModule for {SECTION} in config file"
                ))
            })?;
        let proxy = nini_bool(config, SECTION, "HasProxy", false)?;
        let dos = DosOptions {
            allow_x_forwarded_for: nini_bool(
                config,
                SECTION,
                "DOSAllowXForwardedForHeader",
                false,
            )?,
            request_time_frame_ms: nini_int(config, SECTION, "DOSRequestTimeFrameMS", 10000)?,
            max_requests_in_time_frame: nini_int(config, SECTION, "DOSMaxRequestsInTimeFrame", 5)?,
            forgive_client_after_ms: nini_int(config, SECTION, "DOSForgiveClientAfterMS", 120000)?,
        };
        connector::require_http(config).map_err(LoginError::Config)?;
        Ok(Self {
            module: module.to_string(),
            proxy,
            dos,
        })
    }

    /// The refusal the process answers when the section names a module this
    /// build does not serve yet: the native login service is the next part
    /// of the row (P1.13b, Q36b). The pin's Robust survives a connector
    /// whose module will not load, but not by the surface going missing:
    /// `ServerUtils.LoadPlugin` logs and returns null (ServerUtils.cs 270,
    /// 278, 284 and 289), the connector's constructor still calls
    /// `InitializeHandlers` (LLLoginServiceInConnector.cs 72), and the three
    /// registrations are served around a null service — so a credentialed
    /// `login_to_simulator` or `set_login_level` answers the `-32603` fault
    /// carrying the `NullReferenceException` text, and a credential failure
    /// answers as usual. The connector is never built only when the section
    /// or `LocalServiceModule` is absent, where
    /// `ReadLocalServiceFromConfig` throws (84 and 88). This build refuses
    /// the startup instead, so a grid that enables the login connector
    /// cannot half-start. `docs/found/Q36a.md` records the difference.
    pub fn refusal(&self) -> String {
        format!(
            "the login section names {}; this build does not serve a login service yet",
            self.module
        )
    }
}

/// Nini Core's `GetBoolean`, probed against the pin's own `nini-core.dll`
/// 0.9.2.16: the reader's trim is not `GetBoolean`'s, and the two run in a
/// fixed order. The reader trims trailing white at Unicode width and a
/// leading space or tab — a leading NBSP, VT or ideographic space threw —
/// and keeps every NUL; `GetBoolean` then strips the NULs and compares what
/// is left case-insensitively against its alias table, trimming nothing
/// more, so anything else throws in the pin and refuses here. The order is
/// the rule rather than a detail: white that becomes trailing or leading
/// only once the NULs go is white the pin never trims, so `true \0` and
/// `\0 true` throw there and a strip-then-trim would answer `true` for both.
/// The earlier probe recorded `off`, `on`, `yes`, `1`, `0` and the empty
/// value all throwing; the Q36a probe recorded the NUL and white grammar,
/// and the four rows the recording carries last hold the two orders apart.
fn nini_bool(config: &Config, section: &str, key: &str, default: bool) -> Result<bool, LoginError> {
    let Some(text) = config.get(section, key) else {
        return Ok(default);
    };
    // What the reader stored: the trim runs first and the NUL strip after
    // it, with nothing between or after, so white the strip exposes is not
    // trimmed and the alias lookup sees exactly what the pin's sees.
    let stored = text.trim_end().trim_start_matches([' ', '\t']);
    let value = stored.replace('\0', "");
    match value.to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(LoginError::Config(format!(
            "{section} {key} is not true or false"
        ))),
    }
}

/// Nini Core's `GetInt`, probed: `Int32.Parse` over the value's
/// `TrimEnd()` — the trailing white the parser's own set refuses is
/// stripped at Unicode width first (a `5` with a trailing NBSP reads 5),
/// and the parser then runs the wire grammar inside ([`parse_int32`], NUL
/// tails included: a `7` with a NUL and a space reads 7, a leading NUL
/// does not). A value it refuses threw a `FormatException` or an
/// `OverflowException` in the pin.
fn nini_int(config: &Config, section: &str, key: &str, default: i32) -> Result<i32, LoginError> {
    let Some(text) = config.get(section, key) else {
        return Ok(default);
    };
    match parse_int32(text.trim_end()) {
        Ok(value) => Ok(value),
        Err(Int32Error::Format) => Err(LoginError::Config(format!(
            "{section} {key} is not an integer"
        ))),
        Err(Int32Error::Overflow) => Err(LoginError::Config(format!(
            "{section} {key} is outside the Int32 range"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_alone_selects_and_opens() {
        let mut config = Config::default();
        assert!(!LoginSetup::selected(&config, 8002).unwrap());
        config.set(SECTION, "LocalServiceModule", PIN_MODULE);
        assert!(LoginSetup::selected(&config, 8002).unwrap());
        let setup = LoginSetup::open(&config).unwrap();
        assert_eq!(setup.module, PIN_MODULE);
        assert!(!setup.proxy);
        assert_eq!(setup.dos.request_time_frame_ms, 10000);
        assert_eq!(setup.dos.max_requests_in_time_frame, 5);
        assert_eq!(setup.dos.forgive_client_after_ms, 120000);
        assert!(!setup.dos.allow_x_forwarded_for);
    }

    #[test]
    fn a_list_must_name_the_connector() {
        let mut config = Config::default();
        config.set(SECTION, "LocalServiceModule", PIN_MODULE);
        config.set(
            "ServiceList",
            "LLLoginServiceInConnector",
            &format!("8002/{CONNECTOR}"),
        );
        assert!(LoginSetup::selected(&config, 8002).unwrap());
        config.set(
            "ServiceList",
            "LLLoginServiceInConnector",
            "8004/OpenSim.Server.Handlers.dll:Other",
        );
        assert!(!LoginSetup::selected(&config, 8002).unwrap());
        // A connector on its own port is a second listener this build does
        // not open for it.
        config.set(
            "ServiceList",
            "LLLoginServiceInConnector",
            &format!("8004/{CONNECTOR}"),
        );
        assert!(LoginSetup::selected(&config, 8002).is_err());
    }

    #[test]
    fn the_reads_keep_the_pin_texts_and_ninis_rules() {
        let mut config = Config::default();
        // 86–88: the section is required, with the pin's own text.
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "LocalServiceModule", "");
        let error = LoginSetup::open(&config).unwrap_err();
        assert_eq!(
            error.to_string(),
            "No LocalServiceModule for LoginService in config file"
        );
        config.set("LoginService", "LocalServiceModule", PIN_MODULE);
        // 90 and 91–99: Nini's tolerance, recorded from its own assembly.
        config.set("LoginService", "HasProxy", "on");
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "HasProxy", "  TRUE  ");
        assert!(LoginSetup::open(&config).unwrap().proxy);
        config.set("LoginService", "HasProxy", "");
        assert!(LoginSetup::open(&config).is_err());
        // The Q36a probe's Nini grammar: a trailing NBSP reads, a leading
        // one does not; a tab reads, a VT does not; a NUL strips from
        // anywhere in a boolean.
        config.set("LoginService", "HasProxy", "true\u{A0}");
        assert!(LoginSetup::open(&config).unwrap().proxy);
        config.set("LoginService", "HasProxy", "\u{A0}true");
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "HasProxy", "\ttrue");
        assert!(LoginSetup::open(&config).unwrap().proxy);
        config.set("LoginService", "HasProxy", "\u{B}true");
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "HasProxy", "t\u{0}rue");
        assert!(LoginSetup::open(&config).unwrap().proxy);
        config.set("LoginService", "HasProxy", "false");
        config.set("LoginService", "DOSRequestTimeFrameMS", "1,000");
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "DOSRequestTimeFrameMS", "5\u{A0}");
        assert_eq!(
            LoginSetup::open(&config).unwrap().dos.request_time_frame_ms,
            5
        );
        config.set("LoginService", "DOSRequestTimeFrameMS", "7\u{0} ");
        assert_eq!(
            LoginSetup::open(&config).unwrap().dos.request_time_frame_ms,
            7
        );
        config.set("LoginService", "DOSRequestTimeFrameMS", "\u{0}7");
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "DOSRequestTimeFrameMS", "7\u{0}5");
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "DOSRequestTimeFrameMS", " 7 ");
        config.set(
            "LoginService",
            "DOSMaxRequestsInTimeFrame",
            "99999999999999",
        );
        assert!(LoginSetup::open(&config).is_err());
        config.set("LoginService", "DOSMaxRequestsInTimeFrame", "5");
        config.set("LoginService", "DOSForgiveClientAfterMS", "-1");
        let setup = LoginSetup::open(&config).unwrap();
        assert_eq!(setup.dos.request_time_frame_ms, 7);
        assert_eq!(setup.dos.forgive_client_after_ms, -1);
    }

    #[test]
    fn the_refusal_names_the_module() {
        let mut config = Config::default();
        config.set(SECTION, "LocalServiceModule", PIN_MODULE);
        let setup = LoginSetup::open(&config).unwrap();
        assert_eq!(
            setup.refusal(),
            "the login section names OpenSim.Services.LLLoginService.dll:LLLoginService; this build does not serve a login service yet"
        );
    }

    #[test]
    fn https_main_refuses_as_it_does_for_the_estate_connector() {
        let mut config = Config::default();
        config.set(SECTION, "LocalServiceModule", PIN_MODULE);
        config.set("Network", "https_main", "true");
        assert!(LoginSetup::open(&config).is_err());
    }
}
