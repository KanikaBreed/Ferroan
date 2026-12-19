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
//   Source/OpenSim.Services.LLLoginService/LLLoginService.cs (103-235)
//   Source/OpenSim.Framework/Util.cs (2154-2174)
//   Source/OpenSim.Framework/WebUtil.cs (333-349)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `LLLoginService`'s constructor: what it reads, in the order it reads it.
//!
//! `LLLoginService.cs` 103–235 at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`. The section is required
//! (105–107), the eleven service keys are read from `[LoginService]`
//! (109–119), the rest of the section's keys follow (121–138), the four
//! access-control texts come from `[AccessControl]` then `[LoginService]`
//! through `Util.GetConfigVarFromSections` (142–172), the `MessageUrl`
//! welcome download runs (174–193), `DSTZone` is read (195),
//! `MaxAgentGroups` from `[Groups]` over `Constants.MaxAgentGroups`
//! (198–201), `AllowDuplicatePresences` from `[PresenceService]`
//! (209–213), and `MapTileURL` and `AgentAppearanceServiceURL` are
//! normalised (215–231) before `MessageKey` is read from `[Messaging]`
//! (233–235). The plugin loads (240–287) and the command registration
//! (289–293) are [`super::native`]'s, not this module's.
//!
//! Four things here are Ferroan's own and are recorded as departures, all
//! under [D249](../../../docs/DECISIONS.md):
//!
//! - the four access-control texts are bounded at
//!   [`ACCESS_CONTROL_BYTE_CAP`], each key on its own and the four not
//!   summed, and a longer value refuses the startup with a warning and a
//!   `login.access-control-bytes` report. The pin accepts any length: it
//!   hands the two client patterns to `new Regex` (148, 162) and keeps the
//!   two lists as text (171–172).
//! - the welcome download is bounded at [`WELCOME_BYTE_CAP`] and reported
//!   under `login.welcome-bytes`. The pin's own ceiling is its client's
//!   `MaxResponseContentBufferSize` of 250 MiB (`WebUtil.cs` 345), so
//!   nothing between 1 MiB and that is refused there.
//! - the `[LoginService]` section snapshot is bounded at [`SECTION_BYTE_CAP`]
//!   in total and reported under `login.section-bytes`. The pin walks the
//!   section's keys per login (1115's `GetKeys()`) at any size; Ferroan
//!   retains the snapshot once at startup and measures as it collects, so a
//!   section past the bound refuses the startup the way the four
//!   access-control texts do, before its overflow is retained.
//! - the download's request carries the pin's own fixed timeout, 100 s
//!   (`WebUtil.GetLegacyHttpClient(100000, verifyCertificate: true)` at
//!   180). On timeout, error or refusal the client stops waiting with
//!   nothing left running, warns, falls back to the configured
//!   `WelcomeMessage` and reports.
//!
//! The viewer-address config at 203–207 is **not** ported, following
//! [D65](../../../docs/DECISIONS.md) and the reply's own note
//! ([`super::response`]): Ferroan does not port the selector, so every
//! viewer is given the address the region registered and the reply carries
//! it. The section's three calls choose between selector arguments and have
//! no observable effect here.
//!
//! The regexes carry `RegexOptions.IgnoreCase` (148, 162). `ferroan_regex`'s
//! public parse takes the case *mapping* and not the option set, so the fold
//! is expressed as a leading `(?i)`, which .NET reads over the whole pattern
//! exactly as the option does; the pattern text is internal to the match and
//! no recording carries it. A pattern the runtime refuses is logged and left
//! unset, as the pin's `catch` does (150–154, 163–168), and the log keeps the
//! pin's own `[GATEKEEPER SERVICE]` prefix, which names the wrong service.
//! The match itself runs under [D131](../../../docs/DECISIONS.md)'s existing
//! regex bounds (`regex.match-timeout`, `regex.subject-chars`), which are
//! engine bounds already listed in `docs/LIMITS.md` and not a login cap; a
//! subject past `regex.subject-chars` refuses the login through the
//! exception path. **The pin does not refuse, and the divergence is recorded
//! here rather than claimed away.** Its two patterns are built at 148 and
//! 162 with `RegexOptions.Compiled | RegexOptions.IgnoreCase` and no
//! timeout, its two `Match` calls are at 391 and 407 and sit in no `catch`
//! — an exception escaping either would leave the request rather than turn
//! into a refusal — and .NET caps no subject, which `docs/LIMITS.md`'s
//! `regex.subject-chars` row says in as many words. So on a subject past the
//! cap the pin answers allow or deny where Ferroan answers
//! `Admission::InternalError`. The bound stays, because `client_version` and
//! `channel` are the wire's and the repository bounds what the wire carries;
//! what is corrected is the claim that the pin would refuse too.

use std::time::Duration;

use ferroan_config::Config;
use ferroan_diag::{self, Kind};
use ferroan_regex::{MatchBound, MatchClock, PreparedMatch, prepare_match};

