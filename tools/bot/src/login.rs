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
// Written for Ferroan from the C# sources
//   OpenMetaverse/Login.cs (LoginParams, the XML-RPC login struct, the
//     password MD5, LoginResponseData parsing, the indeterminate redirect)
//   OpenMetaverse.Types/Utils.cs (MD5: "$1$" and the lower-case hex digest)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   Source/OpenSim.Server.Handlers/Login/LLLoginHandlers.cs (the members
//     HandleXMLRPCLogin reads)
//   Source/OpenSim.Services.LLLoginService/LLLoginService.cs (a leading
//     "$1$" is stripped; the password is not truncated)
//   Source/OpenSim.Services.LLLoginService/LLLoginResponse.cs (ToHashtable
//     and LLFailedLoginResponse.ToHashtable)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The `mac` and `id0` values are the ones Tranquillity's CreateAgent
// recorded for this program in fixtures/region-login/exchanges.json.
// This file is a clean rewrite for the MIT relicense (Q408) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! XML-RPC `login_to_simulator`.

use std::fmt;
use std::net::Ipv4Addr;
use std::time::Duration;

use ferroan_diag::{self, BOT_LOGIN_BODY, BOT_LOGIN_REDIRECTS, Kind};
use ferroan_llsd::{Llsd, Map};
use md5::{Digest, Md5};
use uuid::Uuid;

use crate::body::{BodyError, read_limited};
use crate::xmlrpc::{self, XmlRpcError};

/// Sent in the `channel` member. Tranquillity stores it on the session.
pub const CHANNEL: &str = "Ferroan Bot";
/// Sent in the `version` member, after [`CHANNEL`] and a space.
pub const LOGIN_VERSION: &str = "0.1.0";

/// Login replies larger than this are refused. A new test user's inventory
/// skeleton is far smaller. Raised later if a scenario needs a bigger reply.
pub const MAX_LOGIN_BODY: usize = 8 * 1024 * 1024;

/// Members the bot asks the login reply to include. Tranquillity's handler
/// at the pinned revision fills inventory and textures without reading this
/// list; it is still sent so the request has the same shape as a viewer.
pub const LOGIN_OPTIONS: &[&str] = &[
    "inventory-root",
    "inventory-skeleton",
    "inventory-lib-root",
    "inventory-lib-owner",
    "inventory-skel-lib",
    "gestures",
    "display_names",
    "login-flags",
    "global-textures",
];

/// `MAC` label, recorded by Tranquillity as the circuit's `mac`.
const MAC_LABEL: &str = "0f5a39cc9a19df5fbd6964023ad37534";
/// `ID0` label, recorded by Tranquillity as the circuit's `id0`.
const ID0_LABEL: &str = "48c037d88d22c5ee0d6dc1eb95091145";
/// `NetworkManager.GetPlatform` for Linux, where the live harness runs. A
/// fixed value keeps the request the same on every host.
const PLATFORM: &str = "lnx";
/// Characters allowed in each of the first and last names.
const NAME_LIMIT: usize = 64;
/// Characters allowed in the password before it is hashed.
const PASSWORD_LIMIT: usize = 1024;
/// `indeterminate` replies followed before the login gives up.
const REDIRECT_LIMIT: usize = 5;
/// The whole login request, including a slow inventory skeleton.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const ROUTE: &str = "bot.login";

#[derive(Clone, PartialEq, Eq)]
pub struct LoginRequest {
    pub login_uri: String,
    /// `First Last`, or one name (last name `Resident`).
    pub username: String,
    pub password: String,
    pub start: String,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LoginRequest")
            .field("login_uri", &self.login_uri)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("start", &self.start)
            .finish()
    }
}

