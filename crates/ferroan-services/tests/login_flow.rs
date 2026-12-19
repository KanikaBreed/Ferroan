// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q36b–Q36d: `LLLoginService`'s constructor, its admission through the
//! launch, its `SetLevel` and its three console commands, against the flow
//! recordings.
//!
//! Every comparison here is against a file `cargo xtask login flow generate`
//! wrote by constructing the pin's real `LLLoginService` at
//! OpenSim-NGC/OpenSim-Tranquillity @
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a` with seven `DispatchProxy`
//! recorders over its protected fields (`fixtures/login/flow`); none is
//! against a Ferroan round trip. The recordings carry the pin's outputs
//! *and* the inputs its stubs were configured with, so each case below
//! feeds Ferroan the same inputs and compares only its outputs.
//!
//! Q36d moved the boundary from the `Godlike` join at 628 to the launch's
//! answer at 654, so every case the admission answers is compared against
//! the recording's whole call sequence and reply. The one case whose reply
//! no static name carries — `godlike-flag`, whose launch fails at
//! `CreateAgent` — is compared in its own test, its `ISimulationService`
//! lines rendered by [`LaunchRecorder`] from the wire bodies the real
//! parsing read.
//!
//! The god-kill is the one send the recording captures from the wire, so
//! `god-kill-request.xml` is the pin's own body and is compared member by
//! member, tag included.
//!
//! The launch's own wire is compared end to end in
//! `the_launch_wire_matches_the_recording`: `fixtures/login/flow/launch.json`
//! scripts the answers the pin's real `SimulationServiceConnector` saw from
//! its recording sink, and the test replays the same script on a local
//! listener the production `reqwest::Client` sends through, comparing every
//! captured request — method, target, content type, the gzip and keep-alive
//! headers, the body's length as sent and the folded body — against the
//! exchanges the oracle recorded, beside the call sequence and the failure
//! reply's members.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ferroan_config::Config;
use ferroan_llsd::Llsd;
use ferroan_services::avatar::{AvatarAppearance, AvatarData};
use ferroan_services::inventory::FolderBase;
use ferroan_services::login::{
    AccountRow, Admission, AuthToken, FailedLoginResponse, Failure, GodKillOutcome as Outcome,
    GodKillSender, GridUserInfoRow, LLLoginService, LaunchError, LaunchMethod, LaunchReply,
    LaunchSender, LoginFuture, LoginRequest, LoginStores, RegionRow, Session, TELEPORT_GODLIKE,
    TELEPORT_VIA_HOME, TELEPORT_VIA_LOGIN, god_kill, god_kill_body, god_kill_fields, settle,
    startup,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

// The fixtures.

fn flow_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/login/flow")
}

fn recording(name: &str) -> serde_json::Value {
    let path = flow_root().join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} cannot be read: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{name} is not JSON: {error}"))
}

fn cases(name: &str) -> Vec<serde_json::Value> {
    let document = recording(name);
    let revision = document["revision"]
        .as_str()
        .unwrap_or_else(|| panic!("{name} carries no revision"));
    assert_eq!(
        revision, "7dbaf74dd6d4c520d31875b7e37a31fade29323a",
        "{name} was recorded at another pin"
    );
    document["cases"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{name} carries no cases"))
}

fn text_of(value: &serde_json::Value, key: &str) -> String {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("no {key} in the recording"))
        .to_string()
}

/// One recorded field as the text Ferroan holds it. The recording renders a
/// boolean as a JSON boolean and every other field as a string, a null as
/// the string "null" for the two compiled patterns and as JSON null for
/// `m_messageKey`.
fn field_text(value: &serde_json::Value, name: &str, id: &str) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Bool(flag) => flag.to_string(),
        serde_json::Value::Number(number) => number.to_string(),
        // The pin's `m_messageKey` is null when [Messaging] holds no key
        // (LLLoginService.cs 233–235); Ferroan holds the empty string, which
        // is what "no key" means to a sender that omits the member.
        serde_json::Value::Null => String::new(),
        other => panic!("{id}: {name} is recorded as {other}, which is not a field"),
    }
}

fn uuid_of(value: &serde_json::Value, key: &str) -> Uuid {
    Uuid::parse_str(&text_of(value, key))
        .unwrap_or_else(|error| panic!("{key} is not a UUID: {error}"))
}

/// The request one recorded case drove, as the connector built it.
fn request_of(case: &serde_json::Value) -> LoginRequest {
    let request = &case["request"];
    let peer: SocketAddr = request["client_ip"]
        .as_str()
        .and_then(|text| text.parse().ok())
        .unwrap_or_else(|| panic!("client_ip is not a socket address"));
    LoginRequest {
        first: text_of(request, "first_name"),
        last: text_of(request, "last_name"),
        passwd: text_of(request, "passwd"),
        start_location: text_of(request, "start"),
        scope_id: uuid_of(request, "scope_id"),
        client_version: text_of(request, "client_version"),
        channel: text_of(request, "channel"),
        mac: text_of(request, "mac"),
        id0: text_of(request, "id0"),
        // The oracle drives one address, so the socket and its address are
        // the same value here; `Appended` adds nothing to it.
        client_ip: peer,
        viewer_source: peer.ip(),
    }
}

/// The pin's recorded call, with the one marker Ferroan's store cannot
/// reproduce: `IAuthenticationService` declares `Authenticate` twice
/// (67 and 68) and [`LoginStores::authenticate`] is the four-argument one,
/// so the `out realID=` the pin's overload carries out is stripped from the
/// recording and its presence asserted separately.
fn comparable(call: &str) -> String {
    match call.find(", out realID=") {
        Some(at) => format!("{})", &call[..at]),
        None => call.to_string(),
    }
}

fn recorded_out_marker(call: &str) -> bool {
    call.contains(", out realID=")
}

// The store: the recording's stubs, answering what the case configured and
// rendering the signature the recording carries.

struct Store {
    calls: Mutex<Vec<String>>,
    account: Option<AccountRow>,
    refuses: bool,
    token: AuthToken,
    grid_user: Option<GridUserInfoRow>,
    regions: RegionAnswers,
    sessions: Vec<Session>,
    login_agent: bool,
    inventory_configured: bool,
    skeleton: Option<Vec<FolderBase>>,
    /// The avatar stub's stored rows: `None` when the case installed no
    /// avatar service — every case but the launch recording's two.
    avatar: Option<Vec<(String, String)>>,
}

/// The grid stub's answers, as the recording carries them: the regions the
/// two lookups answer keyed by what the pin asked for, and the three lists the
/// destination decision walks. A list the recording carries as `null` is the
/// stub's "never configured", which answers null beside an empty list.
struct RegionAnswers {
    by_uuid: BTreeMap<Uuid, RegionRow>,
    by_name: BTreeMap<String, RegionRow>,
    defaults: Option<Vec<RegionRow>>,
    fallback: Option<Vec<RegionRow>>,
    online: Option<Vec<RegionRow>>,
}

impl Store {
    fn from_case(case: &serde_json::Value) -> Self {
        let stubs = &case["stubs"];
        let account = &stubs["account"];
        let refuses = account["refuses"].as_bool().unwrap_or(false);
        let found = account["found"].as_bool().unwrap_or(false);
        let auth = &stubs["auth"];
        let grid_user = &stubs["grid_user"];
        let region = &stubs["region"];
        let inventory = &stubs["inventory"];
        let avatar = &stubs["avatar"];
        // The account's name is the request's: the stub echoes the first and
        // last the admission passed at 442-448, and the pin's `account.Name`
        // (the two missing-home warnings at 570-589 and the destination
        // decision's 742-743) reads it back.
        let first = text_of(&case["request"], "first_name");
        let last = text_of(&case["request"], "last_name");
        Self {
            calls: Mutex::new(Vec::new()),
            account: found.then(|| AccountRow {
                principal_id: uuid_of(account, "principal"),
                scope_id: uuid_of(account, "scope"),
                user_level: account["level"].as_i64().unwrap_or_default() as i32,
                first_name: first,
                last_name: last,
                // The recording's account stubs carry no `ServiceURLs`, and
                // no case configures an `SRV_` key the merge would write
                // back, so `StoreUserAccount` never runs here. The account
                // service's own loader always builds the dictionary
                // (`UserAccountService.cs` 231, 248), so the pin's null arm
                // has no production counterpart either; `docs/found/Q36d.md`
                // names the departure.
                service_urls: None,
            }),
            refuses,
            token: AuthToken {
                token: text_of(auth, "token"),
                real_id: uuid_of(auth, "real_id"),
            },
            // The recording carries `null: true` and nothing else for the one case
            // whose record is null, which is the pin's `guinfo is not null` at 502
            // and 511; every other case answers a row and carries no such field.
            grid_user: if grid_user["null"].as_bool().unwrap_or(false) {
                None
            } else {
                Some(GridUserInfoRow {
                    online: grid_user["online"].as_bool().unwrap_or(false),
                    last_region: uuid_of(grid_user, "last_region"),
                    last_position: text_of(grid_user, "last_position"),
                    last_look: text_of(grid_user, "last_look_at"),
                    home_region: uuid_of(grid_user, "home_region"),
                    home_position: text_of(grid_user, "home_position"),
                    home_look: text_of(grid_user, "home_look_at"),
                })
            },
            regions: RegionAnswers {
                by_uuid: region["by_uuid"]
                    .as_array()
                    .map(|rows| {
                        rows.iter()
                            .map(region_row)
                            .map(|row| (row.region_id, row))
                            .collect()
                    })
                    .unwrap_or_default(),
                by_name: region["by_name"]
                    .as_array()
                    .map(|rows| {
                        rows.iter()
                            .map(region_row)
                            .map(|row| (row.region_name.clone(), row))
                            .collect()
                    })
                    .unwrap_or_default(),
                defaults: region_list(region, "defaults"),
                fallback: region_list(region, "fallback"),
                online: region_list(region, "online"),
            },
            sessions: (0..stubs["presence"]["sessions"].as_u64().unwrap_or_default())
                .map(|_| Session {
                    user_id: "00000000-0000-4000-8000-0000000000aa".to_string(),
                })
                .collect(),
            login_agent: stubs["presence"]["login_agent"].as_bool().unwrap_or(true),
            inventory_configured: inventory["installed"].as_bool().unwrap_or(true),
            skeleton: match inventory["skeleton"].as_str().unwrap_or("empty") {
                "null" => None,
                "populated" => Some(
                    inventory["folders"]
                        .as_array()
                        .map(|folders| folders.iter().map(folder_row).collect())
                        .unwrap_or_default(),
                ),
                _ => Some(Vec::new()),
            },
            avatar: avatar["installed"].as_bool().unwrap_or(false).then(|| {
                avatar["rows"]
                    .as_array()
                    .map(|rows| {
                        rows.iter()
                            .map(|row| (text_of(row, "key"), text_of(row, "value")))
                            .collect()
                    })
                    .unwrap_or_default()
            }),
        }
    }

    fn log(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn note(&self, line: String) {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(line);
    }
}

/// One region row, as the recording's `RegionRow` renders it: the identity the
/// lookups key on, the URI the god-kill posts to, and the sizes and location
/// the clamp (786-787) reads.
fn region_row(value: &serde_json::Value) -> RegionRow {
    RegionRow {
        server_uri: text_of(value, "server_uri"),
        region_id: uuid_of(value, "region_id"),
        region_name: text_of(value, "region_name"),
        region_size_x: number_of(value, "size_x") as i32,
        region_size_y: number_of(value, "size_y") as i32,
        region_loc_x: number_of(value, "loc_x") as i32,
        region_loc_y: number_of(value, "loc_y") as i32,
    }
}

/// One of the three lists, `null` for the stub's "never configured".
fn region_list(region: &serde_json::Value, key: &str) -> Option<Vec<RegionRow>> {
    region[key]
        .as_array()
        .map(|rows| rows.iter().map(region_row).collect())
}

/// One folder of the populated skeleton, as the recording carries it.
fn folder_row(value: &serde_json::Value) -> FolderBase {
    FolderBase {
        parent_id: uuid_of(value, "parent"),
        kind: number_of(value, "kind") as i16,
        version: number_of(value, "version") as u16,
        name: text_of(value, "name"),
        owner: uuid_of(value, "owner"),
        id: uuid_of(value, "id"),
    }
}

/// One recorded field the oracle rendered as a number — the sizes, the
/// locations, the level — which `text_of` would refuse.
fn number_of(value: &serde_json::Value, key: &str) -> i64 {
    value[key]
        .as_i64()
        .unwrap_or_else(|| panic!("no {key} number in the recording"))
}

impl LoginStores for Store {
    fn user_account(
        &self,
        scope: Uuid,
        first: &str,
        last: &str,
    ) -> LoginFuture<'_, Result<Option<AccountRow>, Failure>> {
        self.note(format!(
            "IUserAccountService.GetUserAccount({scope}, \"{first}\", \"{last}\")"
        ));
        let answer = if self.refuses {
            Err(Failure)
        } else {
            Ok(self.account.clone())
        };
        Box::pin(std::future::ready(answer))
    }

    fn authenticate(
        &self,
        principal: Uuid,
        passwd: &str,
        lifetime: i32,
    ) -> LoginFuture<'_, Result<AuthToken, Failure>> {
        self.note(format!(
            "IAuthenticationService.Authenticate({principal}, \"{passwd}\", {lifetime})"
        ));
        Box::pin(std::future::ready(Ok(self.token.clone())))
    }

    fn grid_user_info(
        &self,
        principal: &str,
    ) -> LoginFuture<'_, Result<Option<GridUserInfoRow>, Failure>> {
        self.note(format!("IGridUserService.GetGridUserInfo(\"{principal}\")"));
        Box::pin(std::future::ready(Ok(self.grid_user.clone())))
    }

    fn logged_out(
        &self,
        principal: &str,
        scope: Uuid,
        region: Uuid,
        position: &str,
        look: &str,
    ) -> LoginFuture<'_, Result<bool, Failure>> {
        self.note(format!(
            "IGridUserService.LoggedOut(\"{principal}\", {scope}, {region}, ({position}), ({look}))"
        ));
        Box::pin(std::future::ready(Ok(true)))
    }

    fn region_by_uuid(
        &self,
        scope: Uuid,
        region: Uuid,
    ) -> LoginFuture<'_, Result<Option<RegionRow>, Failure>> {
        self.note(format!("IGridService.GetRegionByUUID({scope}, {region})"));
        Box::pin(std::future::ready(Ok(self
            .regions
            .by_uuid
            .get(&region)
            .cloned())))
    }

    fn presence_agents(
        &self,
        users: &[String],
    ) -> LoginFuture<'_, Result<Option<Vec<Session>>, Failure>> {
        let listed: Vec<String> = users.iter().map(|user| format!("\"{user}\"")).collect();
        self.note(format!(
            "IPresenceService.GetAgents([{}])",
            listed.join(", ")
        ));
        Box::pin(std::future::ready(Ok(Some(self.sessions.clone()))))
    }

    fn presence_logout(&self, session: Uuid) -> LoginFuture<'_, Result<bool, Failure>> {
        // The recording normalises `UUID.Random()`'s session at 367 the same
        // way, because a random id cannot be compared.
        self.note(format!(
            "IPresenceService.LogoutAgent({})",
            session_spelling(session)
        ));
        Box::pin(std::future::ready(Ok(true)))
    }

    fn inventory_configured(&self) -> bool {
        self.inventory_configured
    }

    fn inventory_skeleton(
        &self,
        principal: Uuid,
    ) -> LoginFuture<'_, Result<Option<Vec<FolderBase>>, Failure>> {
        self.note(format!(
            "IInventoryService.GetInventorySkeleton({principal})"
        ));
        Box::pin(std::future::ready(Ok(self.skeleton.clone())))
    }

    fn presence_login_agent(
        &self,
        principal: &str,
        session: Uuid,
        secure_session: Uuid,
    ) -> LoginFuture<'_, Result<bool, Failure>> {
        // 553's call: the principal the account answered, the session 367 made
        // (normalised, as LogoutAgent's is), and the secure session 489 parsed
        // from the token, which is reproducible and recorded as it is.
        self.note(format!(
            "IPresenceService.LoginAgent(\"{principal}\", {}, {secure_session})",
            session_spelling(session)
        ));
        Box::pin(std::future::ready(Ok(self.login_agent)))
    }

    fn region_by_name(
        &self,
        scope: Uuid,
        name: &str,
    ) -> LoginFuture<'_, Result<Option<RegionRow>, Failure>> {
        self.note(format!("IGridService.GetRegionByName({scope}, \"{name}\")"));
        Box::pin(std::future::ready(Ok(self
            .regions
            .by_name
            .get(name)
            .cloned())))
    }

    fn default_regions(
        &self,
        scope: Uuid,
    ) -> LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>> {
        self.note(format!("IGridService.GetDefaultRegions({scope})"));
        Box::pin(std::future::ready(Ok(self.regions.defaults.clone())))
    }

    fn fallback_regions(
        &self,
        scope: Uuid,
        x: i32,
        y: i32,
    ) -> LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>> {
        self.note(format!(
            "IGridService.GetFallbackRegions({scope}, {x}, {y})"
        ));
        Box::pin(std::future::ready(Ok(self.regions.fallback.clone())))
    }

    fn online_regions(
        &self,
        scope: Uuid,
        x: i32,
        y: i32,
        max_count: i32,
    ) -> LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>> {
        self.note(format!(
            "IGridService.GetOnlineRegions({scope}, {x}, {y}, {max_count})"
        ));
        Box::pin(std::future::ready(Ok(self.regions.online.clone())))
    }

    fn avatar_appearance(
        &self,
        principal: Uuid,
    ) -> LoginFuture<'_, Result<Option<AvatarAppearance>, Failure>> {
        // 633–636: the guard's shape. A case that installed no avatar
        // service makes no call and answers the pin's null fetch, which
        // `MakeAgent` (1072–1073) turns into the default appearance; an
        // installed stub records its line — rendered the way the oracle's
        // `IAvatarService` stub renders it — and answers what the pin's
        // conversion answers over the stored rows: the same rows the
        // recording's `rows` entry carries, through the port the avatar
        // service itself answers with.
        let Some(fields) = self.avatar.clone() else {
            return Box::pin(std::future::ready(Ok(None)));
        };
        self.note(format!("IAvatarService.GetAppearance({principal})"));
        let data = AvatarData {
            avatar_type: 0,
            fields,
        };
        match data.to_appearance() {
            Ok(appearance) => Box::pin(std::future::ready(Ok(appearance))),
            // The recorded rows convert; an error here is a bug in the
            // harness or the port, not a case's answer.
            Err(error) => panic!("the recorded avatar rows do not convert: {error:?}"),
        }
    }

    fn store_user_account(
        &self,
        account: &AccountRow,
        _service_urls: &[(String, String)],
    ) -> LoginFuture<'_, Result<bool, Failure>> {
        // 1148's write-back, rendered the way the recording renders a
        // `UserAccount` (`FlowOracle.cs`'s `Render`): the pin stores the
        // account object it holds, merged URLs included. No recorded case
        // reaches it — the merge writes back only when an account URL is
        // new or changed, and no case configures an `SRV_` key.
        self.note(format!(
            "IUserAccountService.StoreUserAccount(UserAccount{{principal={}, scope={}, level={}, first={}, last={}}})",
            account.principal_id,
            account.scope_id,
            account.user_level,
            json_string(&account.first_name),
            json_string(&account.last_name),
        ));
        Box::pin(std::future::ready(Ok(true)))
    }

    fn grid_user_logged_in(
        &self,
        principal: &str,
    ) -> LoginFuture<'_, Result<GridUserInfoRow, Failure>> {
        // 654's call: the login marker, rendered beside the record
        // lookup's line. No recorded case reaches it — the only launch the
        // admission recording runs fails at `CreateAgent` — so the answer
        // is the configured record, and the rendering is the convention
        // the oracle's grid-user stub will carry when a success case lands.
        self.note(format!("IGridUserService.LoggedIn(\"{principal}\")"));
        Box::pin(std::future::ready(Ok(self
            .grid_user
            .clone()
            .unwrap_or_else(GridUserInfoRow::fabricated))))
    }
}

impl Store {
    /// The row one of the grid's lists holds, keyed by its id: the launch
    /// lines' `GridRegion` rendering reads the region name back, and a
    /// fallback row is not in `by_uuid`.
    fn region_by_id(&self, region_id: Uuid) -> Option<RegionRow> {
        if let Some(row) = self.regions.by_uuid.get(&region_id) {
            return Some(row.clone());
        }
        self.regions
            .defaults
            .iter()
            .flatten()
            .chain(self.regions.fallback.iter().flatten())
            .chain(self.regions.online.iter().flatten())
            .find(|row| row.region_id == region_id)
            .cloned()
    }
}

/// The spelling the recording gives a session `UUID.Random()` made (367): a
/// random id cannot be compared, so its shape is what the rule turns on.
fn session_spelling(session: Uuid) -> String {
    if session.get_version_num() == 4 {
        "session=<uuid-v4>".to_string()
    } else {
        format!("session=<not-v4>{session}")
    }
}

/// A string the way the recording's `Render` quotes one
/// (`FlowOracle.cs`'s `JsonString`): backslash, quote, the three short
/// escapes, and every other control, DEL and non-ASCII character as a
/// lowercase `\uXXXX`. The launch lines' region names and URIs go through
/// it, so a name carrying an escape renders the same on both sides.
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if c < ' ' || c as u32 >= 0x7F => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The sender the god-kill is recorded through. The pin's real send is a
/// POST the oracle's loopback listener captures; this records the same body
/// and answers what a region that accepted it answers.
struct Sender {
    posts: Mutex<Vec<(String, Vec<u8>)>>,
    outcome: Outcome,
}

impl Sender {
    fn new(outcome: Outcome) -> Arc<Self> {
        Arc::new(Self {
            posts: Mutex::new(Vec::new()),
            outcome,
        })
    }

    fn log(&self) -> Vec<(String, Vec<u8>)> {
        self.posts.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl GodKillSender for Sender {
    fn send<'a>(&'a self, url: &'a str, body: &'a [u8]) -> LoginFuture<'a, Outcome> {
        self.posts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((url.to_string(), body.to_vec()));
        let outcome = self.outcome.clone();
        Box::pin(std::future::ready(outcome))
    }
}

// The launch: the recording's `ISimulationService` lines, answered through
// Ferroan's wire seam.

/// One send, structured, beside the line it renders: the wire shape the
/// godlike test asserts — the gzip and keep-alive flags each of the pin's
/// two call sites carries (326's uncompressed, keep-alive access question
/// and 132's compressed create).
#[derive(Clone)]
struct LaunchSend {
    method: LaunchMethod,
    url: String,
    gzip: bool,
    keepalive: bool,
    body: Vec<u8>,
}

/// The launch seam's stand-in for a recorded case. The pin's `SimStub`
/// (`FlowOracle.cs`) implements `ISimulationService` and records its
/// signature lines; Ferroan's seam is the wire, so this answers the same
/// observables — the access answer and the create answer, each carrying the
/// stub's empty reason — through JSON bodies the real parsing reads, and
/// records the same lines into the shared call log.
///
/// The bodies are the shapes a region answering at the interface level
/// answers through the connector: a JSON map the canonicalizer unpacks into
/// `_Result` (`WebUtil.cs` 706–743), so the connector's first branch reads
/// the members (137–140 for the create, 355–361 for the access question)
/// and a failure never reaches the bare-`false` retry at 144. The stub's
/// `QueryAccessResult` and `CreateAgentResult` become the bodies'
/// `success`; the stub's `reason = string.Empty` its `reason`.
struct LaunchRecorder {
    store: Arc<Store>,
    query_access: bool,
    create_agent: bool,
    sends: Mutex<Vec<LaunchSend>>,
}

impl LaunchRecorder {
    fn from_case(case: &serde_json::Value, store: Arc<Store>) -> Self {
        let sim = &case["stubs"]["sim"];
        Self {
            store,
            // The stub's defaults are the recording's: an installed stub
            // answers access and refuses the create unless the case says
            // otherwise, which is the shape every recorded launch case
            // carries.
            query_access: sim["query_access"].as_bool().unwrap_or(true),
            create_agent: sim["create_agent"].as_bool().unwrap_or(false),
            sends: Mutex::new(Vec::new()),
        }
    }

    fn log(&self) -> Vec<LaunchSend> {
        self.sends.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The line the pin's `SimStub` renders for one call, in its `Sig`
    /// shape: the label, the method and the arguments comma-joined, with
    /// `out reason=` as the literal marker the stub writes — it records no
    /// reason value, and the reason the wire answer carries is compared
    /// through the reply instead.
    fn render(&self, method: LaunchMethod, url: &str, body: &[u8]) -> String {
        let parsed: serde_json::Value = serde_json::from_slice(body)
            .unwrap_or_else(|error| panic!("the launch body is not JSON: {error}"));
        match method {
            LaunchMethod::QueryAccess => {
                // 312: ServerURI + "agent/" + agentID + "/" + RegionID + "/".
                let (server_uri, mut ids) = split_launch_url(url, 2).unwrap_or_else(|| {
                    panic!("the access URL {url:?} is not the shape 312 concatenates")
                });
                let region_id = ids.remove(0);
                let agent_id = ids.remove(0);
                let region = self.store.region_by_id(region_id).unwrap_or_else(|| {
                    panic!(
                        "the access question went to region {region_id}, which no stub row holds"
                    )
                });
                // The home URI the access question carries: 1157's null, so
                // the member is absent and the stub renders `null`.
                let home = match parsed.get("agent_home_uri") {
                    Some(value) if !value.is_null() => json_string(
                        value
                            .as_str()
                            .unwrap_or_else(|| panic!("the home URI member is not a string")),
                    ),
                    _ => "null".to_string(),
                };
                let via = parsed
                    .get("viaTeleport")
                    .and_then(|value| value.as_bool())
                    .unwrap_or_else(|| panic!("the access body carries no viaTeleport"));
                format!(
                    "ISimulationService.QueryAccess({}, {}, {}, {}, {}, features={}, out reason=)",
                    grid_region(region_id, &region.region_name, &server_uri),
                    agent_id,
                    home,
                    via,
                    parenthesised(parsed.get("position"), "position"),
                    rendered_features(parsed.get("features")),
                )
            }
            LaunchMethod::Post => {
                // 122: ServerURI + "agent/" + AgentID + "/". The region the
                // create names is the body's `destination_uuid`, which
                // PackData writes (89–92); the URL carries no region id.
                let (server_uri, mut ids) = split_launch_url(url, 1).unwrap_or_else(|| {
                    panic!("the create URL {url:?} is not the shape 122 concatenates")
                });
                let agent_id = ids.remove(0);
                let region_id = Uuid::parse_str(
                    parsed
                        .get("destination_uuid")
                        .and_then(|value| value.as_str())
                        .unwrap_or_else(|| panic!("the create body carries no destination_uuid")),
                )
                .unwrap_or_else(|error| panic!("the destination_uuid is not a UUID: {error}"));
                let region = self.store.region_by_id(region_id).unwrap_or_else(|| {
                    panic!("the create went to region {region_id}, which no stub row holds")
                });
                let flags = parsed
                    .get("teleport_flags")
                    .and_then(|value| value.as_str())
                    .unwrap_or_else(|| panic!("the create body carries no teleport_flags"));
                // The source is 1160's null, so the stub renders `null` and
                // PackData writes no `source_*` members (78–88).
                format!(
                    "ISimulationService.CreateAgent(null, {}, flags={}, agent={}, startpos={}, out reason=)",
                    grid_region(region_id, &region.region_name, &server_uri),
                    flags,
                    agent_id,
                    parenthesised(parsed.get("start_pos"), "start_pos"),
                )
            }
        }
    }
}

impl LaunchSender for LaunchRecorder {
    fn send<'a>(
        &'a self,
        method: LaunchMethod,
        url: &'a str,
        body: &'a [u8],
        gzip: bool,
        keepalive: bool,
    ) -> LoginFuture<'a, Result<LaunchReply, LaunchError>> {
        let line = self.render(method, url, body);
        self.sends
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(LaunchSend {
                method,
                url: url.to_string(),
                gzip,
                keepalive,
                body: body.to_vec(),
            });
        self.store.note(line);
        let success = match method {
            LaunchMethod::QueryAccess => self.query_access,
            LaunchMethod::Post => self.create_agent,
        };
        // The programmed reply answers through the seam's bound check, the
        // way the production send's streaming read does.
        Box::pin(std::future::ready(settle(
            format!(r#"{{"success": {success}, "reason": ""}}"#).into_bytes(),
        )))
    }
}

/// Splits the URL the connector builds — `server_uri` then `agent/` then
/// the ids the pin concatenates (312 for the access question, 122 for the
/// create) — into the server URI exactly as the row held it and the `count`
/// trailing id segments, rightmost first.
fn split_launch_url(url: &str, count: usize) -> Option<(String, Vec<Uuid>)> {
    let inner = url.strip_suffix('/')?;
    let mut parts = inner.rsplitn(count + 1, '/');
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        ids.push(parts.next()?.parse::<Uuid>().ok()?);
    }
    let prefix = parts.next()?.strip_suffix("agent")?;
    Some((prefix.to_string(), ids))
}

/// The `GridRegion` rendering the stub's line carries: `Render`'s shape —
/// the id, the name quoted, the server URI exactly as the row held it. The
/// URI is the URL's own prefix, which 312 and 122 concatenate the row from,
/// so it is the row's value however the recording masked it elsewhere.
fn grid_region(region_id: Uuid, name: &str, server_uri: &str) -> String {
    format!(
        "GridRegion{{regionId={region_id}, name={}, serverUri={}}}",
        json_string(name),
        json_string(server_uri),
    )
}

/// A vector member as the stub renders it: `Render(Vector3)` writes
/// `(x, y, z)` and the body carries `Vector3.ToString()`'s `<x, y, z>`
/// (316's `position.ToString()`); the components' spellings are the raw
/// float rule the recording's `float_to_string` rows carry — fixed notation
/// through exponent 8, the upper-case `E` form past it and below -4 — which
/// the uri case's exponent coordinates tell apart from Rust's `Display`.
fn parenthesised(member: Option<&serde_json::Value>, name: &str) -> String {
    let text = member
        .and_then(|value| value.as_str())
        .unwrap_or_else(|| panic!("the launch body carries no {name} member"));
    let inner = text
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or_else(|| panic!("the {name} member {text:?} is not a Vector3 spelling"));
    format!("({inner})")
}

/// The features member as the stub's line hard-codes it: the login's caller
/// passes an empty list (1157), so the body always carries an empty array
/// and the stub records `features=[]`; a non-empty one would render its
/// UUIDs the way the recording's arrays render, joined and bracketed.
fn rendered_features(member: Option<&serde_json::Value>) -> String {
    let array = member
        .and_then(|value| value.as_array())
        .unwrap_or_else(|| panic!("the access body carries no features member"));
    let items: Vec<String> = array
        .iter()
        .map(|item| item.as_str().unwrap_or("null").to_string())
        .collect();
    format!("[{}]", items.join(", "))
}

/// The service one recorded case built, through the production constructor.
/// The service the recording's own case built. Ferroan reads the same ini text,
/// and the rows the ini format could not carry go in through [`Config::set`],
/// which is the step the oracle took on the loaded config source before the
/// pin's constructor read them.
async fn service_for(
    case: &serde_json::Value,
    store: Arc<Store>,
    sender: Arc<Sender>,
    launch: Arc<dyn LaunchSender>,
) -> LLLoginService {
    let mut config = Config::parse(&text_of(case, "config"))
        .unwrap_or_else(|error| panic!("the recorded config does not parse: {error}"));
    for (section, key, value) in memory_rows(case) {
        config.set(&section, &key, &value);
    }
    let http = reqwest::Client::new();
    let opened = startup::open(&config, &http)
        .await
        .unwrap_or_else(|error| panic!("the recorded config refuses: {error}"));
    LLLoginService::new(opened, store, sender, launch)
}

/// The config rows a case installed on the source rather than wrote into the
/// ini text, because the format is line-based and Nini-core refuses a line
/// feed inside a value. Empty for every case but the escaping one; the
/// recording carries the rows as `config_memory` beside the text.
fn memory_rows(case: &serde_json::Value) -> Vec<(String, String, String)> {
    let Some(rows) = case["config_memory"].as_array() else {
        return Vec::new();
    };
    rows.iter()
        .map(|row| {
            (
                text_of(row, "section"),
                text_of(row, "key"),
                text_of(row, "value"),
            )
        })
        .collect()
}

// The startup recording.

/// The pin's protected field that carries what [`Startup`] holds. The three
/// the recording reports as a compiled pattern or a plugin slot are not
/// [`Startup`]'s and are compared by their own tests below.
/// One of the twenty-one reads, as a function of what [`startup::reads`]
/// answered. An alias because the array's own type is past clippy's
/// complexity threshold and the alias names what it holds.
type FieldRead = fn(&startup::Startup) -> String;

const FIELD_TO_FIELD: [(&str, FieldRead); 21] = [
    ("m_RequireInventory", |s| s.require_inventory.to_string()),
    ("m_MinLoginLevel", |s| s.min_login_level.to_string()),
    ("m_GatekeeperURL", |s| s.gatekeeper_url.clone()),
    ("m_AllowRemoteSetLoginLevel", |s| {
        s.allow_remote_set_login_level.to_string()
    }),
    ("m_MapTileURL", |s| s.map_tile_url.clone()),
    ("m_ProfileURL", |s| s.profile_url.clone()),
    ("m_OpenIDURL", |s| s.open_id_url.clone()),
    ("m_SearchURL", |s| s.search_url.clone()),
    ("m_AgentAppearanceServiceURL", |s| {
        s.agent_appearance_service_url.clone()
    }),
    ("m_Currency", |s| s.currency.clone()),
    ("m_ClassifiedFee", |s| s.classified_fee.clone()),
    ("m_MaxAgentGroups", |s| s.max_agent_groups.to_string()),
    ("m_DestinationGuide", |s| s.destination_guide.clone()),
    ("m_AvatarPicker", |s| s.avatar_picker.clone()),
    ("m_DeniedMacs", |s| s.denied_macs.clone()),
    ("m_DeniedID0s", |s| s.denied_id0s.clone()),
    ("m_MessageUrl", |s| s.message_url.clone()),
    ("m_DSTZone", |s| s.dst_zone.clone()),
    ("m_allowDuplicatePresences", |s| {
        s.allow_duplicate_presences.to_string()
    }),
    ("m_messageKey", |s| s.message_key.clone()),
    ("m_allowLoginFallbackToAnyRegion", |s| {
        s.allow_login_fallback_to_any_region.to_string()
    }),
];

#[tokio::test]
async fn the_startup_reads_match_the_recording() {
    let mut checked = 0;
    for case in cases("startup.json") {
        let id = text_of(&case, "id");
        if case.get("threw").is_some() {
            // The four refusing cases are checked beside them, below.
            continue;
        }
        let config_text = text_of(&case, "config");
        let config = Config::parse(&config_text)
            .unwrap_or_else(|error| panic!("{id}: the recorded config does not parse: {error}"));
        let opened = startup::open(&config, &reqwest::Client::new())
            .await
            .unwrap_or_else(|error| panic!("{id}: the recorded config refuses: {error}"));
        let fields = &case["fields"];
        let mut compared = 0;
        for (name, read) in FIELD_TO_FIELD {
            let recorded = field_text(&fields[name], name, &id);
            assert_eq!(
                read(&opened),
                recorded,
                "{id}: {name} is not what the pin's constructor left in it"
            );
            compared += 1;
        }
        assert_eq!(
            compared,
            FIELD_TO_FIELD.len(),
            "{id}: not every field the recording carries was compared"
        );

        // The welcome message the constructor leaves when no `MessageUrl` is
        // set: the configured text or `DEFAULT_WELCOME_MESSAGE` at 121, and
        // the 193 replacement over whichever answered (191). The four
        // `welcome-*` cases configure a URL and belong to the download test,
        // which answers them from a listener of its own.
        if !text_of(&case, "config").contains("MessageUrl") {
            let stored = opened.welcome_message.as_bytes();
            assert_eq!(
                case["welcome_bytes"].as_u64(),
                Some(stored.len() as u64),
                "{id}: the stored message is not the length the pin stored"
            );
            assert_eq!(
                text_of(&case, "welcome_sha256"),
                sha256_of(stored),
                "{id}: the stored message is not the bytes the pin stored"
            );
            assert_eq!(
                case["welcome_truncated"].as_bool(),
                Some(opened.welcome_message.chars().count() > 256),
                "{id}: the recording's truncation flag does not follow its own rule"
            );
            assert_eq!(
                text_of(&case, "welcome_text"),
                opened.welcome_message,
                "{id}: the configured or default welcome message differs, so the default or the 193 replacement is wrong"
            );
            // The same text from the half that opens no connection: the pin's
            // constructor left this field filled whether or not a download ran
            // (121, 190–193), so `reads` owes the recording's answer too and
            // not an empty one.
            let read = startup::reads(&config)
                .unwrap_or_else(|error| panic!("{id}: the recorded config refuses: {error}"));
            assert_eq!(
                read.welcome_message,
                text_of(&case, "welcome_text"),
                "{id}: the half that opens no connection did not answer the welcome message the pin stored"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 15, "the startup recording changed shape");
}

/// The cases whose refusal text is .NET's own and whose point is the order of
/// the reads rather than the words: `missing-service-specs-with-a-bad-level`
/// puts `GetInt` at 123 in front of the throw at 237, and
/// `bad-groups-after-the-download` puts the download at 174–193 in front of
/// `[Groups]` at 198–201. Both are compared in their own tests, and neither is
/// compared word for word here: the pin's is `Int32.Parse`'s and carries the
/// value, Ferroan's names the key.
const ORDERING_CASES: &[&str] = &[
    "missing-service-specs-with-a-bad-level",
    "bad-groups-after-the-download",
];

#[tokio::test]
async fn the_constructor_refusals_match_the_recording() {
    for case in cases("startup.json") {
        let id = text_of(&case, "id");
        let Some(threw) = case.get("threw").and_then(|value| value.as_str()) else {
            continue;
        };
        // The recording carries the type beside the text, and the two refusal
        // cases the pin throws `Exception` from are compared on it. A row the
        // pin throws another type from is one Ferroan's own text cannot match
        // word for word, and `the_required_key_check_runs_where_the_pin_puts_it`
        // is the test that covers it.
        let (kind, message) = threw
            .split_once(": ")
            .unwrap_or_else(|| panic!("{id}: the recording carries no exception text"));
        assert!(
            kind == "Exception" || ORDERING_CASES.contains(&id.as_str()),
            "{id}: the pin threw a {kind}, which no test here compares"
        );
        if kind != "Exception" {
            continue;
        }
        let config_text = text_of(&case, "config");
        let config = Config::parse(&config_text).unwrap_or_else(|error| panic!("{id}: {error}"));
        let error = startup::reads(&config)
            .err()
            .unwrap_or_else(|| panic!("{id}: the pin threw and Ferroan did not"));
        assert!(
            error.to_string().contains(message),
            "{id}: the pin threw {message:?} and Ferroan said {error:?}"
        );
    }
}

/// 236–238 is the last read the constructor makes, after `GetInt` at 123 and
/// after the download at 174–193, so a config carrying another faulty read
/// throws that one. The recording is the proof of the pin's half: the case
/// below carries no account service **and** a `MinLoginLevel` that will not
/// parse, and the pin threw a `FormatException` over it and never reached the
/// throw at 237.
#[tokio::test]
async fn the_required_key_check_runs_where_the_pin_puts_it() {
    let case = cases("startup.json")
        .into_iter()
        .find(|case| text_of(case, "id") == "missing-service-specs-with-a-bad-level")
        .expect("the startup recording lost the ordering case");
    let threw = text_of(&case, "threw");
    assert!(
        threw.starts_with("FormatException"),
        "the pin did not refuse over the faulty read: {threw}"
    );
    assert!(
        threw.contains("not-a-number"),
        "the pin's refusal names no value: {threw}"
    );
    assert!(
        !threw.contains("missing service specifications"),
        "the pin reached 237, so this case proves nothing about the order"
    );

    // Ferroan reports the faulty read, not the missing key.
    let config = Config::parse(&text_of(&case, "config"))
        .unwrap_or_else(|error| panic!("the recorded config does not parse: {error}"));
    let error = startup::reads(&config)
        .err()
        .unwrap_or_else(|| panic!("a faulty read must refuse the constructor"));
    let report = error.to_string();
    assert!(
        !report.contains("missing service specifications"),
        "Ferroan checked 236 before 123 and hid the faulty read: {report}"
    );
    assert!(
        report.contains("MinLoginLevel"),
        "the refusal names no key: {report}"
    );
    // The two texts are not the same words: the pin's is .NET's `Int32.Parse`
    // and carries the value, and Ferroan's names the key. What the ordering
    // puts in front of the operator is which read failed, and that is what
    // this compares; the wording is not a wire format and is not matched.

    // And the download at 174–193 runs before 236–238 too, so a config that
    // names no service still makes the GET the pin made before it threw. The
    // recording cannot show this — a constructor that throws records no
    // welcome fields — so the listener counts what it answers.
    let (port, handle, hits, _heads) = welcome_server().await;
    let downloading = format!(
        "[LoginService]\nAuthenticationService = <oracle-assembly>\nMessageUrl = http://127.0.0.1:{port}/greeting.txt\n"
    );
    let config = Config::parse(&downloading).expect("the config parses");
    let error = startup::open(&config, &reqwest::Client::new())
        .await
        .expect_err("a config that names no service must still refuse");
    assert!(
        error.to_string().contains("missing service specifications"),
        "the refusal is not the one 237 throws: {error}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "the download at 174–193 did not run before the refusal at 236–238"
    );
    handle.abort();
}

/// The download at 174–193 is not merely before the required-key check at
/// 236–238: `DSTZone` (195), `[Groups] MaxAgentGroups` (198–201),
/// `[PresenceService] AllowDuplicatePresences` (209–213) and `[Messaging]
/// MessageKey` (233–235) all come after it, so a config carrying a faulty read
/// in any of those makes the GET first and reports the error after. The
/// recording is the proof of the pin's half: `bad-groups-after-the-download`
/// carries a `MessageUrl` and a `MaxAgentGroups` that will not parse, the pin
/// threw a `FormatException` over the value, and `downloads` is 1. A
/// constructor that throws stores no welcome field, so the listener's count is
/// the only thing that can show the GET ran, which is why the member is
/// recorded for every case and not only for the four that download.
/// The startup cases whose `MessageUrl` names a listener the oracle started and
/// that answers, so the recording's `downloads` is 1 for them and 0 for the
/// fifteen that configure no URL, refuse before 174, or point at a dead root.
const DOWNLOADS_ANSWER: &[&str] = &[
    "welcome-downloaded",
    "welcome-download-empty",
    "welcome-download-oversized",
    "bad-groups-after-the-download",
];