use super::open::{LoginError, config_var, nini_bool, nini_int, nini_text};

/// `docs/LIMITS.md`'s `login.access-control-bytes`: 64 KiB, each of the four
/// keys on its own.
pub const ACCESS_CONTROL_BYTE_CAP: usize = 64 * 1024;

/// `docs/LIMITS.md`'s `login.section-bytes`: 1 MiB, the `[LoginService]`
/// section snapshot's total — every key and value summed. The cap admits
/// every section the four per-key bounds admit: they sum to 256 KiB at most.
pub const SECTION_BYTE_CAP: usize = 1024 * 1024;

/// `docs/LIMITS.md`'s `login.welcome-bytes`: 1 MiB, generous for a greeting.
pub const WELCOME_BYTE_CAP: usize = 1024 * 1024;

/// `WebUtil.GetLegacyHttpClient(100000, verifyCertificate: true)` at 180:
/// the pin's own fixed request timeout for the welcome download.
pub const WELCOME_TIMEOUT: Duration = Duration::from_millis(100_000);

/// `Constants.MaxAgentGroups` (`Constants.cs` 35), the default `[Groups]`
/// `MaxAgentGroups` reads over (198). The field's own initializer at 85 is
/// 42 and the constructor overwrites it before anything reads it.
pub const DEFAULT_MAX_AGENT_GROUPS: i32 = 60;

/// `DSTZone`'s default (195).
pub const DEFAULT_DST_ZONE: &str = "America/Los_Angeles;Pacific Standard Time";

/// `WelcomeMessage`'s default (121 and 191).
pub const DEFAULT_WELCOME_MESSAGE: &str = "Welcome to OpenSim!";

/// The sections the four access-control keys are read over (142).
const ACCESS_CONTROL_SECTIONS: [&str; 2] = ["AccessControl", "LoginService"];

/// One compiled client pattern: the pin's `Regex` at 148 and 162.
#[derive(Clone)]
pub struct ClientPattern {
    prepared: PreparedMatch,
}

impl std::fmt::Debug for ClientPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClientPattern")
    }
}

impl ClientPattern {
    /// `Regex.IsMatch` of one subject. The pin's `Match` is at 391 and 407
    /// and its `Success` is read at 393 and 409, under no timeout and in no
    /// `catch`; a subject the engine's own bound refuses is an error, which
    /// the caller folds into the exception path. The pin answers allow or
    /// deny there and Ferroan refuses, and the module doc records it.
    pub fn is_match(&self, subject: &str) -> Result<bool, String> {
        let mut clock = MatchClock::new(MatchBound::DEFAULT);
        clock
            .is_match(&self.prepared, subject)
            .map_err(|error| error.to_string())
    }
}

/// What the constructor read. Every field is the pin's own read, in the
/// pin's own order, and the three bounds above are the only departures.
#[derive(Clone)]
pub struct Startup {
    /// `UserAccountService` (109). Required: empty with `AuthenticationService`
    /// throws at 236–238.
    pub account_service: String,
    /// `GridUserService` (110).
    pub grid_user_service: String,
    /// `UserAgentService` (111). P1.13d's, read here as the pin reads it.
    pub agent_service: String,
    /// `AuthenticationService` (112). Required.
    pub auth_service: String,
    /// `InventoryService` (113).
    pub inventory_service: String,
    /// `GridService` (114).
    pub grid_service: String,
    /// `PresenceService` (115).
    pub presence_service: String,
    /// `LibraryService` (116), the config half of the argument-or-config read
    /// at 275–285.
    pub library_service: String,
    /// `FriendsService` (117).
    pub friends_service: String,
    /// `AvatarService` (118).
    pub avatar_service: String,
    /// `SimulationService` (119).
    pub simulation_service: String,
    /// `RequireInventory` (122), default true. P1.13c reads it.
    pub require_inventory: bool,
    /// `AllowRemoteSetLoginLevel` (123), default false. `SetLevel`'s gate.
    pub allow_remote_set_login_level: bool,
    /// `MinLoginLevel` (124), default 0.
    pub min_login_level: i32,
    /// `GatekeeperURI` over `[Startup]`, `[Hypergrid]`, `[LoginService]`
    /// (125). P1.13c's; read here as the pin reads it.
    pub gatekeeper_url: String,
    /// `MapTileURL` (127), normalised at 216–221.
    pub map_tile_url: String,
    /// `ProfileServerURL` (128).
    pub profile_url: String,
    /// `OpenIDServerURL` (129).
    pub open_id_url: String,
    /// `SearchURL` (130).
    pub search_url: String,
    /// `AgentAppearanceServiceURL` (134), normalised at 225–231.
    pub agent_appearance_service_url: String,
    /// `Currency` (135).
    pub currency: String,
    /// `ClassifiedFee` (136).
    pub classified_fee: String,
    /// `DestinationGuide` (137).
    pub destination_guide: String,
    /// `AvatarPicker` (138).
    pub avatar_picker: String,
    /// `AllowLoginFallbackToAnyRegion` (140), default true at 97–98.
    /// P1.13c's; read here as the pin reads it.
    pub allow_login_fallback_to_any_region: bool,
    /// `AllowedClients` (143–155), compiled case-insensitively or unset.
    pub allowed_clients: Option<ClientPattern>,
    /// `DeniedClients` (157–169), compiled case-insensitively or unset.
    pub denied_clients: Option<ClientPattern>,
    /// `DeniedMacs` (171), matched by `Contains` at 422.
    pub denied_macs: String,
    /// `DeniedID0s` (172), matched by `Contains` at 432.
    pub denied_id0s: String,
    /// `MessageUrl` (174), the download's address. Empty means no download.
    pub message_url: String,
    /// The welcome message the download answered, or the configured
    /// `WelcomeMessage` (191), with 193's `\n` replacement applied. Neither
    /// half leaves it empty: [`reads`] answers the configured text and
    /// [`open`] whichever the download answered.
    pub welcome_message: String,
    /// `DSTZone` (195).
    pub dst_zone: String,
    /// `MaxAgentGroups` (198–201).
    pub max_agent_groups: i32,
    /// `AllowDuplicatePresences` (209–213), default false at 95.
    pub allow_duplicate_presences: bool,
    /// `[Messaging] MessageKey` (233–235), the god-kill's message key.
    pub message_key: String,
    /// The `[LoginService]` section's keys in load order, with their values:
    /// the snapshot [`super::launch::set_service_urls`] reads where the pin
    /// calls `m_LoginServerConfig.GetKeys()` per login (1115). The loaded
    /// config is immutable after it and no console command writes the
    /// section, so the snapshot and the pin's read enumerate the same keys
    /// in the same order. The snapshot's total is bounded at
    /// [`SECTION_BYTE_CAP`], measured as it collects. Not printed by the
    /// `Debug` impl: the section carries `WelcomeMessage` (191), operator
    /// text the dump keeps out.
    pub login_keys: Vec<(String, String)>,
}