#[derive(Clone, PartialEq)]
pub struct LoginResponse {
    pub agent_id: Uuid,
    pub session_id: Uuid,
    pub secure_session_id: Uuid,
    pub first_name: String,
    pub last_name: String,
    pub sim_ip: Ipv4Addr,
    pub sim_port: u16,
    pub circuit_code: u32,
    pub region_x: u32,
    pub region_y: u32,
    pub region_size_x: u32,
    pub region_size_y: u32,
    pub seed_capability: String,
    pub look_at: [f32; 3],
    pub message: String,
    pub inventory_root: Uuid,
    /// The reply, kept for scenarios that need a field this struct does not.
    pub raw: Llsd,
}

impl fmt::Debug for LoginResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The session ids, the circuit code and the seed are credentials.
        formatter
            .debug_struct("LoginResponse")
            .field("agent_id", &self.agent_id)
            .field("first_name", &self.first_name)
            .field("last_name", &self.last_name)
            .field("sim_ip", &self.sim_ip)
            .field("sim_port", &self.sim_port)
            .field("region_x", &self.region_x)
            .field("region_y", &self.region_y)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoginError {
    #[error("login name or password is empty or too long")]
    Credentials,
    #[error("http: {0}")]
    Http(String),
    #[error("login server status {0}")]
    Status(u16),
    #[error("login reply is {got} bytes, over the {limit} byte limit")]
    TooLarge { got: usize, limit: usize },
    #[error("fault {code}: {message}")]
    Fault { code: i32, message: String },
    #[error("login refused ({reason}): {message}")]
    Refused { reason: String, message: String },
    #[error("malformed login reply ({0})")]
    Malformed(&'static str),
    #[error("the login reply was not XML-RPC")]
    NotXmlRpc,
    #[error("too many login redirects")]
    TooManyRedirects,
}

impl From<XmlRpcError> for LoginError {
    fn from(error: XmlRpcError) -> Self {
        match error {
            XmlRpcError::Fault { code, message } => LoginError::Fault { code, message },
            XmlRpcError::Xml(_) | XmlRpcError::Malformed => LoginError::NotXmlRpc,
        }
    }
}

/// The HTTP client the bot uses for login and capabilities. Redirects are
/// not followed: a login redirect is the reply's `next_url`, and a
/// capability that answers 3xx is reported as that status.
pub fn http_client() -> Result<reqwest::Client, LoginError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|error| LoginError::Http(error.to_string()))
}