#[tokio::test]
async fn the_download_runs_before_the_reads_that_follow_it() {
    let case = cases("startup.json")
        .into_iter()
        .find(|case| text_of(case, "id") == "bad-groups-after-the-download")
        .expect("the startup recording lost the ordering case");
    let threw = text_of(&case, "threw");
    assert!(
        threw.starts_with("FormatException"),
        "the pin did not refuse over the faulty read: {threw}"
    );
    assert!(
        threw.contains("not-a-number"),
        "the pin's refusal names no value: {threw}"
    );
    assert_eq!(
        case["downloads"].as_u64(),
        Some(1),
        "the pin made no GET at 174–193 before the read at 198–201"
    );

    // The member counts what it says, across every case. The four that answer
    // are named rather than read out of the config text, because
    // `welcome-download-failed` points `MessageUrl` at the same shape of
    // loopback URL on a port nothing listens on: the text cannot tell a listener
    // from a dead root, and the recording's own count is what says which is
    // which. The other fifteen configure no `MessageUrl` at all, or refuse
    // before 174.
    let mut counted = 0;
    for entry in cases("startup.json") {
        let id = text_of(&entry, "id");
        let want = if DOWNLOADS_ANSWER.contains(&id.as_str()) {
            1
        } else {
            0
        };
        assert_eq!(
            entry["downloads"].as_u64(),
            Some(want),
            "{id}: the recording's download count does not follow its own config"
        );
        counted += 1;
    }
    assert_eq!(counted, 19, "the startup recording changed shape");
    assert_eq!(
        DOWNLOADS_ANSWER.len(),
        4,
        "the cases the recording says downloaded changed count"
    );

    // And Ferroan makes the GET too: the same config against a listener of this
    // test's own, which counts what it answers.
    let (port, handle, hits, _heads) = welcome_server().await;
    let text = format!(
        "[LoginService]\nUserAccountService = <oracle-assembly>\nAuthenticationService = <oracle-assembly>\nMessageUrl = http://127.0.0.1:{port}/greeting.txt\n[Groups]\nMaxAgentGroups = not-a-number\n"
    );
    let config = Config::parse(&text).expect("the config parses");
    let error = startup::open(&config, &reqwest::Client::new())
        .await
        .expect_err("a faulty read must refuse the constructor");
    let report = error.to_string();
    assert!(
        report.contains("MaxAgentGroups"),
        "the refusal names no key: {report}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "the download at 174–193 did not run before the read at 198–201"
    );
    handle.abort();
}