impl std::fmt::Debug for Startup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The welcome message is operator text that can carry a grid's name
        // and the message key is a shared secret; neither belongs in a debug
        // dump, and the limit readouts name the size that breached a bound
        // rather than the text.
        f.debug_struct("Startup")
            .field("account_service", &self.account_service)
            .field("auth_service", &self.auth_service)
            .field("require_inventory", &self.require_inventory)
            .field(
                "allow_remote_set_login_level",
                &self.allow_remote_set_login_level,
            )
            .field("min_login_level", &self.min_login_level)
            .field(
                "allow_login_fallback_to_any_region",
                &self.allow_login_fallback_to_any_region,
            )
            .field("allowed_clients", &self.allowed_clients.is_some())
            .field("denied_clients", &self.denied_clients.is_some())
            .field("denied_macs", &self.denied_macs.len())
            .field("denied_id0s", &self.denied_id0s.len())
            .field("message_url", &self.message_url)
            .field("welcome_message_len", &self.welcome_message.len())
            .field("dst_zone", &self.dst_zone)
            .field("max_agent_groups", &self.max_agent_groups)
            .field("allow_duplicate_presences", &self.allow_duplicate_presences)
            .field("message_key_len", &self.message_key.len())
            .finish()
    }
}

/// The reads that touch no network (105–235), and then the two required keys.
///
/// Split from [`open`] so the configuration grammar can be tested without a
/// listener, and so the download's own failure path stays the only thing
/// [`open`] adds. The welcome message is one of the answers it gives: the
/// configured text with 193's replacement over it, which is what the pin's
/// constructor leaves in the field when no `MessageUrl` is set (121, 190–193),
/// and [`open`] replaces it with whichever the download answered.
///
/// The required-key check is last in both, because the pin runs it last too
/// (236–238, after every other read and after the download at 174–193), so a
/// config carrying another faulty read reports that one.
pub fn reads(config: &Config) -> Result<Startup, LoginError> {
    let startup = read_all(config)?;
    require_services(&startup)?;
    Ok(startup)
}

/// The two required keys, checked where the pin checks them (236–238).
fn require_services(startup: &Startup) -> Result<(), LoginError> {
    if startup.account_service.is_empty() || startup.auth_service.is_empty() {
        return Err(LoginError::Config(
            "LoginService is missing service specifications".to_string(),
        ));
    }
    Ok(())
}

/// Every read the constructor makes, in its order, and no refusal of its own
/// beyond the reads' own. The download is not among them: [`open`] puts it
/// between the two halves, where the pin does. The welcome message this path
/// answers is therefore the configured text and not an empty one, because the
/// pin's constructor leaves the configured text or its own default in the field
/// whether or not a download ran (121, 190–193); [`open`] replaces it with
/// whichever the download answered.
fn read_all(config: &Config) -> Result<Startup, LoginError> {
    let mut startup = read_before_download(config)?;
    // 193 over the configured text, and before `DSTZone` at 195 as it is there.
    // The download's own half applies the same replacement over whichever
    // answered it, so neither path can leave the two-character sequence in.
    startup.welcome_message = startup.welcome_message.replace("\\n", "\n");
    read_after_download(&mut startup, config)?;
    Ok(startup)
}