/// `$1$` plus the md5 hex of the password. Linden Lab grids truncate to
/// 16 characters, as the viewer does. A value that is already `$1$` and 35
/// characters is sent unchanged.
pub fn hash_password(password: &str, truncate16: bool) -> String {
    if password.len() == 35 && password.starts_with("$1$") {
        return password.to_owned();
    }
    let text = if truncate16 {
        match password.char_indices().nth(16) {
            Some((end, _)) => &password[..end],
            None => password,
        }
    } else {
        password
    };
    let digest = Md5::digest(text.as_bytes());
    let mut out = String::with_capacity(35);
    out.push_str("$1$");
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// A login URI on Second Life's own grids.
pub fn is_linden_grid(uri: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(uri) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    ["lindenlab.com", "secondlife.com", "secondlife.io"]
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

/// First token, then the next token, or `Resident` when there is one token.
/// Separators are space and `.`.
pub fn split_username(username: &str) -> (String, String) {
    let mut tokens = username.split([' ', '.']).filter(|token| !token.is_empty());
    let first = tokens.next().unwrap_or_default().to_owned();
    let last = tokens.next().unwrap_or("Resident").to_owned();
    (first, last)
}

/// The login struct. `mac` and `id0` are fixed labels for this program,
/// not a hash of the machine it runs on.
pub fn build_params(request: &LoginRequest) -> Result<Llsd, LoginError> {
    let (first, last) = split_username(&request.username);
    let name_ok = |name: &str| !name.is_empty() && name.chars().count() <= NAME_LIMIT;
    if !name_ok(&first)
        || !name_ok(&last)
        || request.password.is_empty()
        || request.password.chars().count() > PASSWORD_LIMIT
    {
        return Err(LoginError::Credentials);
    }
    let passwd = hash_password(&request.password, is_linden_grid(&request.login_uri));
    let options = LOGIN_OPTIONS
        .iter()
        .map(|option| Llsd::String((*option).to_owned()))
        .collect();
    let mut login = Map::new();
    login.insert("first".into(), Llsd::String(first));
    login.insert("last".into(), Llsd::String(last));
    login.insert("passwd".into(), Llsd::String(passwd));
    login.insert("start".into(), Llsd::String(request.start.clone()));
    login.insert("channel".into(), Llsd::String(CHANNEL.into()));
    login.insert(
        "version".into(),
        Llsd::String(format!("{CHANNEL} {LOGIN_VERSION}")),
    );
    login.insert("platform".into(), Llsd::String(PLATFORM.into()));
    login.insert(
        "platform_version".into(),
        Llsd::String(LOGIN_VERSION.into()),
    );
    login.insert("mac".into(), Llsd::String(MAC_LABEL.into()));
    login.insert("id0".into(), Llsd::String(ID0_LABEL.into()));
    login.insert("agree_to_tos".into(), Llsd::String("true".into()));
    login.insert("read_critical".into(), Llsd::String("true".into()));
    login.insert("last_exec_event".into(), Llsd::Integer(0));
    login.insert("options".into(), Llsd::Array(options));
    Ok(Llsd::Map(login))
}

/// `[r0.1, r0.9, r0]` as three floats.
pub fn parse_ll_vector(text: &str) -> Option<[f32; 3]> {
    let inner = text.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut parts = inner.split(',');
    let mut out = [0.0f32; 3];
    for slot in &mut out {
        let part = parts.next()?.trim();
        let number = part.strip_prefix('r').unwrap_or(part);
        *slot = number.trim().parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(out)
}

/// A member Tranquillity writes as an `Int32` and the bot reads unsigned.
fn int_member(reply: &Llsd, key: &'static str) -> Result<u32, LoginError> {
    match reply.get(key) {
        Llsd::Integer(value) => Ok(*value as u32),
        Llsd::String(text) => text
            .trim()
            .parse::<i64>()
            .map(|value| value as u32)
            .map_err(|_| LoginError::Malformed(key)),
        _ => Err(LoginError::Malformed(key)),
    }
}

fn uuid_member(reply: &Llsd, key: &'static str) -> Result<Uuid, LoginError> {
    Uuid::parse_str(reply.get(key).to_string_value().trim()).map_err(|_| LoginError::Malformed(key))
}

/// `inventory-root` is an array holding one struct with `folder_id`
/// (`LoginResponseData.ParseMappedUUID`).
fn inventory_root(reply: &Llsd) -> Uuid {
    let folders = reply.get("inventory-root");
    if folders.len() != 1 {
        return Uuid::nil();
    }
    folders.at(0).get("folder_id").as_uuid()
}

/// The circuit fields of a `login` = `true` reply.
pub fn parse_success(value: Llsd) -> Result<LoginResponse, LoginError> {
    if value.get("login").to_string_value() != "true" {
        return Err(refusal(&value));
    }
    let sim_ip = value
        .get("sim_ip")
        .to_string_value()
        .trim()
        .parse()
        .map_err(|_| LoginError::Malformed("sim_ip"))?;
    let sim_port = u16::try_from(int_member(&value, "sim_port")?)
        .map_err(|_| LoginError::Malformed("sim_port"))?;
    let seed_capability = value.get("seed_capability").to_string_value();
    if seed_capability.is_empty() {
        return Err(LoginError::Malformed("seed_capability"));
    }
    // A missing region size is a 256 m region, as before variable regions.
    let size = |key: &'static str| match int_member(&value, key) {
        Ok(size) if size > 0 => size,
        _ => 256,
    };
    let look_at = parse_ll_vector(&value.get("look_at").to_string_value()).unwrap_or([0.0; 3]);
    Ok(LoginResponse {
        agent_id: uuid_member(&value, "agent_id")?,
        session_id: uuid_member(&value, "session_id")?,
        secure_session_id: uuid_member(&value, "secure_session_id")?,
        first_name: value
            .get("first_name")
            .to_string_value()
            .trim_matches('"')
            .to_owned(),
        last_name: value
            .get("last_name")
            .to_string_value()
            .trim_matches('"')
            .to_owned(),
        sim_ip,
        sim_port,
        circuit_code: int_member(&value, "circuit_code")?,
        region_x: int_member(&value, "region_x")?,
        region_y: int_member(&value, "region_y")?,
        region_size_x: size("region_size_x"),
        region_size_y: size("region_size_y"),
        seed_capability,
        look_at,
        message: value.get("message").to_string_value(),
        inventory_root: inventory_root(&value),
        raw: value,
    })
}

/// `LLFailedLoginResponse`: `reason`, `message` and `login` = `false`.
fn refusal(value: &Llsd) -> LoginError {
    if !value.has("login") {
        return LoginError::Malformed("login");
    }
    LoginError::Refused {
        reason: value.get("reason").to_string_value(),
        message: value.get("message").to_string_value(),
    }
}

/// A redirect stays on the scheme, host and port it came from.
fn same_origin(from: &str, to: &str) -> bool {
    match (reqwest::Url::parse(from), reqwest::Url::parse(to)) {
        (Ok(from), Ok(to)) => {
            from.scheme() == to.scheme()
                && from.host_str() == to.host_str()
                && from.port_or_known_default() == to.port_or_known_default()
        }
        _ => false,
    }
}

/// POST `login_to_simulator`. An `indeterminate` reply with `next_url` is
/// followed at most five times, and only when the next URL is the same host
/// and port. Any other redirect stops the login.
pub async fn login(
    http: &reqwest::Client,
    request: &LoginRequest,
) -> Result<LoginResponse, LoginError> {
    let body = xmlrpc::build_call("login_to_simulator", &build_params(request)?);
    let mut uri = request.login_uri.clone();
    for attempt in 0..=REDIRECT_LIMIT {
        let response = http
            .post(&uri)
            .header(reqwest::header::CONTENT_TYPE, "text/xml")
            .body(body.clone())
            .send()
            .await
            .map_err(|error| LoginError::Http(error.without_url().to_string()))?;
        let status = response.status();
        let response_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let bytes = read_limited(response, MAX_LOGIN_BODY)
            .await
            .map_err(|error| match error {
                BodyError::Transport => LoginError::Http("login reply interrupted".into()),
                BodyError::TooLarge(got) => {
                    ferroan_diag::refuse(
                        BOT_LOGIN_BODY,
                        Kind::Hard,
                        MAX_LOGIN_BODY as u64,
                        got as u64,
                        ROUTE,
                    );
                    LoginError::TooLarge {
                        got,
                        limit: MAX_LOGIN_BODY,
                    }
                }
            })?;
        // The live harness trace; `passwd` is redacted before a capture is kept.
        crate::trace::note_exchange(crate::trace::Exchange {
            method: "POST",
            url: &uri,
            request_type: Some("text/xml"),
            accept: None,
            request_body: body.as_bytes(),
            status: status.as_u16(),
            response_type: response_type.as_deref(),
            response_body: &bytes,
        });
        if !status.is_success() {
            return Err(LoginError::Status(status.as_u16()));
        }
        let value = xmlrpc::parse_response(&bytes)?;
        if value.get("login").to_string_value() != "indeterminate" {
            return parse_success(value);
        }
        let next = value.get("next_url").to_string_value();
        if next.is_empty() || !same_origin(&uri, &next) {
            return Err(LoginError::Refused {
                reason: "indeterminate".into(),
                message: value.get("message").to_string_value(),
            });
        }
        if attempt == REDIRECT_LIMIT {
            break;
        }
        uri = next;
    }
    ferroan_diag::refuse(
        BOT_LOGIN_REDIRECTS,
        Kind::Hard,
        REDIRECT_LIMIT as u64,
        (REDIRECT_LIMIT + 1) as u64,
        ROUTE,
    );
    Err(LoginError::TooManyRedirects)
}

#[cfg(test)]
#[path = "login_tests.rs"]
mod tests;