#[tokio::test]
async fn the_client_patterns_are_off_when_the_pin_could_not_compile_them() {
    // LLLoginService.cs 144–172: a pattern that will not compile is logged
    // and the field left null, so the rule stays off and the login is not
    // refused. The recording says so for `bad-client-regex`, where both
    // patterns fail and the constructor still completes.
    let case = cases("startup.json")
        .into_iter()
        .find(|case| text_of(case, "id") == "bad-client-regex")
        .expect("the startup recording lost its bad-client-regex case");
    assert!(case.get("threw").is_none(), "the pin did not refuse");
    assert_eq!(
        case["fields"]["m_AllowedClientsRegex"].as_str(),
        Some("null"),
        "the pin left the allowed pattern null"
    );
    assert_eq!(
        case["fields"]["m_DeniedClientsRegex"].as_str(),
        Some("null"),
        "the pin left the denied pattern null"
    );
    let config = Config::parse(&text_of(&case, "config")).expect("the recorded config");
    let opened = startup::reads(&config)
        .expect("a pattern that will not compile must not refuse the constructor");
    assert!(
        opened.allowed_clients.is_none(),
        "Ferroan compiled a pattern the pin could not"
    );
    assert!(
        opened.denied_clients.is_none(),
        "Ferroan compiled a denied pattern the pin could not"
    );

    // And the two cases that do carry a pattern compile one apiece, which is
    // the other half of the same rule.
    for id in ["every-key", "access-control-section"] {
        let case = cases("startup.json")
            .into_iter()
            .find(|case| text_of(case, "id") == id)
            .unwrap_or_else(|| panic!("the startup recording lost {id}"));
        assert_eq!(
            case["fields"]["m_AllowedClientsRegex"].as_str(),
            Some("Regex"),
            "{id}: the pin compiled the allowed pattern"
        );
        let config = Config::parse(&text_of(&case, "config")).expect("the recorded config");
        let opened = startup::reads(&config).expect("{id}: the recorded config refuses");
        assert!(
            opened.allowed_clients.is_some(),
            "{id}: Ferroan left the pattern the pin compiled"
        );
    }
}