/// The reads the constructor makes **before** the download (105–173): the
/// section check, every `[LoginService]` text and flag, and the four
/// access-control texts, whose bounds are [`ACCESS_CONTROL_BYTE_CAP`] each.
fn read_before_download(config: &Config) -> Result<Startup, LoginError> {
    if !config
        .section_names()
        .any(|name| name == super::open::SECTION)
    {
        return Err(LoginError::Config(
            "No section LoginService in config file".to_string(),
        ));
    }
    let section = super::open::SECTION;
    let text = |key: &str| nini_text(config, section, key).unwrap_or_default();
    let flag = |key: &str, default: bool| {
        nini_bool(config, section, key, default)
            .map_err(|error| LoginError::Config(error.to_string()))
    };
    let number = |key: &str, default: i32| {
        nini_int(config, section, key, default)
            .map_err(|error| LoginError::Config(error.to_string()))
    };

    // 1115's read, taken once: the section's keys in load order, measured as
    // they collect so the overflow is never retained.
    let login_keys = bounded_login_keys(config, section)?;

    let account_service = text("UserAccountService");
    let auth_service = text("AuthenticationService");

    let mut startup = Startup {
        account_service,
        grid_user_service: text("GridUserService"),
        agent_service: text("UserAgentService"),
        auth_service,
        inventory_service: text("InventoryService"),
        grid_service: text("GridService"),
        presence_service: text("PresenceService"),
        library_service: text("LibraryService"),
        friends_service: text("FriendsService"),
        avatar_service: text("AvatarService"),
        simulation_service: text("SimulationService"),
        require_inventory: flag("RequireInventory", true)?,
        allow_remote_set_login_level: flag("AllowRemoteSetLoginLevel", false)?,
        min_login_level: number("MinLoginLevel", 0)?,
        gatekeeper_url: config_var(
            config,
            "GatekeeperURI",
            &["Startup", "Hypergrid", "LoginService"],
        ),
        map_tile_url: text("MapTileURL"),
        profile_url: text("ProfileServerURL"),
        open_id_url: text("OpenIDServerURL"),
        search_url: text("SearchURL"),
        agent_appearance_service_url: text("AgentAppearanceServiceURL"),
        currency: text("Currency"),
        classified_fee: text("ClassifiedFee"),
        destination_guide: text("DestinationGuide"),
        avatar_picker: text("AvatarPicker"),
        allow_login_fallback_to_any_region: flag("AllowLoginFallbackToAnyRegion", true)?,
        allowed_clients: None,
        denied_clients: None,
        denied_macs: String::new(),
        denied_id0s: String::new(),
        message_url: text("MessageUrl"),
        // 121, and the same read 190–191 makes again when the download answered
        // nothing: the configured text, or the pin's default when the section
        // holds no key. 193's replacement is not applied here, because the pin
        // applies it at the end of the download block and [`open`] reaches it
        // through [`download_welcome`]; [`read_all`] applies it on the path
        // that has no download.
        welcome_message: configured_welcome(config),
        // 195, which is after the download: read in the second half so the code
        // is in the pin's order. It cannot fail, so no refusal observes the
        // difference and only the order does.
        dst_zone: String::new(),
        max_agent_groups: DEFAULT_MAX_AGENT_GROUPS,
        allow_duplicate_presences: false,
        message_key: String::new(),
        login_keys,
    };

    // 142–172: the four access-control texts, each bounded on its own.
    startup.allowed_clients =
        bounded_pattern(config, "AllowedClients", "failed to parse AllowedClients")?;
    startup.denied_clients =
        bounded_pattern(config, "DeniedClients", "failed to parse DeniedClients")?;
    startup.denied_macs = bounded_text(config, "DeniedMacs")?;
    startup.denied_id0s = bounded_text(config, "DeniedID0s")?;

    Ok(startup)
}