// The welcome download, against a listener of this test's own.

/// A loopback server answering the bodies the recording describes, and the
/// port it listens on. The handle is aborted when the test ends, so nothing
/// is left running behind it. The fourth element is every request head the
/// listener received, verbatim, for the test that compares a header the pin
/// posted with the header Ferroan writes.
async fn welcome_server() -> (
    u16,
    tokio::task::JoinHandle<()>,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<String>>>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the loopback listener");
    let port = listener
        .local_addr()
        .expect("the listener's address")
        .port();
    // How many requests the listener answered, so the download's position
    // against the constructor's last read is checked rather than cited.
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&hits);
    // And the heads themselves, which the god-kill test reads back.
    let heads = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&heads);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut head = Vec::new();
            let mut buffer = [0u8; 1024];
            // The request head only: the oracle's four bodies are served from
            // memory and none of them asks for more.
            while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                match tokio::io::AsyncReadExt::read(&mut socket, &mut buffer).await {
                    Ok(0) | Err(_) => break,
                    // Only the n bytes that arrived — the buffer's rest is
                    // NULs or the previous chunk's, and a split head must not
                    // fuse the request line's tokens the path match reads.
                    Ok(n) => head.extend_from_slice(&buffer[..n]),
                }
                if head.len() > 8192 {
                    break;
                }
            }
            counted.fetch_add(1, Ordering::SeqCst);
            captured
                .lock()
                .expect("the head list")
                .push(String::from_utf8_lossy(&head).into_owned());
            let path = head
                .split(|byte| *byte == b' ')
                .nth(1)
                .map(|part| {
                    String::from_utf8_lossy(part)
                        .trim_end_matches(['\r', '\n'])
                        .to_string()
                })
                .unwrap_or_default();
            let body: Vec<u8> = match path.as_str() {
                // The two-character escape the operator writes, which 193
                // turns into a newline.
                "/greeting.txt" => b"Hello\\nWorld\\n".to_vec(),
                "/empty.txt" => Vec::new(),
                "/big.txt" => vec![b'x'; 1024 * 1024 + 1],
                _ => Vec::new(),
            };
            let mut response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .into_bytes();
            response.extend_from_slice(&body);
            let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, &response).await;
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut socket).await;
        }
    });
    (port, handle, hits, heads)
}

/// A loopback port nothing listens on, for the download that cannot connect.
fn dead_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().expect("its address").port();
    drop(listener);
    port
}

fn sha256_of(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(bytes);
    format!("{:x}", digest.finalize())
}

#[tokio::test]
async fn the_welcome_download_matches_the_recording() {
    let (port, handle, _hits, _heads) = welcome_server().await;
    let dead = dead_port();
    download_cases(port, dead).await;
    handle.abort();
}

async fn download_cases(port: u16, dead: u16) {
    for case in cases("startup.json") {
        let id = text_of(&case, "id");
        if !id.starts_with("welcome-") {
            continue;
        }
        let host = if id == "welcome-download-failed" {
            format!("127.0.0.1:{dead}")
        } else {
            format!("127.0.0.1:{port}")
        };
        let configured = text_of(&case, "config").replace("127.0.0.1:<port>", &host);
        let config = Config::parse(&configured)
            .unwrap_or_else(|error| panic!("{id}: the recorded config does not parse: {error}"));
        let opened = startup::open(&config, &reqwest::Client::new())
            .await
            .unwrap_or_else(|error| panic!("{id}: the recorded config refuses: {error}"));
        let stored = opened.welcome_message.as_bytes();

        // The pin has no bound, so the oversized body is stored whole;
        // Ferroan refuses it under `login.welcome-bytes` and falls back to
        // the configured text, which is the departure docs/LIMITS.md names
        // and the bounds test below checks. It is answered before the
        // length and digest below, which are the pin's and not Ferroan's.
        if id == "welcome-download-oversized" {
            assert_eq!(
                case["welcome_bytes"].as_u64(),
                Some(1024 * 1024 + 1),
                "the oversized case is no longer oversized"
            );
            assert_eq!(
                opened.welcome_message, "Configured welcome",
                "Ferroan stored a body past its own bound"
            );
            continue;
        }

        // The byte length and the digest are the recording's, over the
        // message the pin stored after 193's replacement.
        assert_eq!(
            case["welcome_bytes"].as_u64(),
            Some(stored.len() as u64),
            "{id}: the stored message is not the length the pin stored"
        );
        assert_eq!(
            text_of(&case, "welcome_sha256"),
            sha256_of(stored),
            "{id}: the stored message is not the bytes the pin stored"
        );
        assert_eq!(
            case["welcome_truncated"].as_bool(),
            Some(opened.welcome_message.chars().count() > 256),
            "{id}: the recording's truncation flag does not follow its own rule"
        );

        let recorded = text_of(&case, "welcome_text");
        assert_eq!(
            opened.welcome_message, recorded,
            "{id}: the message differs"
        );
        let head = case["welcome_head"]
            .as_str()
            .expect("the recording carries a head");
        let tail = case["welcome_tail"]
            .as_str()
            .expect("the recording carries a tail");
        assert!(recorded.starts_with(head), "{id}: the head does not match");
        assert!(recorded.ends_with(tail), "{id}: the tail does not match");
    }
}

// The admission.

/// The eight failed replies the recording can name, and the line each is
/// answered at. Every case whose reply is one of them is compared whole —
/// call sequence and reply — since Q36d moved the boundary to the launch's
/// answer at 654; the ninth reply the recording answers, `godlike-flag`'s,
/// is the general constructor and is compared in its own test.
fn named_reply(name: &str) -> Option<fn() -> FailedLoginResponse> {
    type Constructor = fn() -> FailedLoginResponse;
    let statics: [(&str, Constructor); 8] = [
        (
            "LLFailedLoginResponse.UserProblem",
            FailedLoginResponse::user_problem,
        ),
        (
            "LLFailedLoginResponse.GridProblem",
            FailedLoginResponse::grid_problem,
        ),
        (
            "LLFailedLoginResponse.InventoryProblem",
            FailedLoginResponse::inventory_problem,
        ),
        (
            "LLFailedLoginResponse.DeadRegionProblem",
            FailedLoginResponse::dead_region_problem,
        ),
        (
            "LLFailedLoginResponse.LoginBlockedProblem",
            FailedLoginResponse::login_blocked_problem,
        ),
        (
            "LLFailedLoginResponse.UnverifiedAccountProblem",
            FailedLoginResponse::unverified_account_problem,
        ),
        (
            "LLFailedLoginResponse.AlreadyLoggedInProblem",
            FailedLoginResponse::already_logged_in_problem,
        ),
        (
            "LLFailedLoginResponse.InternalError",
            FailedLoginResponse::internal_error,
        ),
    ];
    statics
        .iter()
        .find(|(recorded, _)| *recorded == name)
        .map(|(_, constructor)| *constructor)
}

/// The POST count the recording carries for one case, and why.
fn recorded_posts(case: &serde_json::Value) -> usize {
    case["http"]
        .as_array()
        .map(|posts| posts.len())
        .unwrap_or(0)
}

#[tokio::test]
async fn the_admission_matches_the_recording() {
    let mut compared = 0;
    for case in cases("admission.json") {
        let id = text_of(&case, "id");
        // SetLevel answers a Hashtable and the console case answers no reply
        // at all; both are recorded beside the admission and checked in their
        // own tests below.
        let name = text_of(&case, "reply");
        if !name.starts_with("LLFailedLoginResponse.") {
            continue;
        }
        let recorded: Vec<String> = case["calls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|call| call.as_str().expect("a call is a string").to_string())
            .collect();

        let store = Arc::new(Store::from_case(&case));
        let sender = Sender::new(Outcome::Delivered);
        let launch = Arc::new(LaunchRecorder::from_case(&case, store.clone()));
        let service = service_for(&case, store.clone(), sender.clone(), launch).await;
        let admission = service.admit(&request_of(&case)).await;

        // The call sequence, against the whole recording. Q36d moved the
        // boundary from the Godlike join at 628 to the launch's answer at
        // 654, so every case the admission answers is compared whole: the
        // inventory gate, the skeleton fetch, the presence login, the home
        // region, the destination call and the launch are all in the
        // recording and all in Ferroan's sequence now. The one case the
        // admission answers and the static replies do not name —
        // `godlike-flag`, whose launch fails at `CreateAgent` — answers the
        // general constructor (649) with the launch's reason and is skipped
        // above; its launch lines and reply are compared in
        // `the_godlike_launch_matches_the_recording`.
        let expected: Vec<String> = recorded.iter().map(|call| comparable(call)).collect();
        assert_eq!(
            store.log(),
            expected,
            "{id}: the admission did not make the calls the pin made, in its order"
        );

        // The admission calls the four-argument overload, whose `out realID`
        // Ferroan's one method does not carry; `set_level_matches_the_
        // recording` asserts the other half, that SetLevel calls the
        // three-argument one.
        for call in &recorded {
            if call.starts_with("IAuthenticationService.Authenticate(") {
                assert!(
                    recorded_out_marker(call),
                    "{id}: the admission did not call the four-argument overload"
                );
            }
        }

        // The reply. The catch at 691–696 is its own variant, not a `Refused`
        // carrying the same reply: the caller answers `InternalError` through
        // [`Admission::refusal`] either way, but the two are not the same state
        // and the recording names which one the pin reached.
        let constructor =
            named_reply(&name).unwrap_or_else(|| panic!("{id}: the recording names no reply"));
        if name == "LLFailedLoginResponse.InternalError" {
            assert!(
                matches!(admission, Admission::InternalError),
                "{id}: the pin reached the catch at 691–696 and Ferroan did not"
            );
        } else {
            let Admission::Refused(reply) = &admission else {
                panic!("{id}: the pin answered {name} and Ferroan did not refuse");
            };
            assert_eq!(
                *reply,
                constructor(),
                "{id}: the reply is not the one the pin answered"
            );
        }
        compared += 1;

        // The god-kill's POST. The recording captures what arrived at its
        // loopback listener, so a send the pin could not complete leaves the
        // list empty: `live-session-null-region` has no region and therefore
        // no URI, and `live-session-dead-region`'s region answers a loopback
        // root nothing listens on. Ferroan's sender is the seam the row
        // documents, so it records the attempt either way and the admission
        // is compared above; only the two cases whose POST reached the pin's
        // listener are compared byte for byte.
        let posts = sender.log();
        let dead_region = id == "live-session-dead-region";
        let expected_posts = match recorded_posts(&case) {
            0 if dead_region => 1,
            captured => captured,
        };
        assert_eq!(
            posts.len(),
            expected_posts,
            "{id}: the god-kill was posted {} time(s), the recording expected {}",
            posts.len(),
            expected_posts
        );
        if let Some((url, body)) = posts.first().filter(|_| recorded_posts(&case) > 0) {
            let captured = posted(&case, 0);
            // Ferroan posts the god-kill to the region's `server_uri` verbatim
            // (`native.rs` 1250), and the store hands it the URI the recording
            // carries — the pin's own `ServerURI` with the loopback port already
            // masked — so the two are the same string and no further masking is
            // applied. Q36b masked here because its store fed Ferroan a fixed
            // raw stand-in port instead of the recorded URI; reading the row's
            // own URI makes the stand-in and its mask unnecessary.
            assert_eq!(
                url.as_str(),
                text_of(&captured, "target").as_str(),
                "{id}: the god-kill went somewhere else"
            );
            // The recording fixes the body's timestamp, which is the wall
            // clock the pin's connector wrote (LLLoginService.cs 1259); its
            // own normalisation substitutes it once. Ferroan's is substituted
            // the same way, so the comparison is over everything else.
            let mut mine = members_of(body);
            let recorded = recorded_members(&case, 0);
            let theirs = recorded
                .iter()
                .find(|member| member.starts_with("timestamp="))
                .cloned()
                .expect("the recording's body carries no timestamp");
            for entry in &mut mine {
                if entry.starts_with("timestamp=") {
                    *entry = theirs.clone();
                }
            }
            assert_eq!(
                mine, recorded,
                "{id}: the posted body is not the one the pin posted"
            );
            assert_eq!(
                body.len() as u64,
                captured["bytes"].as_u64().expect("the byte count"),
                "{id}: the posted body is not the length the pin posted"
            );
        }
    }
    // Forty-five cases: thirty-six the admission answers and compares whole,
    // seven SetLevel and one console (both in their own tests below), and
    // `godlike-flag`, whose launch fails at `CreateAgent` and whose reply is
    // therefore the failure path's general `LLFailedLoginResponse` with no
    // static name — skipped above and compared in
    // `the_godlike_launch_matches_the_recording`.
    //
    // Q36c moved the boundary from 522 to the Godlike join, and Q36d from the
    // join to the launch's answer at 654, so every case the admission answers
    // is compared whole: the eleven the Q36b recording left as "past 522" —
    // the empty-skeleton refusals, `live-session-nil-last-region` and
    // `live-session-null-grid-user`, which reach the gate because 511's and
    // 502's guards fail on a nil region and a missing record, and
    // `exception-null-skeleton`, whose null skeleton with `RequireInventory` off
    // throws on the count at 540 — answer the reply the pin answered, and the
    // seven Q36c cases added here (the inventory gate with no service and with
    // a null skeleton, the presence login's failure, the two start locations
    // that match no form, the `uri:` `@` path's null destination and the
    // fabricated grid user) join them. None of the thirty-six reaches the
    // continuation: each refuses before the join, so the launch never runs for
    // them and the only case whose sequence carries `ISimulationService` lines
    // is `godlike-flag`, compared in its own test.
    assert_eq!(
        compared, 36,
        "the recording's admission cases changed count"
    );
}

/// The destination decision, case by case, against `destination.json`.
///
/// The decision the launch consumes is not observable through a `Login` reply,
/// so the oracle drives the pin's own `FindDestination` by reflection and
/// records the destination, the `where`, the position, the lookAt and the flags
/// per case. This test feeds Ferroan the same stubs through the same inputs —
/// the account the admission would have answered, the record (fabricated when
/// the fetch answered null, as 592-598 does), the home looked up through the
/// grid stub — and compares [`LLLoginService::find_destination`]'s answer
/// against the recording, the call sequence included.
#[tokio::test]
async fn the_destination_matches_the_recording() {
    let mut compared = 0;
    for case in cases("destination.json") {
        let id = text_of(&case, "id");
        let store = Arc::new(Store::from_case(&case));
        let sender = Sender::new(Outcome::Delivered);
        let launch = Arc::new(LaunchRecorder::from_case(&case, store.clone()));
        let service = service_for(&case, store.clone(), sender, launch).await;

        // The inputs the drive built, in the admission's order: the account
        // (442-448), the record (497-498, fabricated at 592-598 when the fetch
        // answered null), the scope 464-479 resolves, and the home 564-598
        // looks up — a recorded call here exactly as the pin's 582 logs it.
        let account = store
            .account
            .clone()
            .unwrap_or_else(|| panic!("{id}: a destination case answers an account"));
        let requested = uuid_of(&case["request"], "scope_id");
        let scope = if requested.is_nil() {
            account.scope_id
        } else {
            requested
        };
        let grid_user = store
            .grid_user
            .clone()
            .unwrap_or_else(GridUserInfoRow::fabricated);
        let mut home = None;
        if !grid_user.home_region.is_nil() {
            home = store
                .region_by_uuid(scope, grid_user.home_region)
                .await
                .expect("the store answers the grid service");
        }

        let start = text_of(&case["request"], "start");
        let decision = service
            .find_destination(&account, scope, Some(&grid_user), &start, home.as_ref())
            .await
            .expect("the destination decision answers");

        // The calls, against the whole recording.
        let recorded: Vec<String> = case["calls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|call| call.as_str().expect("a call is a string").to_string())
            .collect();
        assert_eq!(
            store.log(),
            recorded
                .iter()
                .map(|call| comparable(call))
                .collect::<Vec<_>>(),
            "{id}: the decision did not make the calls the pin made, in its order"
        );

        // The decision itself.
        let decision_json = &case["decision"];
        let expected_destination = match &decision_json["destination"] {
            serde_json::Value::Null => None,
            other => Some(region_row(other)),
        };
        assert_eq!(
            decision.destination, expected_destination,
            "{id}: the destination is not the one the pin chose"
        );
        assert!(
            decision.gatekeeper.is_none(),
            "{id}: the gatekeeper is null at this pin"
        );
        assert!(
            decision_json["gatekeeper"].is_null(),
            "{id}: the recording carries a gatekeeper"
        );
        assert_eq!(
            decision.where_,
            text_of(decision_json, "where"),
            "{id}: the where is not the one the pin chose"
        );
        assert_eq!(
            (
                decision.position.x,
                decision.position.y,
                decision.position.z
            ),
            vector3_of(&text_of(decision_json, "position")),
            "{id}: the position is not the one the pin chose"
        );
        assert_eq!(
            (decision.look_at.x, decision.look_at.y, decision.look_at.z),
            vector3_of(&text_of(decision_json, "look_at")),
            "{id}: the lookAt is not the one the pin chose"
        );
        assert_eq!(
            decision.flags,
            number_of(decision_json, "flags") as u32,
            "{id}: the flags are not the ones the pin chose"
        );
        compared += 1;
    }
    // Fifteen cases: the three the home branch answers, the six the last branch
    // answers (the region found, the clamp edges, the nil short-circuit, the
    // unfetchable region, the alternative and the nothing), the four the `uri:`
    // branch answers, and the two the alternative's fallback-versus-online walk
    // answers.
    assert_eq!(
        compared, 15,
        "the recording's destination cases changed count"
    );
}

/// The Godlike join (627-628) and the launch it feeds, against the one case
/// that runs past the join: `godlike-flag`'s recording carries the whole
/// launch — the access question, the create at the joined flags, the
/// fallback walk and the failure path's logout — because the pin's `SimStub`
/// answers the create with a failure. Q36d moved the boundary from the join to
/// the launch's answer at 654, so the case is compared whole: the call
/// sequence with the launch lines the seam's stand-in renders into it, the
/// wire shape each of the pin's two call sites carries, and the reply the
/// failure path (645-651) constructs.
#[tokio::test]
async fn the_godlike_launch_matches_the_recording() {
    let case = cases("admission.json")
        .into_iter()
        .find(|case| text_of(case, "id") == "godlike-flag")
        .expect("the admission recording lost its godlike-flag case");
    let id = text_of(&case, "id");
    let recorded: Vec<String> = case["calls"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|call| call.as_str().expect("a call is a string").to_string())
        .collect();

    // The pin's own joined flags, off the CreateAgent line.
    let create_agent = recorded
        .iter()
        .find(|call| call.starts_with("ISimulationService.CreateAgent("))
        .unwrap_or_else(|| panic!("{id}: the godlike case did not reach CreateAgent"));
    let pinned_flags: u32 = create_agent
        .split_once("flags=")
        .unwrap_or_else(|| panic!("{id}: the CreateAgent line carries no flags"))
        .1
        .split(',')
        .next()
        .unwrap_or_default()
        .parse()
        .unwrap_or_else(|error| panic!("{id}: the CreateAgent flags do not parse: {error}"));

    let store = Arc::new(Store::from_case(&case));
    let sender = Sender::new(Outcome::Delivered);
    let launch = Arc::new(LaunchRecorder::from_case(&case, store.clone()));
    let service = service_for(&case, store.clone(), sender, launch.clone()).await;

    // The launch fails — the stub answers the create with a failure and the
    // grid's fallback list is null — so the admission answers the failure
    // path's reply: the general constructor (649) with the stub's empty
    // reason, which the stand-in's answer body carries too.
    let Admission::Refused(reply) = service.admit(&request_of(&case)).await else {
        panic!("{id}: the godlike launch fails and the admission refuses");
    };
    assert_eq!(
        reply,
        FailedLoginResponse::new("key", ""),
        "{id}: the reply is not the failure path's with the stub's empty reason"
    );

    // The whole call sequence: the stand-in renders the pin's
    // `ISimulationService` lines into the same log, so the sequence carries
    // the access question, the create, the fallback walk and the logout the
    // recording carries, in its order.
    let expected: Vec<String> = recorded.iter().map(|call| comparable(call)).collect();
    assert_eq!(
        store.log(),
        expected,
        "{id}: the godlike admission did not make the calls the pin made, in its order"
    );

    // The wire shape each of the pin's two call sites carries: the access
    // question is uncompressed and keeps its connection alive (326), the
    // create is compressed and closes (132). Two sends and no more — the
    // JSON-map failure never reaches the bare-`false` retry at 144, and the
    // null fallback list ends the walk after the one attempt.
    let sends = launch.log();
    assert_eq!(
        sends.len(),
        2,
        "{id}: the launch made other sends than the pin's two"
    );
    let query = sends
        .iter()
        .find(|send| send.method == LaunchMethod::QueryAccess)
        .unwrap_or_else(|| panic!("{id}: the launch made no access question"));
    assert!(
        !query.gzip && query.keepalive,
        "{id}: the access question is not the shape 326 sends"
    );
    let create = sends
        .iter()
        .find(|send| send.method == LaunchMethod::Post)
        .unwrap_or_else(|| panic!("{id}: the launch made no create"));
    assert!(
        create.gzip && !create.keepalive,
        "{id}: the create is not the shape 132 sends"
    );

    // The URLs, against the two concatenations: the home region's row the
    // destination decision answered, whose URI is empty, so the question
    // went to 312's shape and the create to 122's.
    let agent = uuid_of(&case["stubs"]["account"], "principal");
    let home = uuid_of(&case["stubs"]["grid_user"], "home_region");
    assert_eq!(
        query.url,
        format!("agent/{agent}/{home}/"),
        "{id}: the access question did not go to the URL 312 concatenates"
    );
    assert_eq!(
        create.url,
        format!("agent/{agent}/"),
        "{id}: the create did not go to the URL 122 concatenates"
    );

    // The flags the join left, on the wire body, against the pin's and
    // against the bits.
    let flags: u32 = serde_json::from_slice::<serde_json::Value>(&create.body)
        .expect("the create body is JSON")
        .get("teleport_flags")
        .and_then(|value| value.as_str())
        .unwrap_or_else(|| panic!("{id}: the create body carries no teleport_flags"))
        .parse()
        .unwrap_or_else(|error| panic!("{id}: the create body's flags do not parse: {error}"));
    assert_eq!(
        flags, pinned_flags,
        "{id}: Ferroan's flags are not the ones the pin's launch carried"
    );
    assert_eq!(
        flags,
        TELEPORT_VIA_LOGIN | TELEPORT_VIA_HOME | TELEPORT_GODLIKE,
        "{id}: the level-200 join is ViaLogin | ViaHome | Godlike"
    );
}

/// One scripted answer the recording's sink serves for a launch wire case
/// (`WireAnswer` in `FlowOracle.cs`): the status, the content type and the
/// body the pin's connector saw, in the case's order.
struct ScriptedAnswer {
    status: u16,
    content_type: String,
    body: Vec<u8>,
}

/// One request the launch listener captured, in the shape the recording's
/// `wire` section carries: the method and target the request named — the
/// target reconstructed from the Host header the way the listener's request
/// URL carried it — the content type, the gzip marker, the keep-alive
/// header, the connection token, the body's length as sent, and the body
/// parsed and folded.
#[derive(Debug, Clone)]
struct CapturedRequest {
    method: String,
    target: String,
    content_type: String,
    gzip: bool,
    keep_alive: String,
    connection: String,
    compressed_bytes: usize,
    body: serde_json::Value,
}

/// The recording's sink on a local port: the scripted answers served in
/// order, a 500 past the script the way the oracle's `ScriptResponder`
/// answers, and every request captured whole — the head parsed, the body
/// read to its Content-Length, gunzipped when the marker says so. One
/// request per connection: the answers close, and the flow sends one at a
/// time.
async fn launch_sink(
    script: Vec<ScriptedAnswer>,
) -> (
    u16,
    tokio::task::JoinHandle<()>,
    Arc<Mutex<Vec<CapturedRequest>>>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the loopback listener");
    let port = listener
        .local_addr()
        .expect("the listener's address")
        .port();
    let answers = Arc::new(Mutex::new(script));
    let captured = Arc::new(Mutex::new(Vec::new()));
    let logged = Arc::clone(&captured);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let Some((method, path, headers, raw)) = read_one_request(&mut socket).await else {
                continue;
            };
            let header = |name: &str| {
                headers
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.as_str())
                    .unwrap_or_default()
            };
            let gzip = header("x-content-encoding").eq_ignore_ascii_case("gzip");
            let plain = if gzip {
                let mut plain = Vec::new();
                std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&raw[..]), &mut plain)
                    .expect("the gzip request body decodes");
                plain
            } else {
                raw.clone()
            };
            let parsed = serde_json::from_slice::<serde_json::Value>(&plain)
                .unwrap_or(serde_json::Value::Null);
            let host = header("host");
            let target = if host.is_empty() {
                path.clone()
            } else {
                format!("http://{host}{path}")
            };
            let compressed_bytes = raw.len();
            logged
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(CapturedRequest {
                    method,
                    target,
                    content_type: header("content-type").to_string(),
                    gzip,
                    keep_alive: header("keep-alive").to_string(),
                    connection: header("connection").to_string(),
                    compressed_bytes,
                    body: fold_member("", &parsed),
                });
            let answer = {
                let mut answers = answers.lock().unwrap_or_else(|error| error.into_inner());
                if answers.is_empty() {
                    None
                } else {
                    Some(answers.remove(0))
                }
            }
            .unwrap_or(ScriptedAnswer {
                status: 500,
                content_type: "text/plain".to_string(),
                body: Vec::new(),
            });
            let reason = match answer.status {
                200 => "OK",
                500 => "Internal Server Error",
                _ => "Status",
            };
            let mut response = format!(
                "HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\nContent-Type: {}\r\nConnection: close\r\n\r\n",
                answer.status,
                answer.body.len(),
                answer.content_type,
            )
            .into_bytes();
            response.extend_from_slice(&answer.body);
            let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, &response).await;
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut socket).await;
        }
    });
    (port, handle, captured)
}