/// The reads the constructor makes **after** the download (195–235): `DSTZone`,
/// `[Groups] MaxAgentGroups`, `[PresenceService] AllowDuplicatePresences`, the
/// trailing-slash normalisation and `[Messaging] MessageKey`.
///
/// Split from [`read_before_download`] because the pin's download at 174–193
/// sits between the two halves. A config carrying a faulty read in this half —
/// an `Int32.Parse` that refuses at 200, a `GetBoolean` that refuses at 211 —
/// makes the GET first and reports the error after, and [`open`] is the only
/// caller that can show the difference, because [`reads`] performs no download.
fn read_after_download(startup: &mut Startup, config: &Config) -> Result<(), LoginError> {
    let section = super::open::SECTION;

    // 195: DSTZone over the pin's default.
    startup.dst_zone =
        nini_text(config, section, "DSTZone").unwrap_or_else(|| DEFAULT_DST_ZONE.to_string());

    // 198–201: [Groups] MaxAgentGroups over Constants.MaxAgentGroups.
    if config.section_names().any(|name| name == "Groups") {
        startup.max_agent_groups =
            nini_int(config, "Groups", "MaxAgentGroups", startup.max_agent_groups)
                .map_err(|error| LoginError::Config(error.to_string()))?;
    }

    // 209–213: [PresenceService] AllowDuplicatePresences.
    if config.section_names().any(|name| name == "PresenceService") {
        startup.allow_duplicate_presences = nini_bool(
            config,
            "PresenceService",
            "AllowDuplicatePresences",
            startup.allow_duplicate_presences,
        )
        .map_err(|error| LoginError::Config(error.to_string()))?;
    }

    // 215–231: the trailing-slash normalisation. MapTileURL keeps its text
    // when it is whitespace-only (there is no else), and
    // AgentAppearanceServiceURL is set to empty in that case (231).
    if !startup.map_tile_url.is_empty() && !startup.map_tile_url.trim().is_empty() {
        let trimmed = startup.map_tile_url.trim().to_string();
        startup.map_tile_url = if trimmed.ends_with('/') {
            trimmed
        } else {
            format!("{trimmed}/")
        };
    }
    if !startup.agent_appearance_service_url.trim().is_empty() {
        let trimmed = startup.agent_appearance_service_url.trim().to_string();
        startup.agent_appearance_service_url = if trimmed.ends_with('/') {
            trimmed
        } else {
            format!("{trimmed}/")
        };
    } else {
        startup.agent_appearance_service_url = String::new();
    }

    // 233–235: [Messaging] MessageKey.
    if config.section_names().any(|name| name == "Messaging") {
        startup.message_key = nini_text(config, "Messaging", "MessageKey").unwrap_or_default();
    }

    Ok(())
}

/// The whole constructor: [`read_before_download`], the welcome download
/// (174–193) over the configured text, [`read_after_download`], and then the
/// two required keys — the pin's own order, in which the download sits between
/// the access-control texts and `DSTZone` rather than after every read.
///
/// The client is the caller's, because the pin's own is built per download
/// (180) and a grid that configures no `MessageUrl` never opens one: pass a
/// `reqwest::Client` with [`WELCOME_TIMEOUT`] as its default and this adds
/// the same deadline per request.
pub async fn open(config: &Config, http: &reqwest::Client) -> Result<Startup, LoginError> {
    // The download at 174–193 is not merely before the required-key check at
    // 236–238: it is before `DSTZone` (195), `[Groups] MaxAgentGroups` (198–201),
    // `[PresenceService] AllowDuplicatePresences` (209–213) and `[Messaging]
    // MessageKey` (233–235) as well. So a config carrying a faulty read in any
    // of those makes the GET first and reports the error after, and a config
    // that names no service still downloads: the pin's own constructor made the
    // GET and then threw, and the refusal is the second thing that happened, not
    // the first. `bad-groups-after-the-download` in
    // `fixtures/login/flow/startup.json` records both halves at the pin.
    let mut startup = read_before_download(config)?;
    startup.welcome_message = download_welcome(config, http, &startup.message_url).await;
    read_after_download(&mut startup, config)?;
    require_services(&startup)?;
    Ok(startup)
}

/// The configured half of the welcome message (121, and 190–191 again when the
/// download answered nothing): `[LoginService] WelcomeMessage`, or
/// [`DEFAULT_WELCOME_MESSAGE`] when the section holds no such key. A key the
/// section holds with an empty value answers empty and not the default, because
/// 121 is Nini's `GetString` and its second argument is only for an absent key.
///
/// 193's replacement is not applied here: [`download_welcome`] applies it over
/// whichever answered, and [`read_all`] over the configured text alone.
fn configured_welcome(config: &Config) -> String {
    nini_text(config, super::open::SECTION, "WelcomeMessage")
        .unwrap_or_else(|| DEFAULT_WELCOME_MESSAGE.to_string())
}