/// One request off one connection: the request line's method and target,
/// the headers with their names lowercased, and the body its
/// Content-Length named, read whole — the answers close the connection
/// after one request.
async fn read_one_request(
    socket: &mut tokio::net::TcpStream,
) -> Option<(String, String, Vec<(String, String)>, Vec<u8>)> {
    let mut head = Vec::new();
    let mut body = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = head.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        if head.len() > 65536 {
            return None;
        }
        match tokio::io::AsyncReadExt::read(socket, &mut buffer).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => head.extend_from_slice(&buffer[..n]),
        }
    };
    let (head, rest) = head.split_at(head_end);
    body.extend_from_slice(rest);
    let text = String::from_utf8_lossy(head).into_owned();
    let mut lines = text.lines();
    let mut request = lines.next()?.split(' ');
    let method = request.next()?.to_string();
    let path = request.next()?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    let content_length: usize = headers
        .iter()
        .find(|(key, _)| key == "content-length")
        .map(|(_, value)| value.parse().unwrap_or(0))
        .unwrap_or(0);
    while body.len() < content_length {
        match tokio::io::AsyncReadExt::read(socket, &mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&buffer[..n]),
        }
    }
    Some((method, path, headers, body))
}

/// The fixture's fold (`FlowOracle.cs`'s `FoldToken`): the three members
/// nothing outside fixes answer as their markers when they are string
/// members — the random circuit code (990), the random caps path
/// (`CapsUtil.cs` 53–57) and the random session (367) — at any depth,
/// arrays inheriting the member name. The two UUID members fold run by run
/// at the canonical UUID shape —
/// `[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}`
/// to `<uuid>`, the pattern the recording's own fold uses — so a compound
/// value's separators survive the fold and the bare random UUID answers
/// the marker it always did, while a value the wire does not carry as a
/// UUID keeps its own text and fails the comparison. The secure session
/// (487–489's token parse) is the case's own and is compared as it came.
fn fold_member(member: &str, value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), fold_member(key, item)))
                .collect(),
        ),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(|item| fold_member(member, item)).collect())
        }
        serde_json::Value::String(text) => match member {
            "circuit_code" => serde_json::Value::String("<uint32>".to_string()),
            "caps_path" | "session_id" => {
                // The pattern, the subject and the replacement are fixed and
                // small; the engine's bounds — a 65,536-UTF-16-unit subject
                // and one 250 ms deadline for the call — are the only
                // refusals this arm can earn, and a member the wire carries
                // as a UUID earns neither. A refused call answers the value
                // unfolded, so junk past the bound fails the comparison
                // closed instead of folding to the marker the recording
                // carries.
                let folded = ferroan_regex::replace(
                    "[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}",
                    text,
                    "<uuid>",
                    -1,
                    0,
                )
                .unwrap_or_else(|_| text.clone());
                serde_json::Value::String(folded)
            }
            _ => serde_json::Value::String(text.clone()),
        },
        other => other.clone(),
    }
}

/// The fold keeps a value's shape: the bare random UUID answers the marker
/// it always did, and a compound value answers its runs with the separators
/// between them — the shape the whole-value fold erased and the wire
/// comparison would otherwise not carry.
#[test]
fn the_uuid_fold_keeps_a_compound_value_runs() {
    let bare = serde_json::Value::String("6f9a1c2e-3d4b-4a59-8c7e-0f1e2d3c4b5a".to_string());
    assert_eq!(
        fold_member("caps_path", &bare),
        serde_json::Value::String("<uuid>".to_string()),
        "the bare random UUID must answer the marker it always did"
    );
    let compound = serde_json::Value::String(
        "6f9a1c2e-3d4b-4a59-8c7e-0f1e2d3c4b5a/0a1b2c3d-4e5f-4a69-8b7c-0d1e2f3a4b5c".to_string(),
    );
    assert_eq!(
        fold_member("caps_path", &compound),
        serde_json::Value::String("<uuid>/<uuid>".to_string()),
        "a compound value's runs and separators must survive the fold"
    );
    assert_eq!(
        fold_member("session_id", &bare),
        serde_json::Value::String("<uuid>".to_string()),
    );
    assert_eq!(
        fold_member(
            "circuit_code",
            &serde_json::Value::String("1234567".to_string())
        ),
        serde_json::Value::String("<uint32>".to_string()),
    );
}

/// The fold matches the canonical UUID shape and nothing else. The loose
/// pattern the fold replaced (`[0-9a-fA-F-]{36}` — any 36 characters of
/// hex and dashes) answered the bare marker for `----------------` and for
/// 36 undashed hex characters, so a sender carrying junk in either member
/// recorded the same `<uuid>` the pin's real value answers and passed the
/// wire comparison on a value the wire does not carry. Every value here
/// keeps its own text under the canonical pattern: the first three have no
/// canonical run in them, the truncated and underscored ones miss the
/// shape's exact lengths and separators, and the last is past the engine's
/// 65,536-unit subject bound, where the refused call answers the value
/// unfolded rather than the marker.
#[test]
fn the_uuid_fold_refuses_what_is_not_a_uuid_shape() {
    let refused = [
        "-".repeat(36),
        "a".repeat(36),
        "0123456789abcdef0123456789abcdef0123".to_string(),
        "6f9a1c2e-3d4b-4a59-8c7e-0f1e2d3c4b5".to_string(),
        "6f9a1c2e_3d4b_4a59_8c7e_0f1e2d3c4b5a".to_string(),
        "a".repeat(65_537),
    ];
    for value in &refused {
        for member in ["caps_path", "session_id"] {
            assert_eq!(
                fold_member(member, &serde_json::Value::String(value.clone())),
                serde_json::Value::String(value.clone()),
                "{member}: a value that is not the canonical UUID shape must keep its own text"
            );
        }
    }
}

/// The shape rule cuts both ways: junk glued around a canonical run keeps
/// its own text beside the folded run, so the folded value is never the
/// bare marker, and the upper-case spelling of a canonical run folds like
/// the lower-case one — the pin spells its UUIDs lower-case, and the fold
/// takes either.
#[test]
fn the_uuid_fold_keeps_junk_beside_the_run() {
    let glued = serde_json::Value::String("x6f9a1c2e-3d4b-4a59-8c7e-0f1e2d3c4b5ax".to_string());
    let folded = fold_member("caps_path", &glued);
    assert_ne!(
        folded,
        serde_json::Value::String("<uuid>".to_string()),
        "junk beside a run must not fold to the bare marker"
    );
    assert_eq!(
        folded,
        serde_json::Value::String("x<uuid>x".to_string()),
        "the run folds and the junk beside it survives"
    );
    let upper = serde_json::Value::String("6F9A1C2E-3D4B-4A59-8C7E-0F1E2D3C4B5A".to_string());
    assert_eq!(
        fold_member("session_id", &upper),
        serde_json::Value::String("<uuid>".to_string()),
        "the canonical shape folds in either case"
    );
}

/// The case with the recording's masked port in the live listener's place:
/// every URL the fixture carries masks the sink's port, and the region rows
/// and the wire section both hold the mask.
fn unmask_port(case: &serde_json::Value, port: u16) -> serde_json::Value {
    let text = serde_json::to_string(case).expect("the case re-serializes");
    let text = text.replace("<port>", &port.to_string());
    serde_json::from_str(&text).expect("the unmasked case parses")
}

/// The launch wire end to end (`fixtures/login/flow/launch.json`): the
/// recording's script replayed on a local listener the production
/// `reqwest::Client` sends through as the launch seam, with every captured
/// request compared against the exchanges the oracle recorded from the pin's
/// connector — method, target, content type, the gzip marker, the
/// keep-alive header, the connection token, the folded body, and for the
/// sends whose body holds no random member — the access questions — the
/// body's length as sent, which with an equal folded body means the packed
/// JSON is byte for byte the pin's. The two lengths the create posts carry
/// are not comparable: the gzip stream's length belongs to the compressor,
/// not the message, and the raw length carries the random circuit code's
/// digit count (990's draw varies in length on both sides), which the fold
/// replaces in the value but not in the bytes. The folded bodies carry the
/// create posts' comparison instead. The call sequence and the failure
/// reply's members are compared beside them.
#[tokio::test]
async fn the_launch_wire_matches_the_recording() {
    let cases = cases("launch.json");
    assert_eq!(cases.len(), 3, "the launch recording carries three cases");
    for case in &cases {
        let id = text_of(case, "id");
        let script: Vec<ScriptedAnswer> = case["stubs"]["sim"]["script"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|answer| ScriptedAnswer {
                status: answer["status"].as_u64().unwrap_or(200) as u16,
                content_type: text_of(answer, "content_type"),
                body: text_of(answer, "body").into_bytes(),
            })
            .collect();
        let (port, handle, captured) = launch_sink(script).await;
        let case = unmask_port(case, port);
        let store = Arc::new(Store::from_case(&case));
        let sender = Sender::new(Outcome::Delivered);
        let launch: Arc<dyn LaunchSender> = Arc::new(reqwest::Client::new());
        let service = service_for(&case, store.clone(), sender, launch).await;

        let admission = service.admit(&request_of(&case)).await;
        handle.abort();

        // The failure reply: the general constructor (649) with the launch
        // failure path's reason, compared member for member against the
        // three the recording read off the object the pin answered.
        let Admission::Refused(reply) = &admission else {
            panic!("{id}: the scripted launch fails and the admission refuses");
        };
        let members = &case["reply_members"];
        let rendered = reply.to_osd_map();
        for (member, field) in [("reason", "key"), ("message", "value"), ("login", "login")] {
            let Llsd::String(text) = rendered.get(member) else {
                panic!("{id}: the reply's {member} member is not a string");
            };
            assert_eq!(
                text.as_str(),
                text_of(members, field),
                "{id}: the reply's {member} member is not what the pin answered"
            );
        }

        // The whole call sequence: the store renders the same signature
        // lines the recording carries — the avatar fetch's and the fallback
        // walk's included — in its order.
        let recorded: Vec<String> = case["calls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|call| call.as_str().expect("a call is a string").to_string())
            .collect();
        let expected: Vec<String> = recorded.iter().map(|call| comparable(call)).collect();
        assert_eq!(
            store.log(),
            expected,
            "{id}: the admission did not make the calls the pin made, in its order"
        );

        // The wire: every request the listener captured, against the
        // exchanges the oracle recorded, in order.
        let wire = case["wire"].as_array().cloned().unwrap_or_default();
        let captured = captured
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        assert_eq!(
            captured.len(),
            wire.len(),
            "{id}: the launch made {} sends, the recording carries {}",
            captured.len(),
            wire.len()
        );
        for (send, entry) in captured.iter().zip(&wire) {
            assert_eq!(
                send.method,
                text_of(entry, "method"),
                "{id}: the method differs"
            );
            assert_eq!(
                send.target,
                text_of(entry, "target"),
                "{id}: the target differs"
            );
            assert_eq!(
                send.content_type,
                text_of(entry, "content_type"),
                "{id}: the content type differs"
            );
            assert_eq!(
                send.gzip,
                entry["gzip"].as_bool().unwrap_or(false),
                "{id}: the gzip marker differs"
            );
            assert_eq!(
                send.keep_alive,
                text_of(entry, "keep_alive"),
                "{id}: the keep-alive header differs"
            );
            assert_eq!(
                send.connection,
                text_of(entry, "connection"),
                "{id}: the connection token differs"
            );
            // The raw length is comparable only where the recording carries
            // it: the access questions' bodies hold no random member and
            // their count is the pin's own, byte for byte; the create posts'
            // counts carry the random members' digits and the recording
            // answers them null, and their folded bodies carry the
            // comparison instead.
            if let Some(pinned) = entry["compressed_bytes"].as_u64() {
                assert_eq!(
                    send.compressed_bytes, pinned as usize,
                    "{id}: the send's length is not the pin's"
                );
            }
            assert_eq!(
                send.body, entry["body"],
                "{id}: the {} send's body is not the pin's",
                send.method
            );
        }
    }
}

/// The three components of a recorded vector, as the decision block carries
/// them: the components and commas of the pin's rendering without its
/// parentheses, which the stubs block and the decision both use.
fn vector3_of(text: &str) -> (f32, f32, f32) {
    let mut parts = text.split(", ");
    let component = |part: Option<&str>| -> f32 {
        part.unwrap_or_else(|| panic!("the recorded vector {text:?} has no component"))
            .parse()
            .unwrap_or_else(|error: std::num::ParseFloatError| {
                panic!("the recorded vector {text:?} does not parse: {error}")
            })
    };
    (
        component(parts.next()),
        component(parts.next()),
        component(parts.next()),
    )
}

#[test]
fn the_god_kill_body_matches_the_capture() {
    // The capture is the pin's own body, re-rendered from the members its
    // connector wrote, so it carries the tag the serializer picked for each.
    let path = flow_root().join("god-kill-request.xml");
    let captured = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} cannot be read: {error}", path.display()));
    let want = members_of_text(&captured);
    assert_eq!(want.len(), 18, "the capture carries the wrong member count");
    assert_eq!(
        method_of_text(&captured),
        "grid_instant_message",
        "the capture names another method"
    );

    // The same body Ferroan writes, with the capture's own identifiers.
    let agent = Uuid::parse_str("00000000-0000-4000-8000-0000000000aa").expect("the agent");
    let scope = Uuid::parse_str("00000000-0000-4000-8000-0000000000bb").expect("the scope");
    let wrote = god_kill_body(agent, scope, 1_796_000_000, "grid-key");
    assert_eq!(
        members_of(&wrote),
        want,
        "Ferroan's god-kill body is not the body the pin posted"
    );

    // Byte for byte, envelope included. The capture is the pin's body
    // re-rendered, so the newlines in the file are the fixture writer's and
    // not the wire's; with them removed it is what the pin POSTed, and the
    // length it names is the recording's own `bytes` for the keyed case.
    let flat: Vec<u8> = captured
        .bytes()
        .filter(|byte| !matches!(byte, b'\r' | b'\n'))
        .collect();
    assert!(
        !wrote.contains(&b'\r') && !wrote.contains(&b'\n'),
        "Ferroan's body carries a line break the pin's does not"
    );
    assert_eq!(wrote, flat, "Ferroan's body is not the body the pin posted");
    let keyed = cases("admission.json")
        .into_iter()
        .find(|case| text_of(case, "id") == "live-session")
        .expect("the admission recording lost its live-session case");
    assert_eq!(
        wrote.len() as u64,
        posted(&keyed, 0)["bytes"]
            .as_u64()
            .expect("the recording carries no byte count"),
        "the capture and the recording disagree about the keyed body's length"
    );

    // The one member the connector adds, and the one the serializer writes
    // as an integer: every other member is a string.
    let tags: BTreeMap<String, String> = god_kill_fields(agent, scope, 1_796_000_000, "grid-key")
        .into_iter()
        .map(|(name, _, tag)| (name, tag.to_string()))
        .collect();
    assert_eq!(tags.len(), 18, "the field list changed length");
    assert_eq!(tags["region_handle"], "i4", "region_handle is not an i4");
    for (name, tag) in &tags {
        if name != "region_handle" {
            assert_eq!(tag, "string", "{name} is not a string");
        }
    }

    // And the unkeyed body the recording's second POST carries: seventeen
    // members, and no `message_key` at all.
    let unkeyed = god_kill_fields(agent, scope, 1_796_000_000, "");
    assert_eq!(unkeyed.len(), 17, "the unkeyed field list changed length");
    assert!(
        !unkeyed.iter().any(|(name, _, _)| name == "message_key"),
        "the unkeyed body still carries a message key"
    );
}

/// The same POSTs a second time, as the writer emitted them and not as a
/// document reads them. `god-kill.json` exists because the rendering
/// `god-kill-request.xml` comes from reads every value through `InnerText`,
/// which decodes a character reference back to the character it names, so it
/// cannot tell `&#xD;` from a carriage return — the one distinction the
/// escaping case is about. Its key carries a carriage return, a line feed, a
/// tab, a vertical tab, a form feed, a NUL, a DEL, a no-break space and the
/// three entity characters, and the pin posts the first three raw, spells the
/// middle three `&#xB;`, `&#xC;` and `&#x0;`, and leaves the DEL and the
/// no-break space raw. Ferroan's body is rebuilt from the recorded inputs and
/// compared byte for byte, envelope included.
#[test]
fn every_posted_god_kill_body_is_the_pin_s() {
    let rows = cases("god-kill.json");
    assert_eq!(
        rows.len(),
        3,
        "the recording's god-kill cases changed count"
    );
    // The three ids are the three cases `admission.json` records a POST for,
    // and `the_admission_matches_the_recording` compares Ferroan's own posted
    // body against that recording's member list and byte count through the
    // real service, so the length this file names is checked there as well.
    for case in &rows {
        let id = text_of(case, "id");
        let want = case["body"]
            .as_str()
            .unwrap_or_else(|| panic!("{id}: the recording carries no body"))
            .as_bytes();

        let wrote = recorded_request(case);
        assert_eq!(
            wrote.len() as u64,
            case["folded_bytes"]
                .as_u64()
                .expect("the recording carries no folded byte count"),
            "{id}: the folded body is not the length the recording names"
        );
        assert_eq!(
            wrote, want,
            "{id}: Ferroan's body is not the body the pin posted"
        );
        assert_eq!(
            sha256_of(&wrote),
            text_of(case, "sha256"),
            "{id}: the body's digest is not the one the recording names"
        );
    }

    // The escaping case is the one the file is for, and it is the only one
    // whose key carries a character the writer escapes: asserted here so a
    // recording that lost its controls cannot pass by carrying three plain
    // keys.
    let controls = rows
        .iter()
        .find(|case| text_of(case, "id") == "live-session-message-key-controls")
        .expect("the recording lost the escaping case");
    let key = text_of(controls, "message_key");
    for expected in [
        '\r', '\n', '\t', '\u{b}', '\u{c}', '\u{0}', '\u{7f}', '\u{a0}', '&', '<', '>',
    ] {
        assert!(
            key.contains(expected),
            "the escaping case's key no longer carries {expected:?}"
        );
    }
    // The whole member as the pin spelled it, which is what the byte comparison
    // above reduces to for this case: the letters fix each character's
    // position, so a writer that moved one, dropped one or spelled one
    // differently differs here and not only in a length.
    let body = text_of(controls, "body");
    let spelled = [
        (
            "A\rB\nC\tD",
            "the carriage return, the line feed and the tab raw",
        ),
        ("D&#xB;E", "the vertical tab as an uppercase reference"),
        ("E&#xC;F", "the form feed as an uppercase reference"),
        ("F&#x0;G", "the NUL as an uppercase reference"),
        ("G\u{7f}H", "the DEL raw"),
        ("H\u{a0}I", "the no-break space raw"),
        ("I&amp;J&lt;K&gt;L", "the three entities"),
    ];
    for (text, why) in spelled {
        assert!(
            body.contains(text),
            "the pin's body no longer holds {text:?} ({why})"
        );
    }
}

/// The key the pin read, as the input and not as its own output: the recording
/// carries it from the service's field, so feeding it back is the port's job
/// and not a round trip through the capture.
fn recorded_key(case: &serde_json::Value) -> String {
    let id = text_of(case, "id");
    match &case["message_key"] {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(text) => text.clone(),
        other => panic!("{id}: message_key is recorded as {other}, which is not a key"),
    }
}

/// The body Ferroan writes for one recorded row, from the row's own inputs and
/// not from the row's own body.
fn recorded_request(case: &serde_json::Value) -> Vec<u8> {
    let id = text_of(case, "id");
    let stamp: u32 = text_of(case, "timestamp")
        .parse()
        .unwrap_or_else(|error| panic!("{id}: the recorded timestamp is not a number: {error}"));
    god_kill_body(
        uuid_of(case, "agent"),
        uuid_of(case, "scope"),
        stamp,
        &recorded_key(case),
    )
}

/// One header's value out of a request head, by name and case-insensitively.
fn head_value(head: &str, name: &str) -> Option<String> {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().to_string())
}

/// The head the pin's POST carried and the head Ferroan's send writes. The
/// writer is `XmlRpcRequest.Send` inside the pinned `Library/xmlrpc.dll`, a
/// binary and not source in the tree, so no reading of the connector settles
/// its media type: `god-kill.json` carries what the listener received and this
/// drives Ferroan's own [`god_kill::send`] at a loopback and compares the two.
/// The body is the one the test above compares byte for byte, so head and body
/// are measured on one request and not on two.
#[tokio::test]
async fn the_god_kill_head_carries_the_media_type_the_pin_posted() {
    let rows = cases("god-kill.json");
    assert_eq!(
        rows.len(),
        3,
        "the recording's god-kill cases changed count"
    );
    let (port, handle, _hits, heads) = welcome_server().await;
    let client = reqwest::Client::new();
    for case in &rows {
        let id = text_of(case, "id");
        assert!(
            !text_of(case, "content_type").is_empty(),
            "{id}: the recording carries no media type for the pin's POST"
        );
        let url = format!("http://127.0.0.1:{port}/grid_instant_message");
        // The listener answers with an empty body, which parses as no answer;
        // the request head is what this test is about, and the send's own
        // outcome is the one the connector discards (LLLoginService.cs 1270).
        let _ = god_kill::send(&client, &url, &recorded_request(case)).await;
    }
    handle.abort();
    // The server pushes a head before it answers, so a send that returned has
    // one already; the wait is for a task the runtime has not run yet, and it
    // is bounded so a POST that never arrives fails the test rather than
    // hanging it.
    let mut seen = Vec::new();
    for _ in 0..200 {
        seen = heads.lock().expect("the captured heads").clone();
        if seen.len() >= rows.len() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        seen.len(),
        rows.len(),
        "the loopback did not see one POST per recorded case"
    );
    for (head, case) in seen.iter().zip(rows.iter()) {
        let id = text_of(case, "id");
        let sent = head_value(head, "content-type")
            .unwrap_or_else(|| panic!("{id}: Ferroan's request head carried no Content-Type"));
        assert_eq!(
            sent,
            text_of(case, "content_type"),
            "{id}: the media type Ferroan posts is not the one the pin posted"
        );
    }
}

// SetLevel and the console.

fn recorded_success(case: &serde_json::Value) -> bool {
    let name = text_of(case, "reply");
    let inner = name
        .strip_prefix("Hashtable{")
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or_else(|| panic!("{} is not a Hashtable recording", case["id"]));
    let value = inner
        .split_once('=')
        .unwrap_or_else(|| panic!("{inner} carries no key"))
        .1;
    // LLLoginService.cs 305–308 seeds `["success"] = "false"`, a string, and
    // 349 overwrites it with `true`, a bool; the recording renders both.
    match value {
        "True" | "true" => true,
        "False" | "false" => false,
        other => panic!("the recorded success is neither a bool nor its string: {other}"),
    }
}

#[tokio::test]
async fn set_level_matches_the_recording() {
    let mut checked = 0;
    for case in cases("admission.json") {
        let name = text_of(&case, "reply");
        if !name.starts_with("Hashtable") {
            continue;
        }
        let id = text_of(&case, "id");
        let recorded: Vec<String> = case["calls"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|call| call.as_str().expect("a call is a string").to_string())
            .collect();
        let store = Arc::new(Store::from_case(&case));
        let sender = Sender::new(Outcome::Delivered);
        let launch = Arc::new(LaunchRecorder::from_case(&case, store.clone()));
        let service = service_for(&case, store.clone(), sender, launch).await;
        let request = request_of(&case);
        let level = 137;
        let answered = service
            .set_level(&request.first, &request.last, &request.passwd, level)
            .await;

        assert_eq!(
            store.log(),
            recorded
                .iter()
                .map(|call| comparable(call))
                .collect::<Vec<_>>(),
            "{id}: SetLevel did not make the calls the pin made"
        );
        // The three-argument overload at 333 carries no `out realID`, and the
        // password goes as it came: 330's "We don't support clear passwords
        // here" is the absence of the admission's `$1$` strip.
        for call in &recorded {
            if call.starts_with("IAuthenticationService.Authenticate(") {
                assert!(
                    !recorded_out_marker(call),
                    "{id}: SetLevel called the four-argument overload"
                );
                assert!(
                    call.contains("\"secret\""),
                    "{id}: SetLevel hashed the password the pin passed through"
                );
            }
        }

        let members = match &answered {
            ferroan_http::XmlValue::Struct(table) => table.clone(),
            other => panic!("{id}: SetLevel answered {other:?}"),
        };
        let (key, value) = members
            .first()
            .unwrap_or_else(|| panic!("{id}: SetLevel answered no members"));
        assert_eq!(
            key, "success",
            "{id}: SetLevel's only member is not success"
        );
        let want = recorded_success(&case);
        if want {
            assert!(
                matches!(value, ferroan_http::XmlValue::Bool(true)),
                "{id}: the pin's success is a bool and Ferroan answered {value:?}"
            );
        } else {
            assert!(
                matches!(value, ferroan_http::XmlValue::Text(text) if text == "false"),
                "{id}: the pin's failure is the string \"false\" and Ferroan answered {value:?}"
            );
        }
        // 347: `m_MinLoginLevel = level` is the only thing SetLevel stores and
        // the reply does not carry it, so the recording carries the stored
        // value beside the reply and this is the reading of it. A drive the pin
        // refuses leaves the configured value alone, which the recording shows
        // beside the refusal, and 450 admits or refuses on this field, so what
        // SetLevel leaves in it is observable behaviour and not an internal.
        // Without this the assignment has no mutation that kills it.
        let stored = case
            .get("min_login_level")
            .and_then(|field| field.as_str())
            .unwrap_or_else(|| panic!("{id}: the recording carries no stored level"));
        assert_eq!(
            service.min_login_level().to_string(),
            stored,
            "{id}: SetLevel left the stored level where the pin's 347 does not"
        );
        checked += 1;
    }
    assert_eq!(checked, 7, "the recording's SetLevel cases changed count");
}