/// The welcome message (174–193): the download when `MessageUrl` is set, the
/// configured text otherwise, and 193's replacement over whichever answered.
///
/// A download that fails warns and falls back, exactly as the pin's `catch`
/// at 183–187 does; one that answers empty falls back without the warning,
/// because 191's `IsNullOrEmpty` test is what answers it. A body past
/// [`WELCOME_BYTE_CAP`] is refused, reported under `login.welcome-bytes` and
/// falls back the same way a failure does ([D249](../../../docs/DECISIONS.md)).
/// On timeout, error or refusal the client stops waiting with nothing left
/// running: the request carries [`WELCOME_TIMEOUT`], the pin's own, and that
/// one deadline covers the body read and not only the headers — reqwest's
/// `RequestBuilder::timeout` is documented as applying "from when the request
/// starts connecting until the response body has finished", and the response
/// body it hands back is wrapped so every frame races the same elapsed-time
/// sleep (`TotalTimeoutBody` in `async_impl/body.rs`). A server that answers
/// headers and then holds the connection open ends at the deadline with no
/// task and no buffer behind it; [`WELCOME_BYTE_CAP`] is the separate bound on
/// what it may have sent by then.
pub async fn download_welcome(
    config: &Config,
    http: &reqwest::Client,
    message_url: &str,
) -> String {
    let configured = configured_welcome(config);
    let downloaded = if message_url.is_empty() {
        None
    } else {
        match download(http, message_url).await {
            Ok(body) => Some(body),
            Err(failure) => {
                tracing::warn!(
                    "[LOGIN SERVICE]: Unable to download welcome message; using configured WelcomeMessage. {failure}"
                );
                None
            }
        }
    };
    let message = match downloaded {
        Some(body) if !body.is_empty() => body,
        // 190–191: empty or absent, so the configured text answers. An empty
        // download is not a failure and carries no warning, which is the
        // pin's own shape: 181 answered and 190's test caught it.
        _ => configured,
    };
    // 193: the two-character sequence the operator writes becomes a newline.
    message.replace("\\n", "\n")
}