#[tokio::test]
async fn the_console_commands_match_the_recording() {
    let case = cases("admission.json")
        .into_iter()
        .find(|case| text_of(case, "reply") == "console")
        .expect("the recording lost its console case");
    let id = text_of(&case, "id");

    // The three commands the constructor registered (289–293).
    let registered: Vec<String> = case["commands"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|line| line.as_str().expect("a command is a string").to_string())
        .collect();
    assert_eq!(
        registered.len(),
        3,
        "{id}: the pin registered other commands"
    );
    for wanted in ["login level", "login reset", "login text"] {
        assert!(
            registered.iter().any(|line| line.contains(wanted)),
            "{id}: the pin did not register {wanted}"
        );
    }

    let store = Arc::new(Store::from_case(&case));
    let sender = Sender::new(Outcome::Delivered);
    let launch = Arc::new(LaunchRecorder::from_case(&case, store.clone()));
    let service = service_for(&case, store, sender, launch).await;

    // The oracle echoes each command it dispatches and captures what the
    // pin wrote to its console beside it.
    let console: Vec<String> = case["console"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|line| {
            line.as_str()
                .expect("a console line is a string")
                .to_string()
        })
        .collect();
    let mut index = 0;
    let mut dispatched = 0;
    while index < console.len() {
        if !console[index].starts_with("--- ") {
            panic!(
                "{id}: the console transcript lost its order at {:?}",
                console[index]
            );
        }
        let argv: Vec<&str> = console[index]["--- ".len()..]
            .split(' ')
            .filter(|part| !part.is_empty())
            .collect();
        index += 1;
        if argv.first().is_some_and(|part| *part == "state") {
            // The oracle's own dump of the service's state, not a command.
            // Every value it names is read out of the recording rather than
            // hardcoded, and `min_login_level` is the field the admission's
            // level rule (450) reads and the two commands above changed, so a
            // console write nothing can observe is a red line here.
            let mut state: Vec<(String, String)> = Vec::new();
            while index < console.len() && !console[index].starts_with("--- ") {
                let (key, value) = console[index].split_once('=').unwrap_or_else(|| {
                    panic!("{id}: the state line {:?} carries no key", console[index])
                });
                state.push((key.to_string(), value.to_string()));
                index += 1;
            }
            assert!(!state.is_empty(), "{id}: the recording dumped no state");
            for (key, value) in &state {
                let number = |what: &str| {
                    value
                        .parse::<i64>()
                        .unwrap_or_else(|error| panic!("{id}: {what} is not a number: {error}"))
                };
                match key.as_str() {
                    "welcome" => assert_eq!(
                        service.welcome_message(),
                        *value,
                        "{id}: 1219–1222 prints what was typed and then replaces it"
                    ),
                    "welcome_length" => assert_eq!(
                        service.welcome_message().chars().count() as i64,
                        number("welcome_length"),
                        "{id}: the stored message is not the length the recording names"
                    ),
                    "min_login_level" => assert_eq!(
                        service.min_login_level() as i64,
                        number("min_login_level"),
                        "{id}: the level the commands left is not the one the recording reads"
                    ),
                    other => {
                        panic!("{id}: the recording dumps {other}, which Ferroan does not expose")
                    }
                }
            }
            break;
        }
        let outcome = service.command(&argv);
        dispatched += 1;
        let mut written = 0;
        while index < console.len() && !console[index].starts_with("--- ") {
            assert!(
                !outcome.lines.is_empty(),
                "{id}: the pin wrote a line and Ferroan wrote none"
            );
            assert_eq!(
                outcome.lines[written], console[index],
                "{id}: the console line for {:?} differs",
                argv
            );
            written += 1;
            index += 1;
        }
        assert_eq!(
            written,
            outcome.lines.len(),
            "{id}: Ferroan wrote {} line(s) and the pin wrote {written}",
            outcome.lines.len()
        );
    }
    assert_eq!(dispatched, 7, "{id}: the oracle dispatched other commands");
}

// The Ferroan-side bounds the recording cannot reach.

#[tokio::test]
async fn the_ferroan_side_bounds_refuse_what_the_pin_stores_whole() {
    // The pin has no bound on the welcome download, so `big.txt`'s
    // megabyte-plus-one is stored (LLLoginService.cs 174–193). Ferroan
    // measures the body chunk by chunk and refuses it under
    // `login.welcome-bytes`, falling back to the configured text.
    let (port, handle, _hits, _heads) = welcome_server().await;
    let text = text_of(
        &cases("startup.json")
            .into_iter()
            .find(|case| text_of(case, "id") == "welcome-download-oversized")
            .expect("the startup recording lost its oversized case"),
        "config",
    )
    .replace("127.0.0.1:<port>", &format!("127.0.0.1:{port}"));
    let config = Config::parse(&text).expect("the recorded config");
    let opened = startup::open(&config, &reqwest::Client::new())
        .await
        .expect("the bound refuses the download and falls back, not the constructor");
    assert_eq!(
        opened.welcome_message, "Configured welcome",
        "Ferroan stored a body past login.welcome-bytes"
    );
    handle.abort();

    // The access-control bound is per key, so one long list does not crowd
    // out three short ones (D249); the recording's four texts are all short.
    // The row names all four keys, and the bound is per key and not summed,
    // so each is measured on its own beside three short ones.
    let mut long = String::new();
    for _ in 0..(64 * 1024 / 4) {
        long.push_str("aaaa:");
    }
    assert!(
        long.len() > 64 * 1024,
        "the test text is not past the bound"
    );
    for key in [
        "AllowedClients",
        "DeniedClients",
        "DeniedMacs",
        "DeniedID0s",
    ] {
        // The other three are short, so one long text does not crowd them
        // out; the key under test is not also written short, because Nini
        // keeps the first of a repeated key and the long one would never be
        // read at all.
        let short = [
            ("AllowedClients", "viewer"),
            ("DeniedClients", "viewer"),
            ("DeniedMacs", "02:00:00:00:00:aa"),
            ("DeniedID0s", "id0-01"),
        ]
        .into_iter()
        .filter(|(name, _)| *name != key)
        .map(|(name, value)| format!("{name} = {value}\n"))
        .collect::<String>();
        let bounded = format!(
            "[LoginService]\nUserAccountService = <oracle-assembly>\nAuthenticationService = <oracle-assembly>\n{short}{key} = {long}\n"
        );
        let config = Config::parse(&bounded)
            .unwrap_or_else(|error| panic!("{key}: the config does not parse: {error}"));
        let error = startup::reads(&config)
            .err()
            .unwrap_or_else(|| panic!("{key}: a 64 Ki+1 access-control text must be refused"));
        let report = error.to_string();
        assert!(
            report.contains("65536-byte bound"),
            "{key}: the refusal does not name the bound it breached: {report}"
        );
        assert!(
            report.contains(key),
            "{key}: the refusal does not name the key: {report}"
        );
    }

    // And all four short together are not refused. Their total is under the
    // bound either way, so this case cannot tell a per-key bound from a summed
    // one, and neither can the case after it: a summed bound refuses the first
    // key the module reads, whatever key the loop above is testing.
    let summed = "[LoginService]\nUserAccountService = <oracle-assembly>\nAuthenticationService = <oracle-assembly>\nAllowedClients = viewer\nDeniedClients = viewer\nDeniedMacs = 02:00:00:00:00:aa\nDeniedID0s = id0-01\n";
    let config = Config::parse(summed).expect("the config parses");
    let opened =
        startup::reads(&config).expect("four short texts must not be refused for their total");
    assert!(opened.allowed_clients.is_some() && opened.denied_clients.is_some());

    // Four texts each under the bound and four times it together. **This case
    // is not what sees the summed half of the rule**, and the measurement is
    // the one `docs/found/Q36b.md` carries: both summed shapes — the four
    // charged twice over and the four charged once — are killed by `the
    // refusal does not name the key`, which is the loop above's own assertion
    // and not this case's, so under that mutation the loop fails first and
    // this case is never reached. What this case alone sees is a *tightened*
    // per-key cap: of the battery's six mutations `quarter-cap` is the one
    // killed by this assertion, `four texts each under the bound are read
    // whole together`. Each text is 60,000 bytes, twelve thousand
    // five-character runs, under the 65,536 the per-key bound allows and under
    // the 65,536 the pattern parse allows once its four-character prefix is
    // counted; four of them together are 240,000.
    let four = "aaaa:".repeat(12_000);
    assert!(
        four.len() == 60_000,
        "the text is not the length the comment names"
    );
    assert!(
        four.len() < 64 * 1024,
        "the four texts are not each under the bound"
    );
    assert!(
        4 * four.len() > 64 * 1024,
        "the four texts together are not past the bound"
    );
    let together = format!(
        "[LoginService]\nUserAccountService = <oracle-assembly>\nAuthenticationService = <oracle-assembly>\nAllowedClients = {four}\nDeniedClients = {four}\nDeniedMacs = {four}\nDeniedID0s = {four}\n"
    );
    let config = Config::parse(&together).expect("the config parses");
    let four_together =
        startup::reads(&config).expect("four texts each under the bound are read whole together");
    assert_eq!(
        four_together.denied_macs, four,
        "a text under the bound was cut because three others were long too"
    );
    assert_eq!(
        four_together.denied_id0s, four,
        "the fourth text was cut with the other three"
    );
    assert!(
        four_together.allowed_clients.is_some() && four_together.denied_clients.is_some(),
        "a pattern under the bound compiled to nothing"
    );
    // The report goes out under the id docs/LIMITS.md's row names, and the
    // constant the code reports is the one the catalog carries.
    assert_eq!(
        ferroan_diag::LOGIN_ACCESS_CONTROL_BYTES,
        "login.access-control-bytes"
    );
    assert_eq!(ferroan_diag::LOGIN_WELCOME_BYTES, "login.welcome-bytes");
    assert_eq!(startup::WELCOME_BYTE_CAP, 1024 * 1024);
}

/// `login.section-bytes`: the `[LoginService]` snapshot the per-login
/// `SRV_` merge walks is bounded in total — every key and value summed —
/// and measured as it collects, so a section one byte past the total
/// refuses the startup naming the bound, while a section exactly at the
/// total reads whole and retains its value. The pin walks the section's
/// keys per login at any size (1115's `GetKeys()`).
#[test]
fn the_section_snapshot_refuses_past_its_total_and_reads_whole_at_it() {
    let others = "UserAccountService".len()
        + "<oracle-assembly>".len()
        + "AuthenticationService".len()
        + "<oracle-assembly>".len()
        + "SearchURL".len();
    let at = startup::SECTION_BYTE_CAP - others;
    let section = |value: &str| {
        format!(
            "[LoginService]\nUserAccountService = <oracle-assembly>\nAuthenticationService = <oracle-assembly>\nSearchURL = {value}\n"
        )
    };
    let config = Config::parse(&section(&"x".repeat(at))).expect("the config parses");
    let opened = startup::reads(&config).expect("a section exactly at the bound reads whole");
    assert_eq!(
        opened
            .login_keys
            .iter()
            .find(|(key, _)| key == "SearchURL")
            .map(|(_, value)| value.len()),
        Some(at),
        "the snapshot did not retain the section's value whole"
    );

    let over = Config::parse(&section(&"x".repeat(at + 1))).expect("the config parses");
    let error =
        startup::reads(&over).expect_err("a section one byte past the bound must be refused");
    let report = error.to_string();
    assert!(
        report.contains("1048576-byte bound"),
        "the refusal does not name the bound it breached: {report}"
    );
    // The report goes out under the id docs/LIMITS.md's row names, and the
    // constant the code reports is the one the catalog carries.
    assert_eq!(ferroan_diag::LOGIN_SECTION_BYTES, "login.section-bytes");
    assert_eq!(startup::SECTION_BYTE_CAP, 1024 * 1024);
}

// The wire helpers.

/// The members of an XML-RPC call the pin posted, in the ordinal order the
/// recording folds them into: `name=tag:value`.
fn members_of(body: &[u8]) -> Vec<String> {
    let text = String::from_utf8(body.to_vec()).expect("the body is UTF-8");
    members_of_text(&text)
}

fn members_of_text(text: &str) -> Vec<String> {
    let mut members: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("<member><name>") {
        rest = &rest[at + "<member><name>".len()..];
        let name = between(rest, "</name><value><");
        rest = &rest[name.1..];
        let tag = between(rest, ">");
        let value = &rest[tag.1..];
        let close = format!("</{}>", tag.0);
        let end = value
            .find(&close)
            .unwrap_or_else(|| panic!("a {} member does not close", tag.0));
        members.push(format!("{}={}:{}", name.0, tag.0, &value[..end]));
        rest = &value[end + close.len()..];
    }
    members.sort();
    members
}

fn method_of_text(text: &str) -> String {
    let after = text
        .find("<methodName>")
        .map(|at| &text[at + "<methodName>".len()..])
        .expect("the body names no method");
    between(after, "</methodName>").0.to_string()
}

fn between(text: &str, end: &str) -> (String, usize) {
    let stop = text
        .find(end)
        .unwrap_or_else(|| panic!("no {end:?} in the recorded body"));
    (text[..stop].to_string(), stop + end.len())
}

/// One recorded POST. The oracle carries each exchange as JSON text inside
/// the array, the shape its own writer produces, so it is parsed here.
fn posted(case: &serde_json::Value, index: usize) -> serde_json::Value {
    let entry = &case["http"][index];
    let text = entry
        .as_str()
        .unwrap_or_else(|| panic!("{}: the recorded POST is not text", case["id"]));
    serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("{}: the recorded POST does not parse: {error}", case["id"]))
}

fn recorded_members(case: &serde_json::Value, index: usize) -> Vec<String> {
    posted(case, index)["members"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|member| member.as_str().expect("a member is a string").to_string())
        .collect()
}