/// One `GetStringAsync` over the pin's legacy client: the body bounded, the
/// status checked, the error text scrubbed of the URL, and an undecodable body
/// refused — the recorded divergence the refusal's own comment names.
async fn download(http: &reqwest::Client, url: &str) -> Result<String, String> {
    let response = http
        .get(url)
        .timeout(WELCOME_TIMEOUT)
        .send()
        .await
        .map_err(|error| scrub(&error.without_url().to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the download answered {status}"));
    }
    let mut buf = Vec::new();
    let mut response = response;
    loop {
        let chunk = response
            .chunk()
            .await
            .map_err(|error| scrub(&error.without_url().to_string()))?;
        let Some(chunk) = chunk else { break };
        let next = buf.len().saturating_add(chunk.len());
        if next > WELCOME_BYTE_CAP {
            ferroan_diag::refuse(
                ferroan_diag::LOGIN_WELCOME_BYTES,
                Kind::Hard,
                WELCOME_BYTE_CAP as u64,
                next as u64,
                "welcome",
            );
            return Err(format!(
                "the welcome message is past the {WELCOME_BYTE_CAP}-byte bound"
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    // An undecodable body is refused here and the configured text answers —
    // a recorded divergence, not the pin's shape: its 181 `GetStringAsync`
    // answers U+FFFD for every invalid byte rather than throwing (measured,
    // and recorded in `docs/found/Q36b.md`), so the pin stores the
    // replacement text and 190's emptiness test passes on it.
    String::from_utf8(buf).map_err(|_| "the welcome message is not utf-8".to_string())
}

/// The bound and the compile of one client pattern (143–169).
fn bounded_pattern(
    config: &Config,
    key: &str,
    failure: &str,
) -> Result<Option<ClientPattern>, LoginError> {
    let value = bounded_text(config, key)?;
    if value.is_empty() {
        // 144 and 158: `IsNullOrEmpty`, so an empty value compiles nothing
        // and the rule stays off. A whitespace-only value is not empty and
        // the pin compiles it.
        return Ok(None);
    }
    let prepared = match prepare_match(&format!("(?i){value}")) {
        Ok(prepared) => prepared,
        Err(_) => {
            // 150–154 and 163–168: the pin logs and leaves the regex null,
            // and its log names the gatekeeper service in both branches.
            tracing::error!("[GATEKEEPER SERVICE]: {failure}");
            return Ok(None);
        }
    };
    Ok(Some(ClientPattern { prepared }))
}

/// The bound of one access-control text (142–172): the value
/// `Util.GetConfigVarFromSections` answers, empty when no section holds the
/// key. Each of the four is measured on its own and the four are not summed,
/// so one long list does not crowd out three short ones ([D249]).
fn bounded_text(config: &Config, key: &str) -> Result<String, LoginError> {
    let value = config_var(config, key, &ACCESS_CONTROL_SECTIONS);
    if value.len() > ACCESS_CONTROL_BYTE_CAP {
        tracing::warn!(
            "[LOGIN SERVICE]: {key} is past the {ACCESS_CONTROL_BYTE_CAP}-byte bound; refusing to start"
        );
        ferroan_diag::refuse(
            ferroan_diag::LOGIN_ACCESS_CONTROL_BYTES,
            Kind::Hard,
            ACCESS_CONTROL_BYTE_CAP as u64,
            value.len() as u64,
            "access-control",
        );
        return Err(LoginError::Config(format!(
            "LoginService {key} is past the {ACCESS_CONTROL_BYTE_CAP}-byte bound"
        )));
    }
    Ok(value)
}

/// The bound of the `[LoginService]` snapshot (1115's read): every key and
/// value of the section, summed and measured **as it collects**, so the
/// overflow is never retained. The pin walks the section's keys per login at
/// any size; Ferroan bounds what it retains and reports the refusal under
/// its own id ([D249]), the way the four access-control texts bound each.
fn bounded_login_keys(config: &Config, section: &str) -> Result<Vec<(String, String)>, LoginError> {
    let mut keys: Vec<(String, String)> = Vec::new();
    let mut total = 0usize;
    for (key, value) in config.keys(section) {
        total = total.saturating_add(key.len()).saturating_add(value.len());
        if total > SECTION_BYTE_CAP {
            tracing::warn!(
                "[LOGIN SERVICE]: the section is past the {SECTION_BYTE_CAP}-byte bound; refusing to start"
            );
            ferroan_diag::refuse(
                ferroan_diag::LOGIN_SECTION_BYTES,
                Kind::Hard,
                SECTION_BYTE_CAP as u64,
                total as u64,
                "login section",
            );
            return Err(LoginError::Config(format!(
                "LoginService section is past the {SECTION_BYTE_CAP}-byte bound"
            )));
        }
        keys.push((key.to_string(), value.to_string()));
    }
    Ok(keys)
}

/// A transport failure with every line break flattened and the text cut to the
/// 500 **bytes** `ferroan_http::error::scrub` allows — its own test asserts
/// `scrub(&"x".repeat(800)).len() == 500` — and that `god_kill::failed` cuts to
/// beside it, the cut walking back to a character boundary. 500 characters of
/// three-byte text would be 1500 bytes, three times the cap this is meant to
/// enforce, so a warning stays bounded and carries the reason and never a reply
/// body or a request URL.
fn scrub(text: &str) -> String {
    let flattened = text.replace(['\n', '\r'], " ");
    let mut end = flattened.len().min(500);
    while end > 0 && !flattened.is_char_boundary(end) {
        end -= 1;
    }
    flattened[..end].to_string()
}

#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        let mut config = Config::default();
        config.set(
            "LoginService",
            "UserAccountService",
            "OpenSim.Services.UserAccountService.dll:UserAccountService",
        );
        config.set(
            "LoginService",
            "AuthenticationService",
            "PasswordAuthenticationService",
        );
        config
    }

    #[test]
    fn the_section_and_the_two_required_keys_are_the_pin_s() {
        let error = reads(&Config::default()).unwrap_err();
        assert_eq!(error.to_string(), "No section LoginService in config file");
        let mut config = Config::default();
        config.set("LoginService", "UserAccountService", "x");
        assert_eq!(
            reads(&config).unwrap_err().to_string(),
            "LoginService is missing service specifications"
        );
    }

    #[test]
    fn the_defaults_are_the_pins() {
        let startup = reads(&config()).unwrap();
        assert!(startup.require_inventory);
        assert!(!startup.allow_remote_set_login_level);
        assert_eq!(startup.min_login_level, 0);
        assert!(startup.allow_login_fallback_to_any_region);
        assert_eq!(startup.dst_zone, DEFAULT_DST_ZONE);
        assert_eq!(startup.max_agent_groups, 60);
        assert!(!startup.allow_duplicate_presences);
        assert!(startup.allowed_clients.is_none());
        assert!(startup.denied_clients.is_none());
        // 121 and 190–193: the section holds no `WelcomeMessage`, so the pin's
        // own default answers, and 193's replacement runs over it. The constant
        // is tied to the pin by `the_startup_reads_match_the_recording`, which
        // compares this half's answer with the `welcome_text` the recording
        // carries for every config that sets no `MessageUrl`.
        assert_eq!(startup.welcome_message, DEFAULT_WELCOME_MESSAGE);
    }

    /// The configured text and 193's replacement over it, on the half that opens
    /// no connection. The pin's constructor left the configured text or its own
    /// default in `m_WelcomeMessage` whether or not a download ran (121,
    /// 191–193), so an empty field here would be an answer the pin never gives
    /// and a caller of [`reads`] would serve it on every login.
    #[test]
    fn the_welcome_message_is_the_configured_text_with_193_over_it() {
        // The default, when the section holds no key at all.
        assert_eq!(
            reads(&config()).unwrap().welcome_message,
            DEFAULT_WELCOME_MESSAGE
        );
        // The two-character sequence the operator writes, which 193 turns into
        // a newline.
        let mut configured = config();
        configured.set("LoginService", "WelcomeMessage", "a\\nb");
        assert_eq!(reads(&configured).unwrap().welcome_message, "a\nb");
        // A key the section holds with an empty value answers empty and not the
        // default: 121 is Nini's `GetString`, whose second argument is only for
        // an absent key, and 191's test then re-reads the same empty text.
        configured.set("LoginService", "WelcomeMessage", "");
        assert_eq!(reads(&configured).unwrap().welcome_message, "");
    }

    #[test]
    fn a_later_section_overwrites_and_an_absent_key_does_not() {
        let mut config = config();
        config.set("AccessControl", "DeniedMacs", "aa:bb");
        config.set("LoginService", "DeniedMacs", "cc:dd");
        assert_eq!(reads(&config).unwrap().denied_macs, "cc:dd");
        // The later section wins even when its value is empty (Util.cs
        // 2156–2172: a section the source has and a key it holds overwrite).
        config.set("LoginService", "DeniedMacs", "");
        assert_eq!(reads(&config).unwrap().denied_macs, "");
        // An absent key keeps the running value.
        config.set("LoginService", "DeniedID0s", "id0");
        assert_eq!(reads(&config).unwrap().denied_id0s, "id0");
    }

    #[test]
    fn a_text_past_the_bound_refuses_the_startup_and_is_counted() {
        let mut config = config();
        let long = "a".repeat(ACCESS_CONTROL_BYTE_CAP + 1);
        config.set("LoginService", "DeniedMacs", &long);
        let error = reads(&config).unwrap_err();
        assert!(
            error.to_string().contains("past the 65536-byte bound"),
            "{error}"
        );
        // Each key is bounded on its own: one long text does not crowd out
        // three short ones, and the other three still read.
        config.set("LoginService", "DeniedMacs", "short");
        config.set("LoginService", "AllowedClients", &long);
        let error = reads(&config).unwrap_err();
        assert!(error.to_string().contains("AllowedClients"), "{error}");
    }

    #[test]
    fn the_client_patterns_fold_case_and_a_bad_one_stays_unset() {
        let mut config = config();
        config.set("LoginService", "AllowedClients", "fire");
        let startup = reads(&config).unwrap();
        let pattern = startup.allowed_clients.as_ref().unwrap();
        // The pin compiles with RegexOptions.IgnoreCase (148), so the fold
        // runs over the whole pattern: the same text in either case matches.
        assert!(pattern.is_match("FIRESTORM 7.2.0").unwrap());
        assert!(pattern.is_match("firestorm 1.0").unwrap());
        assert!(!pattern.is_match("Phoenix 1.0").unwrap());
        config.set("LoginService", "AllowedClients", "(unclosed");
        assert!(reads(&config).unwrap().allowed_clients.is_none());
    }

    #[test]
    fn the_trailing_slashes_are_added_only_where_the_pin_adds_them() {
        let mut config = config();
        config.set("LoginService", "MapTileURL", "  http://tile/  ");
        config.set("LoginService", "AgentAppearanceServiceURL", "http://bake");
        config.set("LoginService", "ProfileServerURL", "   ");
        let startup = reads(&config).unwrap();
        assert_eq!(startup.map_tile_url, "http://tile/");
        assert_eq!(startup.agent_appearance_service_url, "http://bake/");
        // A whitespace-only value stores empty, because Nini's reader trims
        // trailing white at Unicode width before anything reads it, so 217's
        // IsNullOrWhiteSpace test sees empty and the pin's MapTileURL branch
        // has no else to restore it.
        assert_eq!(startup.profile_url, "");
        config.set("LoginService", "AgentAppearanceServiceURL", "  ");
        assert_eq!(reads(&config).unwrap().agent_appearance_service_url, "");
    }

    #[test]
    fn the_groups_and_presence_and_messaging_sections_are_read() {
        let mut config = config();
        config.set("Groups", "MaxAgentGroups", "12");
        config.set("PresenceService", "AllowDuplicatePresences", "true");
        config.set("Messaging", "MessageKey", "k");
        let startup = reads(&config).unwrap();
        assert_eq!(startup.max_agent_groups, 12);
        assert!(startup.allow_duplicate_presences);
        assert_eq!(startup.message_key, "k");
    }

    #[test]
    fn the_nul_and_white_grammar_is_the_readers() {
        let mut config = config();
        config.set("LoginService", "RequireInventory", "true\u{A0}");
        assert!(reads(&config).unwrap().require_inventory);
        config.set("LoginService", "RequireInventory", "\u{A0}true");
        assert!(reads(&config).is_err());
    }

    /// The cap is the two sibling scrubbers' 500 bytes and not 500 characters,
    /// and the cut walks back to a character boundary: 166 three-byte
    /// characters are 498 bytes, and the two bytes a 500-byte cut would have
    /// taken in the middle of a character are not taken. The flattening is
    /// pinned beside it, which nothing else in the crate does.
    #[test]
    fn the_scrub_cap_is_bytes_and_cuts_on_a_character_boundary() {
        let text = "\u{4e16}".repeat(600);
        let scrubbed = scrub(&text);
        assert_eq!(scrubbed.chars().count(), 166);
        assert_eq!(scrubbed.len(), 498);
        assert!(
            text.starts_with(&scrubbed),
            "the scrubbed text is not a prefix of the original"
        );
        assert_eq!(
            scrub("a\nb\r\nc"),
            "a b  c",
            "the line breaks are not flattened"
        );
        assert_eq!(scrub("ok"), "ok", "a short reason is not padded or cut");
    }
}
