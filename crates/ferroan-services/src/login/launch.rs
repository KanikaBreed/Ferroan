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
//   Source/OpenSim.Services.Connectors/Simulation/SimulationServiceConnector.cs
//     (72-75 AgentPath, 77-94 PackData, 96-107 ApplyCreateAgentResponse,
//     109-175 CreateAgent, 300-443 QueryAccess)
//   Source/OpenSim.Framework/AgentCircuitData.cs (131-150 the Viewer getter,
//     183-259 PackAgentCircuitData)
//   Source/OpenSim.Framework/EntityTransferContext.cs (34-39 the constructor,
//     63-70 ReadAnswer, 72-80 Pack)
//   Source/OpenSim.Framework/AvatarAppearance.cs (201-227 the default
//     constructor, 238-295 the copy constructor, 568-580 GetAttachments,
//     582-605 AppendAttachment, 634-688 SetAttachment, 781-869 Pack)
//   Source/OpenSim.Framework/AvatarWearable.cs (68, 119-132 Pack, 151-165 Add)
//   Source/OpenSim.Framework/AvatarAttachment.cs (58-66 Pack)
//   Source/OpenSim.Framework/CapsUtil.cs (53-57 GetRandomCapsObjectPath)
//   Source/OpenSim.Framework/VersionInfo.cs (76-79)
//   Source/OpenSim.Framework/WebUtil.cs (511-520 the two posts, 584-696
//     ServiceOSDRequest, 706-743 CanonicalizeResults, 869-877
//     ErrorResponseMap)
//   Source/OpenSim.Services.LLLoginService/LLLoginService.cs (1061-1094
//     MakeAgent, 1096-1151 SetServiceURLs, 1153-1162 LaunchAgentDirectly)
//   Source/OpenSim.Services.Interfaces/IAvatarService.cs (274-460
//     ToAvatarAppearance; read, not copied — the avatar service's own port of
//     it is crates/ferroan-services/src/avatar)
//   OpenMetaverse.StructuredData/JSON/OSDJson.cs @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//     (SerializeJsonToBytes' member order, default-scalar omission and
//     appendJsonString, through the byte-compared port the region's
//     simulation client carries)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The launch client: `MakeAgent`'s circuit, `SetServiceURLs`' write-back and
//! the `SimulationServiceConnector` wire the login's `LaunchAgentDirectly`
//! speaks to a region's `ServerURI` — to a C# region and to the Ferroan region
//! alike (P1.13d, Q36d).
//!
//! `LLLoginService.cs` at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`:
//! `MakeAgent` (1061–1094) fills the circuit the pin's `AgentCircuitData`
//! carries and calls `SetServiceURLs` (1096–1151), which merges the stored
//! service URLs with the `SRV_` config keys and the gatekeeper URI, writes the
//! account back when any URL is new (1147–1148), and leaves the merged pairs
//! on the circuit; `LaunchAgentDirectly` (1153–1162) then creates a fresh
//! `EntityTransferContext`, asks the region `QueryAccess` (300–443) and, when
//! the question succeeds, posts `CreateAgent` (109–175) at the negotiated
//! context. The relaunch loop that walks the grid's fallback regions and the
//! failure path that answers `LLFailedLoginResponse("key", reason, "false")`
//! live in [`super::native`], which holds the stores; this module is the wire
//! and the circuit.
//!
//! The wire is `SimulationServiceConnector.cs`'s. `QueryAccess` sends one
//! `QUERYACCESS` request to `ServerURI + "agent/" + agentID + "/" +
//! regionID + "/"` (312, `AgentPath()` at 72–75 — the concatenation is
//! direct and the grid store's `serverURI` carries the trailing slash, the
//! convention the god-kill sender already answers) with the
//! version-negotiation keys, the transfer context and the feature list
//! (314–335), and reads the answer's `carried_riders` capability (355), its
//! `success` and `reason` (360–361), the negotiated versions (364–381), the
//! destination's `features` (414–425) and the wearable count they negotiate
//! (427–433). `CreateAgent` posts the packed circuit to
//! `ServerURI + "agent/" + agentID + "/"` (122) compressed first (132); the
//! uncompressed retry runs for every answer whose top `success` reads false
//! — the bare `false` text and the error map alike (143–158) — and the
//! member read of either post answers the attempt (137–140, 152–158). Both
//! go through `WebUtil.ServiceOSDRequest` (584–696), whose
//! `CanonicalizeResults` (706–743) guesses the reply's shape and whose
//! `ErrorResponseMap` (869–877) carries a capital `Success` and no
//! lowercase `success` member. The pin's `OSDMap` indexer answers a missing
//! member with a lenient `Unknown` OSD — its `AsString` the empty text, its
//! `AsBoolean` false, its `AsReal` 0; no read throws, and the flow oracle's
//! bare-`false` recording confirms it — so a transport failure runs the same
//! lenient reads as any answer: the question's failure test answers the
//! error map's `Message` at 403 and the create retries and reaches the
//! `Message` read at 165, whose runtime transport text [D74]'s fixed text
//! stands in for. The coercion grammar the reads answer on is recorded
//! beside them: `fixtures/login/osd-numbers.json`'s `member_reads` rows
//! measure the package's `AsBoolean`, `AsString` and `AsReal` over the
//! JSON member forms the launch's answers carry — the content arm the
//! one-member containers answer true on included — and the table tests
//! below read every arm from the recording.
//!
//! [D74]: ../../../../docs/DECISIONS.md
//!
//! Three things are Ferroan's own and join [D249](../../../../docs/DECISIONS.md):
//!
//! - both replies are bounded at [`LAUNCH_REPLY_CAP`], 64 KiB, reported under
//!   `login.launch-reply-bytes`. The pin parses either reply at any size
//!   (`StreamReader.ReadToEnd` at 659 with no cap of its own), so a refusal
//!   is an observable departure and the row names it: the refusal answers the
//!   transport reason below, the shape every read failure takes.
//! - the relaunch loop's attempt count is bounded at [`LAUNCH_ATTEMPTS`],
//!   reported under `login.launch-attempts`. The pin walks the grid database's
//!   fallback list uncapped (`GridService.cs` 819–843) and each attempt can
//!   block the full timeout; [`super::native`] stops the loop and reports.
//! - both endpoints' transport reason is [`TRANSPORT_REASON`], the fixed
//!   text [D74] keeps in viewer-facing refusals, where the pin answers its
//!   error map's `Message` (403, 165) — the runtime text of the exception
//!   that failed the send. The departure is recorded in `docs/found/Q36d.md`.
//!
//! The request keeps the pin's fixed 30 s timeout on all three sends
//! ([`LAUNCH_TIMEOUT`]: the compressed post at 132, the uncompressed retry at
//! 144 and the `QUERYACCESS` at 340), and on timeout, error or refusal the
//! client stops waiting with nothing left running: reqwest's per-request
//! deadline covers the body read the way [`super::god_kill`]'s does, and the
//! reply is read bounded while it streams.
//!
//! The packed JSON is the pin's `OSDParser.SerializeJsonToBytes`: members in
//! the map's insertion order, default scalars left out of maps (an empty
//! string, `false`, `0`, `0.0` and a nil UUID) and array elements kept,
//! strings escaped by `appendJsonString`. The float members are the pin's
//! widened doubles: C# widens every `float` member at the `OSD.FromReal`
//! call site, so the writer spells `0.8f` as `0.800000011920929`, and the
//! recording carries that form (`fixtures/login/flow/launch.json`'s version
//! members). The one exception is `my_version`: 319's `String.Format`
//! formats the float itself, so its text is the f32's own shortest
//! spelling, `SIMULATION/0.3`. A float outside the launch's range (versions
//! 0.3–0.8, heights 0.1–32, hover Z zero) is reachable — the version members
//! arrive with the region's `QueryAccess` answer, so an answer carrying
//! `1e39` narrows to `f32::INFINITY` — and there the writer's rule is not
//! Rust's `Display` either: it answers the upper-case `E` form, a `.0` on a
//! bare integer, and the specials as `Infinity.0` and `NaN.0`, all of it
//! carried by `dotnet_json_real_string` and recorded by the `json_writer`
//! rows of `fixtures/login/osd-numbers.json`. The launch's two vector
//! members ride a third rule: 316's `position` and `AgentCircuitData` 214's
//! `start_pos` are `Vector3.ToString()` compounds, and each component is
//! the raw `float.ToString()` under the pin's culture — fixed notation
//! through exponent 8, the upper-case `E` form with a two-digit exponent
//! past it and below -4, `NaN` the word and the culture's own infinite
//! symbols — carried by `dotnet_float_to_string` and recorded by the
//! `float_to_string` rows. The uri branch's decimal texts (699's regex,
//! 811–813's parse) reach the past-band exponents from the viewer, and the
//! recording's `launch-uri-position-wire` case carries the pin's own
//! spelling of one.
//!
//! The circuit's appearance is the pin's `AvatarAppearance.Pack` (781–869)
//! over what the avatar service fetched. The fetch path's appearance never
//! carries a texture entry of its own, a baked cache or a hover Z —
//! `ToAvatarAppearance` (274–460) starts from `new AvatarAppearance()`
//! (201–227), whose default texture entry is
//! `AppearanceManager.DEFAULT_AVATAR_TEXTURE` — so the pack synthesizes that
//! entry and its `te8`/`textures` forms, leaves `bakedcache`/`bc8` (845–853)
//! out and sends `aphz` as the default `0` the omission rule drops. The
//! `m_texture == null` early return (789–790) is unreachable on the login's
//! path for the same reason. The pin's copy constructor in `MakeAgent` (1071,
//! 273–282) round-trips the texture through its bakes bytes; those bytes are
//! a fixed point of that round trip, so Ferroan packs the entry's own
//! encoding.
//!
//! Two orderings are Ferroan's own normalizations, both recorded in
//! `docs/found/Q36d.md`: the attachments pack in ascending point order, where
//! the pin enumerates its attachment dictionary in first-seen row order
//! (568–580 over the order `ToAvatarAppearance` appended at 406–411), and the
//! stored URLs pack in the order the account column already reads, which the
//! pin's dictionary reproduces for the same rows.
//!
//! [`crates/ferroan-region/src/simulation_client.rs`] holds the same wire for
//! the region's own neighbour calls and does not share code with it:
//! `ferroan-region` depends on `ferroan-services`, so the login service
//! cannot name it, and the region's takes circuits, homes and contexts the
//! login service has no use for.

use std::borrow::Cow;
use std::time::Duration;

use ferroan_diag::{self, Kind};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::native::{AccountRow, RegionRow};
use super::response::Vector3;
use crate::avatar::{AppearanceItem, AvatarAppearance};

/// `WebUtil.GetNewGlobalHttpClient(timeout)`'s per-request deadline on the
/// three launch sends (`SimulationServiceConnector.cs` 132, 144, 340): the
/// pin's fixed 30 s on every one of them.
pub const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);

/// `docs/LIMITS.md`'s `login.launch-reply-bytes`: 64 KiB, the cap on either launch
/// reply's body. The pin parses it at any size.
pub const LAUNCH_REPLY_CAP: usize = 64 * 1024;

/// `docs/LIMITS.md`'s `login.launch-attempts`: the relaunch loop's bound, eight
/// `LaunchAgentDirectly` attempts in total — the primary plus up to seven
/// relaunches. The pin walks the fallback list uncapped.
pub const LAUNCH_ATTEMPTS: usize = 8;

/// `VersionInfo.SimulationServiceVersionSupportedMin` /
/// `SimulationServiceVersionAcceptedMin` (`VersionInfo.cs` 76, 78): the
/// legacy `my_version` text and the two "min" keys every `QueryAccess`
/// request carries (319–323).
const VERSION_MIN: f32 = 0.3;
/// `VersionInfo.SimulationServiceVersionSupportedMax` /
/// `SimulationServiceVersionAcceptedMax` (`VersionInfo.cs` 77, 79): the two
/// "max" keys, and the versions a fresh [`LaunchContext`] starts at — the
/// `EntityTransferContext` constructor (34–39) reads both maxima.
const VERSION_MAX: f32 = 0.8;

/// `AvatarWearable.LEGACY_VERSION_MAX_WEARABLES` (68) and
/// `AvatarAppearance.MAXWEARABLE_LEGACY` (61): the wearable count at an
/// outbound below 0.6, the legacy pack cap (809) and the count the access
/// answer's wearable negotiation answers below 0.5 (428–429).
const LEGACY_WEARABLES: usize = 15;
/// `AvatarAppearance.MAXWEARABLE_PV7` (60): the wearable count at an
/// outbound of 0.6 to 0.8 (806–807) and the split point of the 0.8 `wrbls8`
/// tail (811–819).
const PV7_WEARABLES: usize = 16;
/// `AvatarAppearance.TEXTURE_COUNT_PV7` (58): the texture UUIDs the
/// uncompressed-form pack sends, one per face (839–842).
const TEXTURES_PV7: usize = 29;

/// `AppearanceManager.DEFAULT_AVATAR_TEXTURE`, RFC byte order: the face id
/// `SetDefaultTexture` seeds the fetched appearance's texture entry with
/// (`AvatarAppearance.cs` 366–369). The same constant the client and scene
/// crates carry beside their own ports of `TextureEntry`; the login service
/// cannot name theirs, so it carries its own copy.
const DEFAULT_AVATAR_TEXTURE: Uuid = Uuid::from_bytes([
    0xc2, 0x28, 0xd1, 0xcf, 0x4b, 0x5d, 0x4b, 0xa8, 0x84, 0xf4, 0x89, 0x9a, 0x07, 0x96, 0xaa, 0x97,
]);

/// Ferroan's fixed reason for a failed send — a transport failure, a timeout,
/// a non-2xx status or a reply past the bound — on either endpoint. The pin
/// never runs its `catch` blocks on a wire answer: its `OSDMap` indexer hands
/// a missing member a lenient `Unknown` OSD whose reads answer the empty text,
/// `false` or `0` instead of throwing, so the question's transport text is
/// the error map's `Message` read at 405 and the create's is the `Message`
/// read at 165 — both runtime texts of the exception that failed the send,
/// the kind [D74] keeps out of a viewer-facing refusal. Ferroan answers the
/// same fixed transport text the god-kill sender scrubs to, and
/// `docs/found/Q36d.md` records the departure.
///
/// [D74]: ../../../../docs/DECISIONS.md
pub const TRANSPORT_REASON: &str = "Service request failed: connection failed";

/// The launch region as the wire names it: the `ServerURI` the posts are
/// concatenated onto verbatim and the ids the paths and the `PackData` block
/// (77–94) carry. [`RegionRow`] is the same row the destination decision
/// answers and the god-kill send posts to verbatim.
pub type LaunchRegion = RegionRow;

// ---------------------------------------------------------------------------
// the seam
// ---------------------------------------------------------------------------

/// The two HTTP methods the connector uses: `POST` for both `CreateAgent`
/// sends (`WebUtil.PostToServiceCompressed` / `PostToService`, 511–520) and
/// the custom `QUERYACCESS` for the access question (340).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMethod {
    /// The `POST` both `CreateAgent` sends carry.
    Post,
    /// The `QUERYACCESS` the access question carries.
    QueryAccess,
}

impl LaunchMethod {
    /// The method token the request line carries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Post => "POST",
            Self::QueryAccess => "QUERYACCESS",
        }
    }
}

/// One answer the seam returned: the reply body, read whole and bounded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchReply {
    /// The body the region answered. The pin reads it with
    /// `StreamReader.ReadToEnd` (659), which drops one UTF-8 byte-order mark;
    /// [`canonicalize`] does the same.
    pub body: Vec<u8>,
}

/// Why a send could not answer. The pin's `ServiceOSDRequest` catches every
/// one of them into its `ErrorResponseMap` (666–695, 869–877), which carries
/// a capital `Success` and a `Message` but never the lowercase `success` the
/// connector reads — so the lenient read of `result["success"]` answers
/// false for all the variants: the question's failure test takes the error
/// map's `Message` (403), and the create falls through to its uncompressed
/// retry and, when that fails too, the same `Message` read (165). The
/// variant names what happened for the log and the reports, and the reason
/// both answer is [`TRANSPORT_REASON`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LaunchError {
    /// The send timed out at [`LAUNCH_TIMEOUT`], or the transport or the
    /// reply read failed, or the status was outside 2xx (652's
    /// `EnsureSuccessStatusCode` at 666–670).
    #[error("the launch send could not be completed")]
    Transport,
    /// The reply was past [`LAUNCH_REPLY_CAP`], reported under
    /// `login.launch-reply-bytes`.
    #[error("the launch reply is past the bound")]
    ReplyLimit,
    /// The request could not be built or compressed: an internal failure
    /// nothing outside caused, and none of the pin's paths reaches.
    #[error("the launch request could not be built")]
    Unavailable,
}

/// The transport [`query_access`] and [`create_agent`] go through.
///
/// The service holds this rather than a `reqwest::Client` so that a test can
/// record the sends the launch makes instead of making them, the way
/// [`super::god_kill::GodKillSender`] carries the god-kill: the row's launch
/// wire is one of the behaviours the flow oracle compares against the pin's
/// own connector, and the region's `ServerURI` comes from a database row, so
/// the send cannot be pointed at anything real from a unit test. [`send`]
/// stays the only production implementation and the blanket impl below is
/// the only other; [`settle`] is the bound check a recording implementation
/// answers programmed replies through.
pub trait LaunchSender: Send + Sync {
    /// One send of `body` to `url`: `gzip` compresses it under the pin's
    /// `X-Content-Encoding: gzip` header (618–628) and `keepalive` carries
    /// the pin's keep-alive pair (640–645) instead of `Connection: close`
    /// (647). The deadline is [`LAUNCH_TIMEOUT`] on every send, the pin's
    /// fixed 30 s (601).
    fn send<'a>(
        &'a self,
        method: LaunchMethod,
        url: &'a str,
        body: &'a [u8],
        gzip: bool,
        keepalive: bool,
    ) -> super::service::LoginFuture<'a, Result<LaunchReply, LaunchError>>;
}

impl LaunchSender for reqwest::Client {
    fn send<'a>(
        &'a self,
        method: LaunchMethod,
        url: &'a str,
        body: &'a [u8],
        gzip: bool,
        keepalive: bool,
    ) -> super::service::LoginFuture<'a, Result<LaunchReply, LaunchError>> {
        Box::pin(send(self, method, url, body, gzip, keepalive))
    }
}

/// The production send: the pin's request shape (601–651) over reqwest, with
/// the reply bounded at [`LAUNCH_REPLY_CAP`] while it streams and the status
/// checked before the body is read, the way `EnsureSuccessStatusCode` (652)
/// does. A timeout ends the request with nothing left running.
pub async fn send(
    http: &reqwest::Client,
    method: LaunchMethod,
    url: &str,
    body: &[u8],
    gzip: bool,
    keepalive: bool,
) -> Result<LaunchReply, LaunchError> {
    let request_method = match method {
        LaunchMethod::Post => reqwest::Method::POST,
        LaunchMethod::QueryAccess => {
            reqwest::Method::from_bytes(b"QUERYACCESS").map_err(|_| LaunchError::Unavailable)?
        }
    };
    let bytes = if gzip { compress(body)? } else { body.to_vec() };
    let mut request = http
        .request(request_method, url)
        .timeout(LAUNCH_TIMEOUT)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(bytes);
    if gzip {
        // 627: "can't set Content-Encoding because old OpenSims fail if they
        // get an unrecognized Content-Encoding" — the pin's own comment.
        request = request.header("X-Content-Encoding", "gzip");
    }
    request = if keepalive {
        request
            .header("Keep-Alive", "timeout=30, max=10")
            .header(reqwest::header::CONNECTION, "Keep-Alive")
    } else {
        request.header(reqwest::header::CONNECTION, "close")
    };
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            // 666–675: the pin scrubs no URL — its `[WEB UTIL]` line fires
            // only from the generic catch (670–673), on the send's timeout
            // `TaskCanceledException`, the one failure this branch mirrors
            // there, URL-free like .NET's messages; .NET's exception text
            // does not embed the request's and reqwest's `Display` does,
            // which `without_url()` keeps this text free of. The pin's
            // failure log is the `[LOGHTTP]` line at 694, which carries the
            // URL. The error map the pin answers carries no lowercase
            // `success` member, so the caller's lenient read answers false
            // and the failure path answers the error map's `Message`.
            tracing::debug!(
                "[WEB UTIL]: Exception making request: {}",
                error.without_url()
            );
            return Err(LaunchError::Transport);
        }
    };
    if !response.status().is_success() {
        // 652's EnsureSuccessStatusCode throwing into 666–670. The pin logs
        // no Exception line on that path — its failure log is the
        // `[LOGHTTP]` line at 694, which carries the URL — so this line,
        // the URL beside the status, is the port's own diagnostic after
        // that line.
        tracing::debug!(
            "[WEB UTIL]: Exception making request: launch send to {url} answered status {}",
            response.status().as_u16()
        );
        return Err(LaunchError::Transport);
    }
    let mut bytes = Vec::new();
    let mut response = response;
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(error) => {
                tracing::debug!(
                    "[WEB UTIL]: Exception making request: {}",
                    error.without_url()
                );
                return Err(LaunchError::Transport);
            }
        };
        let next = bytes.len().saturating_add(chunk.len());
        if next > LAUNCH_REPLY_CAP {
            refuse_reply_limit(next as u64);
            return Err(LaunchError::ReplyLimit);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(LaunchReply { body: bytes })
}

/// The cap check a recording [`LaunchSender`] answers programmed replies
/// through, so a test's reply is bounded and reported the way the streaming
/// read is.
pub fn settle(body: Vec<u8>) -> Result<LaunchReply, LaunchError> {
    if body.len() > LAUNCH_REPLY_CAP {
        refuse_reply_limit(body.len() as u64);
        return Err(LaunchError::ReplyLimit);
    }
    Ok(LaunchReply { body })
}

/// The relaunch loop's attempt budget: `docs/LIMITS.md`'s `login.launch-attempts`'
/// [`LAUNCH_ATTEMPTS`] `LaunchAgentDirectly` attempts in total — the primary
/// plus the relaunches — where the pin walks the grid's fallback list
/// uncapped (`LLLoginService.cs` 995–1012 over `GridService.cs` 819–843).
/// [`super::native`]'s relaunch loop spends one per attempt and stops on the
/// refusal, reporting the stop under the limit id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttemptBudget {
    attempts: usize,
}

impl AttemptBudget {
    /// A budget for one login: the primary attempt and up to seven relaunches.
    pub fn new() -> Self {
        Self::default()
    }

    /// Spend one attempt. `false` answers when the bound is already at
    /// [`LAUNCH_ATTEMPTS`], and the loop stops on it.
    pub fn spend(&mut self) -> bool {
        if self.attempts >= LAUNCH_ATTEMPTS {
            return false;
        }
        self.attempts += 1;
        true
    }

    /// The attempts spent so far, the bound the loop stopped at.
    pub fn made(&self) -> usize {
        self.attempts
    }

    /// The report the bound makes when the fallback list runs past it: the
    /// stop, at the configured bound, with the attempts the loop made.
    pub fn report_stop(&self) {
        ferroan_diag::refuse(
            ferroan_diag::LOGIN_LAUNCH_ATTEMPTS,
            Kind::Hard,
            LAUNCH_ATTEMPTS as u64,
            self.attempts as u64,
            "login launch",
        );
    }
}

fn refuse_reply_limit(observed: u64) {
    ferroan_diag::refuse(
        ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES,
        Kind::Hard,
        LAUNCH_REPLY_CAP as u64,
        observed,
        "login launch",
    );
}

/// `WebUtil.cs` 618–628: the gzip the compressed post carries under the
/// `X-Content-Encoding` header. The gzip stream's own bytes are not the
/// comparison — the wire tests gunzip both sides; the header and the
/// uncompressed body are.
fn compress(plain: &[u8]) -> Result<Vec<u8>, LaunchError> {
    use flate2::write::GzEncoder;
    use std::io::Write;
    let mut encoder = GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(plain)
        .map_err(|_| LaunchError::Unavailable)?;
    encoder.finish().map_err(|_| LaunchError::Unavailable)
}

// ---------------------------------------------------------------------------
// the canonical JSON writer
// ---------------------------------------------------------------------------

/// One LLSD value on its way to the pin's JSON serializer.
enum Osd {
    Bool(bool),
    Int(i64),
    Real(f32),
    Str(String),
    Uuid(Uuid),
    Bytes(Vec<u8>),
    Array(Vec<Osd>),
    Map(Vec<(String, Osd)>),
}

/// `OSDParser.SerializeJsonToBytes` over one map: the members in insertion
/// order with the default scalars left out, arrays kept element for element
/// (a map inside an array still drops its own defaults), and every string
/// through `appendJsonString`.
fn serialize(entries: Vec<(String, Osd)>) -> Vec<u8> {
    let kept = omit_entries(entries);
    let mut out = Vec::new();
    write_json(&mut out, &Osd::Map(kept));
    out
}

fn omit_entries(entries: Vec<(String, Osd)>) -> Vec<(String, Osd)> {
    entries
        .into_iter()
        .filter_map(|(key, value)| omit_value(value).map(|value| (key, value)))
        .collect()
}

/// The serializer's omission rule: `false`, `0`, `0.0`, `""` and a nil UUID
/// are left out of a map; every array element is kept.
fn omit_value(value: Osd) -> Option<Osd> {
    match value {
        Osd::Bool(flag) if !flag => None,
        Osd::Int(0) => None,
        Osd::Real(0.0) => None,
        Osd::Str(text) if text.is_empty() => None,
        Osd::Uuid(id) if id.is_nil() => None,
        Osd::Array(items) => Some(Osd::Array(items.into_iter().map(omit_element).collect())),
        Osd::Map(entries) => Some(Osd::Map(omit_entries(entries))),
        other => Some(other),
    }
}

fn omit_element(value: Osd) -> Osd {
    match value {
        Osd::Map(entries) => Osd::Map(omit_entries(entries)),
        Osd::Array(items) => Osd::Array(items.into_iter().map(omit_element).collect()),
        other => other,
    }
}

fn write_json(out: &mut Vec<u8>, value: &Osd) {
    match value {
        Osd::Bool(flag) => out.extend_from_slice(if *flag { b"true" } else { b"false" }),
        Osd::Int(number) => out.extend_from_slice(number.to_string().as_bytes()),
        // The pin's writer sees every float member widened to a double —
        // C# widens at the `OSD.FromReal` call site — and spells it with the
        // package's own number rule: fixed notation for decimal exponents -4
        // through 16, the upper-case `E` form past it, and a `.0` appended
        // to a text carrying neither. For the versions the negotiation
        // answers that rule is Rust's `Display` (`0.8f` answers
        // `0.800000011920929`, the form `fixtures/login/flow/launch.json`
        // carries); for an answer member outside the launch's range it is
        // not, and the writer follows the pin.
        Osd::Real(number) => {
            out.extend_from_slice(dotnet_json_real_string(f64::from(*number)).as_bytes())
        }
        Osd::Str(text) => write_json_string(out, text),
        Osd::Uuid(id) => write_json_string(out, &id.to_string()),
        Osd::Bytes(bytes) => {
            out.push(b'[');
            for (index, byte) in bytes.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(byte.to_string().as_bytes());
            }
            out.push(b']');
        }
        Osd::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_json(out, item);
            }
            out.push(b']');
        }
        Osd::Map(entries) => {
            out.push(b'{');
            for (index, (key, item)) in entries.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_json_string(out, key);
                out.push(b':');
                write_json(out, item);
            }
            out.push(b'}');
        }
    }
}

/// `OSDJson.appendJsonString`: quote and backslash escaped, the five control
/// escapes, printable ASCII as is, and every other UTF-16 unit as an
/// upper-case `\uXXXX`. The same rule the region's neighbour writer carries
/// byte-compared.
fn write_json_string(out: &mut Vec<u8>, text: &str) {
    out.push(b'"');
    for unit in text.encode_utf16() {
        match unit {
            0x0a => out.extend_from_slice(b"\\n"),
            0x0d => out.extend_from_slice(b"\\r"),
            0x09 => out.extend_from_slice(b"\\t"),
            0x22 => out.extend_from_slice(b"\\\""),
            0x5c => out.extend_from_slice(b"\\\\"),
            0x0c => out.extend_from_slice(b"\\f"),
            0x08 => out.extend_from_slice(b"\\b"),
            32..=126 => out.push(unit.to_le_bytes()[0]),
            _ => out.extend_from_slice(format!("\\u{unit:04X}").as_bytes()),
        }
    }
    out.push(b'"');
}

/// `Vector3.ToString()`: `<x, y, z>` with the components spelled by the raw
/// float rule ([`dotnet_float_to_string`]) and the separator the recording's
/// rows carry, negative zero kept.
fn format_vec3(position: Vector3) -> String {
    format!(
        "<{}, {}, {}>",
        format_component(position.x),
        format_component(position.y),
        format_component(position.z)
    )
}

/// One component of the compound: the raw `float.ToString()` the pin's
/// `Vector3.ToString()` writes, negative zero and the specials included.
fn format_component(value: f32) -> String {
    dotnet_float_to_string(value)
}

// ---------------------------------------------------------------------------
// the circuit and the appearance
// ---------------------------------------------------------------------------

/// `EntityTransferContext` (32–93): the versions the transfer runs at, the
/// wearable count the answer negotiates, and the carried-rider capability
/// the access answer sets. A fresh context starts at both maxima with the
/// count at `-1` (34–39), and `QueryAccess` clears the capability before the
/// send (307).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaunchContext {
    /// `InboundVersion`, the version the sender accepts answers at.
    pub inbound: f32,
    /// `OutboundVersion`, the version the sender packs at — the `0.8`
    /// threshold `AvatarAppearance.Pack` splits the wearable and texture
    /// forms on (801–809, 832).
    pub outbound: f32,
    /// `WearablesCount`, negotiated from the outbound version (427–433).
    pub wearables_count: i32,
    /// `CarriedRiders`, the destination's answer to the access question
    /// (52, 63–70). Never packed (72–80) and never read on the login's path;
    /// the answer carries it so a recording can fix it.
    pub carried_riders: bool,
}

impl LaunchContext {
    /// `new EntityTransferContext()` (34–39), with the capability cleared
    /// the way `QueryAccess` clears it at 307.
    pub fn fresh() -> Self {
        Self {
            inbound: VERSION_MAX,
            outbound: VERSION_MAX,
            wearables_count: -1,
            carried_riders: false,
        }
    }
}

/// `AvatarWearable.Pack`'s one worn item: the item id and its asset, in the
/// `Add` order the wearable keeps (151–165).
pub type Wearable = AppearanceItem;

/// One attachment the packed appearance carries: the point and the item,
/// the asset always nil on the fetch path (`ToAvatarAppearance` appends with
/// `UUID.Zero` at 411, and the omission rule leaves a nil asset out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attachment {
    /// `AvatarAttachment.AttachPoint`.
    pub point: i32,
    /// `AvatarAttachment.ItemID`.
    pub item: Uuid,
}

/// The appearance as the pack sends it: the pin's `AvatarAppearance` fields
/// `Pack` (781–869) reads. The fetch path fills every one of them from the
/// avatar service's rows or leaves it at the default `new AvatarAppearance()`
/// holds — no texture entry of its own, no baked cache, no hover Z.
#[derive(Clone, Debug, PartialEq)]
pub struct WireAppearance {
    /// `m_serial` (256, 284–285).
    pub serial: i32,
    /// `m_avatarHeight`, the `SetSize` Z the record carries, clamped to
    /// 0.1–32 the way the pin's `SetSize` clamps (293, 289).
    pub height: f32,
    /// `AvatarPreferencesHoverZ` (257) — always `0` on the fetch path, so
    /// the omission rule leaves `aphz` out (787).
    pub aphz: f32,
    /// `m_wearables`: one list per slot, in slot order, each list in the
    /// `AvatarWearable` order `Add` keeps (259–268).
    pub wearables: Vec<Vec<Wearable>>,
    /// `m_visualparams` (284–286).
    pub visual_params: Vec<u8>,
    /// The attachments in the pack's order: the points ascending, the items
    /// of each point in the order they were read. The pin enumerates its
    /// attachment dictionary in first-seen row order (568–580); the
    /// normalization is recorded in `docs/found/Q36d.md`.
    pub attachments: Vec<Attachment>,
}

impl WireAppearance {
    /// The stored appearance the avatar service answered, projected onto the
    /// pack: the rows' serial, height, wearables, visual parameters and
    /// attachments, and the synthesized defaults the fetch path never fills
    /// — the default texture entry, no baked cache and the hover Z zero.
    pub fn from_stored(stored: &AvatarAppearance) -> Self {
        Self {
            serial: stored.serial,
            height: stored.height,
            aphz: 0.0,
            wearables: stored
                .wearables
                .iter()
                .map(|layers| layers.items().to_vec())
                .collect(),
            visual_params: stored.visual_params.clone(),
            attachments: stored
                .attachments
                .iter()
                .flat_map(|(point, items)| {
                    items.iter().map(move |item| Attachment {
                        point: *point,
                        item: item.item,
                    })
                })
                .collect(),
        }
    }

    /// The `te8` of the default texture entry: `GetBakesBytes` of
    /// `new TextureEntry(DEFAULT_AVATAR_TEXTURE)`, the entry the pin's copy
    /// constructor round-trips through the same bytes (276–277), whose
    /// encoding is a fixed point of that round trip.
    fn default_te8() -> Vec<u8> {
        ferroan_types::TextureEntry::new(DEFAULT_AVATAR_TEXTURE).to_bakes_bytes()
    }
}

impl Default for WireAppearance {
    /// `new AvatarAppearance()` (201–227) projected onto the pack: the
    /// default wearables, the default visual parameters, the height the
    /// constructor's `SetSize` leaves at 1.9, and no attachments. The avatar
    /// service's own default is the same record, so the two spellings of
    /// "no appearance" agree on the wire.
    fn default() -> Self {
        WireAppearance::from_stored(&AvatarAppearance::default())
    }
}

/// `AgentCircuitData`, the fields `MakeAgent` (1061–1094) fills and
/// `PackAgentCircuitData` (183–259) sends. The fields the login never sets
/// keep the struct's defaults: `BaseFolder` and `InventoryFolder` nil (57,
/// 89 — the omission rule leaves both out), `startfar` `-1.0` (171 — so
/// `far` is left out), `ServiceSessionID` empty until the region's answer
/// rotates it (116, 96–107), and `teleportFlags` unused on the direct
/// launch — the flags travel in the `PackData` block instead (93).
#[derive(Clone, Debug, PartialEq)]
pub struct AgentCircuit {
    /// `AgentID` (1067): the account's principal.
    pub agent_id: Uuid,
    /// `Appearance` (1070–1073): the fetched avatar's copy, or a fresh
    /// default when the service answered none.
    pub appearance: WireAppearance,
    /// `CapsPath` (1076): `CapsUtil.GetRandomCapsObjectPath()` (53–57) — a
    /// random UUID's text, fresh per login.
    pub caps_path: String,
    /// `child` (1077): always false here, the first login agent is root.
    pub child: bool,
    /// `ChildrenCapSeeds` (1078): an empty dictionary, so the pack leaves
    /// `children_seeds` out (192–204).
    pub children_seeds: Vec<(u64, String)>,
    /// `circuitcode` (1079): `(uint)Random.Shared.Next()` (990) — a random
    /// `u32` under `2^31`, fresh per login.
    pub circuit_code: u32,
    /// `firstname` (1080).
    pub first_name: String,
    /// `lastname` (1082).
    pub last_name: String,
    /// `SecureSessionID` (1083).
    pub secure_session_id: Uuid,
    /// `SessionID` (1084).
    pub session_id: Uuid,
    /// `startpos` (1085): the destination decision's position.
    pub start_pos: Vector3,
    /// `IPAddress` (1086): the caller's address without its port.
    pub client_ip: String,
    /// `Viewer` (1087): the client version as reported. The property's
    /// getter (131–150) prefixes the channel when the text holds no space —
    /// the new-style version form (mantis 6851) — and the pack sends the
    /// getter's answer (216); this field holds what the setter stored.
    pub viewer: String,
    /// `Channel` (1088).
    pub channel: String,
    /// `Mac` (1089).
    pub mac: String,
    /// `Id0` (1090).
    pub id0: String,
    /// `ServiceSessionID`: empty until the region's `CreateAgent` answer
    /// rotates it (`ApplyCreateAgentResponse`, 96–107).
    pub service_session_id: String,
    /// `ServiceURLs` (`SetServiceURLs`, 1091, 1096–1151): the merged circuit
    /// URLs in the dictionary order the pack walks (233–255), old array form
    /// first and map form second.
    pub service_urls: Vec<(String, String)>,
}

impl AgentCircuit {
    /// `AgentCircuitData.Viewer`'s getter (138–149): the stored text when it
    /// holds a space, and `"{channel} {stored}"` when it holds none — the
    /// new-style version form. The pin's null arm (141–144) has no
    /// counterpart: the login's client version is never null.
    pub fn packed_viewer(&self) -> String {
        if self.viewer.contains(' ') {
            self.viewer.clone()
        } else {
            format!("{} {}", self.channel, self.viewer)
        }
    }
}

/// `MakeAgent` (1061–1094) with the circuit's identity fields: the account,
/// the fetched appearance (or none), the two session ids, the destination
/// decision's position and the request's viewer texts. `SetServiceURLs` runs
/// inside the pin's `MakeAgent` (1091); here the caller runs
/// [`set_service_urls`] first — the write-back at 1147–1148 has to precede
/// the launch sends either way — and hands the merged pairs in. The circuit
/// code is the pin's random draw, [`random_circuit_code`]; the caps path is
/// [`Uuid::new_v4`]'s text, standing in for `UUID.Random()` the way the
/// recording folds the session id at 367.
#[allow(clippy::too_many_arguments)]
pub fn make_agent(
    account: &AccountRow,
    avatar: Option<&WireAppearance>,
    session: Uuid,
    secure_session: Uuid,
    circuit_code: u32,
    position: Vector3,
    client_ip: &str,
    viewer: &str,
    channel: &str,
    mac: &str,
    id0: &str,
    service_urls: Vec<(String, String)>,
) -> AgentCircuit {
    AgentCircuit {
        agent_id: account.principal_id,
        // 1070–1073: the copy of the fetched avatar, or the fresh default.
        // The pin's copy constructor re-encodes the texture through its bakes
        // bytes (276–277); those bytes are a fixed point of that round trip,
        // so the synthesis in WireAppearance::from_stored stands in for it.
        appearance: avatar.cloned().unwrap_or_default(),
        // 1076: CapsUtil.GetRandomCapsObjectPath() (CapsUtil.cs 53–57).
        caps_path: Uuid::new_v4().to_string(),
        // 1077: the first login agent is root.
        child: false,
        // 1078: an empty dictionary; the pack leaves the key out (202–203).
        children_seeds: Vec::new(),
        circuit_code,
        first_name: account.first_name.clone(),
        last_name: account.last_name.clone(),
        secure_session_id: secure_session,
        session_id: session,
        start_pos: position,
        client_ip: client_ip.to_string(),
        viewer: viewer.to_string(),
        channel: channel.to_string(),
        mac: mac.to_string(),
        id0: id0.to_string(),
        // 116: empty until the region's answer rotates it (96–107).
        service_session_id: String::new(),
        // 1091: SetServiceURLs' merged circuit pairs.
        service_urls,
    }
}

/// `(uint)Random.Shared.Next()` (990): a random `u32` under `2^31`, the
/// range `Random.Shared.Next()`'s non-negative answer covers. The high bit
/// stays clear exactly as the pin's cast sees it.
pub fn random_circuit_code() -> u32 {
    let mut bytes = [0_u8; 4];
    // Uuid::new_v4 is the crate's random draw, the same source the session
    // id at 367 already uses; the mask keeps the pin's range.
    bytes.copy_from_slice(&Uuid::new_v4().as_bytes()[..4]);
    u32::from_le_bytes(bytes) & 0x7fff_ffff
}

/// `SetServiceURLs` (1096–1151)'s answer: the merged URLs on both sides and
/// the write-back's test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceUrls {
    /// The circuit's URLs (1098, 1103–1112, 1133): the stored ones with a
    /// trailing slash the loop adds to the circuit's copy only — the
    /// account's own values are never modified (1107–1110) — then the
    /// `SRV_` overrides in the config's key order, an existing key keeping
    /// its place and a new one appending (1131).
    pub circuit: Vec<(String, String)>,
    /// The account's URLs after the merge, for the `StoreUserAccount`
    /// write-back (1128–1132, 1138–1143): the `SRV_` values with their
    /// trailing slashes and the `GatekeeperURI` the config adds, in the
    /// dictionary's order — a replaced key keeps its place, a new one
    /// appends.
    pub account: Vec<(String, String)>,
    /// `newUrls` (1119, 1131, 1142, 1147): whether the account changed,
    /// which is the write-back's test.
    pub write_back: bool,
}

/// `SetServiceURLs` (1096–1151): the stored service URLs with a trailing
/// slash on the circuit's copy, the `SRV_` config keys overriding them, the
/// `GatekeeperURI` add, and the write-back's test. `stored` is the account's
/// `ServiceURLs` column as the row store reads it — the pin's null answer
/// (1099–1100) returns before the `SRV_` branch, leaving the circuit empty
/// and nothing written back. `login_keys` is the `[LoginService]` section's
/// keys in the order the pin's `GetKeys()` enumerates them (1115); Ferroan
/// reads them once at startup because the loaded config is immutable after
/// it and no console command writes the section, so the snapshot and the
/// pin's per-login read answer the same keys in the same order.
///
/// The pin's old-style loop skips a null value (1105); the account's stored
/// URLs are text pairs and never null here, so every pair is copied. The
/// `SRV_` branch runs only when the section holds any key at all (1117),
/// which a real config always does — the two required keys are in it.
pub fn set_service_urls(
    stored: Option<&[(String, String)]>,
    login_keys: &[(String, String)],
    gatekeeper_url: &str,
) -> ServiceUrls {
    let Some(stored) = stored else {
        // 1098–1100: a fresh empty circuit and an untouched account.
        return ServiceUrls {
            circuit: Vec::new(),
            account: Vec::new(),
            write_back: false,
        };
    };

    let mut circuit: Vec<(String, String)> = Vec::new();
    // 1103–1112: the stored keys, each value with a trailing slash in the
    // circuit's copy only.
    for (key, value) in stored {
        let mut url = value.clone();
        if !url.ends_with('/') {
            url.push('/');
        }
        put(&mut circuit, key, url);
    }

    let mut account = stored.to_vec();
    let mut write_back = false;

    if !login_keys.is_empty() {
        // 1120–1136: the SRV_ keys override the previous, in the section's
        // key order.
        for (key, value) in login_keys.iter().filter(|(key, _)| key.starts_with("SRV_")) {
            // 1123: Replace takes every occurrence, as the pin's does.
            let name = key.replace("SRV_", "");
            let mut url = value.to_string();
            if !url.ends_with('/') {
                url.push('/');
            }
            // 1128–1132: the account changes only when the key is new or its
            // stored text differs from the override — the comparison is
            // against the raw stored value, not the slashed one.
            match account.iter_mut().find(|(held, _)| *held == name) {
                Some((_, held)) if *held == url => {}
                Some((_, held)) => {
                    *held = url.clone();
                    write_back = true;
                }
                None => {
                    account.push((name.clone(), url.clone()));
                    write_back = true;
                }
            }
            // 1133: the circuit takes the override, in place or appended.
            put(&mut circuit, &name, url);
        }

        // 1138–1143: the gatekeeper URI, account-side only, with no slash
        // added.
        if !account.iter().any(|(held, _)| held == "GatekeeperURI") && !gatekeeper_url.is_empty() {
            account.push(("GatekeeperURI".to_string(), gatekeeper_url.to_string()));
            write_back = true;
        }
    }

    ServiceUrls {
        circuit,
        account,
        write_back,
    }
}

/// The dictionary's indexer set (1107, 1131): an existing key keeps its
/// place and takes the new value, a new key appends.
fn put(urls: &mut Vec<(String, String)>, key: &str, value: String) {
    match urls.iter_mut().find(|(held, _)| held == key) {
        Some((_, held)) => *held = value,
        None => urls.push((key.to_string(), value)),
    }
}

// ---------------------------------------------------------------------------
// the packs
// ---------------------------------------------------------------------------

/// What the caller asks `QueryAccess` (300–345): the agent, the home URI the
/// `agent_home_uri` member may carry, the teleport flag, the position and
/// the features. The login's caller passes an empty feature list and a null
/// home URI (1157–1158). The context is not a field: the pin's `ctx` is a
/// class reference the question both packs (326) and mutates (366–433), and
/// [`query_access`] takes it beside this struct so the pack reads it and the
/// write-back mutates it in order.
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchQuery<'a> {
    /// `agentID` (312's path).
    pub agent_id: Uuid,
    /// `agentHomeURI` (334–335): added only when non-null.
    pub agent_home_uri: Option<&'a str>,
    /// `viaTeleport` (315).
    pub via_teleport: bool,
    /// `position` (316).
    pub position: Vector3,
    /// `featuresAvailable` (328–332).
    pub features: &'a [Uuid],
}

/// The `QueryAccess` request body (314–335), in the map's insertion order.
fn pack_query(query: &LaunchQuery, context: &LaunchContext) -> Vec<u8> {
    let mut entries = vec![
        ("viaTeleport".to_string(), Osd::Bool(query.via_teleport)),
        (
            "position".to_string(),
            Osd::Str(format_vec3(query.position)),
        ),
        (
            "my_version".to_string(),
            // 319: String.Format("SIMULATION/{0}", SupportedMin) — the
            // float's shortest spelling.
            Osd::Str(format!("SIMULATION/{VERSION_MIN}")),
        ),
        (
            "simulation_service_supported_min".to_string(),
            Osd::Real(VERSION_MIN),
        ),
        (
            "simulation_service_supported_max".to_string(),
            Osd::Real(VERSION_MAX),
        ),
        (
            "simulation_service_accepted_min".to_string(),
            Osd::Real(VERSION_MIN),
        ),
        (
            "simulation_service_accepted_max".to_string(),
            Osd::Real(VERSION_MAX),
        ),
        ("context".to_string(), pack_context(context)),
        (
            "features".to_string(),
            Osd::Array(
                query
                    .features
                    .iter()
                    .map(|id| Osd::Str(id.to_string()))
                    .collect(),
            ),
        ),
    ];
    if let Some(home) = query.agent_home_uri {
        entries.push(("agent_home_uri".to_string(), Osd::Str(home.to_string())));
    }
    serialize(entries)
}

/// `EntityTransferContext.Pack` (72–80): the three members, in order.
/// `CarriedRiders` is not packed — the capability travels in the answer, not
/// the request.
fn pack_context(context: &LaunchContext) -> Osd {
    Osd::Map(vec![
        ("InboundVersion".to_string(), Osd::Real(context.inbound)),
        ("OutboundVersion".to_string(), Osd::Real(context.outbound)),
        (
            "WearablesCount".to_string(),
            Osd::Int(i64::from(context.wearables_count)),
        ),
    ])
}

/// The `CreateAgent` body (126–130): `PackAgentCircuitData(ctx)`, then
/// `args["context"] = ctx.Pack()` (127–129 — the context the access answer
/// negotiated), then `PackData` (77–94) with the null source the direct
/// launch passes (1161) — so no `source_*` member (79–87) — and the
/// destination's coordinates, name, uuid and the flags as strings (89–93).
fn pack_create(
    destination: &LaunchRegion,
    circuit: &AgentCircuit,
    flags: u32,
    context: &LaunchContext,
) -> Vec<u8> {
    let mut entries = pack_circuit(circuit, context.outbound);
    entries.push(("context".to_string(), pack_context(context)));
    entries.extend([
        (
            "destination_x".to_string(),
            Osd::Str(destination.region_loc_x.to_string()),
        ),
        (
            "destination_y".to_string(),
            Osd::Str(destination.region_loc_y.to_string()),
        ),
        (
            "destination_name".to_string(),
            Osd::Str(destination.region_name.clone()),
        ),
        (
            "destination_uuid".to_string(),
            Osd::Str(destination.region_id.to_string()),
        ),
        ("teleport_flags".to_string(), Osd::Str(flags.to_string())),
    ]);
    serialize(entries)
}

/// `PackAgentCircuitData` (183–259), in the map's order. The three guards
/// the pin carries — `ChildrenCapSeeds` non-null with entries (192–204),
/// `Appearance` non-null (223–229), `ServiceURLs` non-null with entries
/// (233–255) — the login's path answers with the defaults `MakeAgent` (1078)
/// and the always-set appearance (1070–1073) leave, so the guards reduce to
/// the conditions written here.
fn pack_circuit(circuit: &AgentCircuit, outbound: f32) -> Vec<(String, Osd)> {
    let mut entries = vec![
        ("agent_id".to_string(), Osd::Uuid(circuit.agent_id)),
        // 188: BaseFolder, nil from the struct's default, left out.
        ("base_folder".to_string(), Osd::Uuid(Uuid::nil())),
        ("caps_path".to_string(), Osd::Str(circuit.caps_path.clone())),
    ];
    // 192–204: the seeds, and the key only when the dictionary holds any.
    if !circuit.children_seeds.is_empty() {
        entries.push((
            "children_seeds".to_string(),
            Osd::Array(
                circuit
                    .children_seeds
                    .iter()
                    .map(|(handle, seed)| {
                        Osd::Map(vec![
                            ("handle".to_string(), Osd::Str(handle.to_string())),
                            ("seed".to_string(), Osd::Str(seed.clone())),
                        ])
                    })
                    .collect(),
            ),
        ));
    }
    entries.extend([
        ("child".to_string(), Osd::Bool(circuit.child)),
        // 206: FromString(circuitcode.ToString()) — the decimal text.
        (
            "circuit_code".to_string(),
            Osd::Str(circuit.circuit_code.to_string()),
        ),
        (
            "first_name".to_string(),
            Osd::Str(circuit.first_name.clone()),
        ),
        ("last_name".to_string(), Osd::Str(circuit.last_name.clone())),
        // 209: InventoryFolder, nil from the struct's default, left out.
        ("inventory_folder".to_string(), Osd::Uuid(Uuid::nil())),
        (
            "secure_session_id".to_string(),
            Osd::Uuid(circuit.secure_session_id),
        ),
        ("session_id".to_string(), Osd::Uuid(circuit.session_id)),
        (
            "service_session_id".to_string(),
            Osd::Str(circuit.service_session_id.clone()),
        ),
        (
            "start_pos".to_string(),
            Osd::Str(format_vec3(circuit.start_pos)),
        ),
        ("client_ip".to_string(), Osd::Str(circuit.client_ip.clone())),
        // 216: the Viewer property's getter, not the stored text.
        ("viewer".to_string(), Osd::Str(circuit.packed_viewer())),
        ("channel".to_string(), Osd::Str(circuit.channel.clone())),
        ("mac".to_string(), Osd::Str(circuit.mac.clone())),
        ("id0".to_string(), Osd::Str(circuit.id0.clone())),
    ]);
    // 220–221: startfar is -1.0 on this path, so `far` is left out; the
    // circuit carries no startfar field because no login path sets one.
    // 225–228: the appearance, always present after MakeAgent.
    entries.push((
        "appearance_serial".to_string(),
        Osd::Int(i64::from(circuit.appearance.serial)),
    ));
    entries.push((
        "packed_appearance".to_string(),
        pack_appearance(&circuit.appearance, outbound),
    ));
    // 231–255: the old array form and the map form, both when the
    // dictionary holds any URL.
    if !circuit.service_urls.is_empty() {
        entries.push((
            "service_urls".to_string(),
            Osd::Array(
                circuit
                    .service_urls
                    .iter()
                    .flat_map(|(key, value)| [Osd::Str(key.clone()), Osd::Str(value.clone())])
                    .collect(),
            ),
        ));
        entries.push((
            "serviceurls".to_string(),
            Osd::Map(
                circuit
                    .service_urls
                    .iter()
                    .map(|(key, value)| (key.clone(), Osd::Str(value.clone())))
                    .collect(),
            ),
        ));
    }
    entries
}

/// `AvatarAppearance.Pack` (781–869) at one outbound version. The fetch
/// path's appearance has no baked cache, so `bakedcache`/`bc8` (845–853) are
/// left out, and the texture is the synthesized default entry: `te8` at
/// 0.8 and above (832–836), the 29 face UUIDs below it (837–843). The
/// `m_texture == null` early return (789–790) is unreachable on the login's
/// path and has no counterpart here.
fn pack_appearance(appearance: &WireAppearance, outbound: f32) -> Osd {
    let mut entries = vec![
        ("serial".to_string(), Osd::Int(i64::from(appearance.serial))),
        ("height".to_string(), Osd::Real(appearance.height)),
        ("aphz".to_string(), Osd::Real(appearance.aphz)),
    ];
    let send_pv8 = outbound >= 0.8;
    // 795–820: the wearable count, and the 0.8 tail.
    let mut count = if send_pv8 {
        appearance.wearables.len()
    } else if outbound >= 0.6 {
        PV7_WEARABLES
    } else {
        LEGACY_WEARABLES
    };
    if send_pv8 && count > PV7_WEARABLES {
        entries.push((
            "wrbls8".to_string(),
            Osd::Array(
                appearance.wearables[PV7_WEARABLES..count]
                    .iter()
                    .map(|slot| pack_wearable(slot))
                    .collect(),
            ),
        ));
        // 818: the tail left the main array, which now stops at sixteen.
        count = PV7_WEARABLES;
    }
    // 822–823: the count never runs past the slots the record holds.
    let count = count.min(appearance.wearables.len());
    entries.push((
        "wearables".to_string(),
        Osd::Array(
            appearance.wearables[..count]
                .iter()
                .map(|slot| pack_wearable(slot))
                .collect(),
        ),
    ));
    // 830–843: the texture forms.
    if send_pv8 {
        entries.push(("te8".to_string(), Osd::Bytes(WireAppearance::default_te8())));
    } else {
        entries.push((
            "textures".to_string(),
            Osd::Array(
                (0..TEXTURES_PV7)
                    .map(|_| Osd::Uuid(DEFAULT_AVATAR_TEXTURE))
                    .collect(),
            ),
        ));
    }
    entries.push((
        "visualparams".to_string(),
        Osd::Bytes(appearance.visual_params.clone()),
    ));
    // 859–867: the attachments, each `AvatarAttachment.Pack` (58–66): the
    // point, the item and the nil asset the omission rule leaves out.
    entries.push((
        "attachments".to_string(),
        Osd::Array(
            appearance
                .attachments
                .iter()
                .map(|attachment| {
                    Osd::Map(vec![
                        ("point".to_string(), Osd::Int(i64::from(attachment.point))),
                        ("item".to_string(), Osd::Uuid(attachment.item)),
                        ("asset".to_string(), Osd::Uuid(Uuid::nil())),
                    ])
                })
                .collect(),
        ),
    ));
    Osd::Map(entries)
}

/// `AvatarWearable.Pack` (119–132): one map per worn item, in the `Add`
/// order, the item and the asset.
fn pack_wearable(items: &[Wearable]) -> Osd {
    Osd::Array(
        items
            .iter()
            .map(|item| {
                Osd::Map(vec![
                    ("item".to_string(), Osd::Uuid(item.item)),
                    ("asset".to_string(), Osd::Uuid(item.asset)),
                ])
            })
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// the answers
// ---------------------------------------------------------------------------

/// `CanonicalizeResults` (706–743) over one reply body: the top-level
/// `success` — false only for the bare text `false` — and `_Result`, the
/// parsed member map when the body parsed as one and the empty map when it
/// did not (726–733).
struct Canon {
    /// The canonical map's `success` member.
    success: bool,
    /// The canonical map's `_Result`: the body's object, or empty.
    result: Map<String, Value>,
}

/// `CanonicalizeResults` (706–743): the `true` and `false` bodies answer
/// before any parse, everything else parses as LLSD-JSON and the member map
/// becomes `_Result`; a body that does not parse keeps the empty map. The
/// pin reads through a `StreamReader` (658–659), which drops one UTF-8
/// byte-order mark, so the mark goes before the comparisons.
fn canonicalize(body: &[u8]) -> Canon {
    let text = strip_bom(body);
    if text.eq_ignore_ascii_case("true") {
        return Canon {
            success: true,
            result: Map::new(),
        };
    }
    if text.eq_ignore_ascii_case("false") {
        return Canon {
            success: false,
            result: Map::new(),
        };
    }
    let result = serde_json::from_str::<Value>(text.as_ref())
        .ok()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    Canon {
        success: true,
        result,
    }
}

/// The byte-order mark `StreamReader`'s UTF-8 decoding drops (658): the
/// three bytes go before the comparison and the parse, at the byte level,
/// the way the reader strips them before it decodes.
fn strip_bom(body: &[u8]) -> Cow<'_, str> {
    match body.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        Some(rest) => String::from_utf8_lossy(rest),
        None => String::from_utf8_lossy(body),
    }
}

/// `QueryAccess`'s answer (300–443): the success the connector returns, the
/// reason it carries out, the negotiated versions and wearable count it
/// leaves the context with, and the features and capability the answer
/// carried.
#[derive(Clone, Debug, PartialEq)]
pub struct QueryOutcome {
    /// The connector's `return success` (435).
    pub success: bool,
    /// The `out reason`: the member text as the lenient read answers it —
    /// missing or null the empty text — and [`TRANSPORT_REASON`] when the
    /// send itself failed and the error map's `Message` (403) answered the
    /// pin's runtime transport text.
    pub reason: String,
    /// `ctx.InboundVersion` after the read (364–381).
    pub inbound: f32,
    /// `ctx.OutboundVersion` after the read.
    pub outbound: f32,
    /// `ctx.WearablesCount` after the negotiation (427–433).
    pub wearables_count: i32,
    /// The destination's `features` answer (414–425), each entry a UUID the
    /// parse accepted.
    pub features: Vec<Uuid>,
    /// `ctx.CarriedRiders` after `ReadAnswer` (355, 63–70): an answer
    /// without the capability clears it.
    pub carried_riders: bool,
}

/// `CreateAgent`'s answer (109–174): the success, the reason, and whether
/// the uncompressed retry ran — the pin's "did not accept compressed
/// transfer" warning (156–157) names it.
#[derive(Clone, Debug, PartialEq)]
pub struct CreateOutcome {
    /// The connector's returned success.
    pub success: bool,
    /// The `out reason`: the member text as the lenient read answers it,
    /// the empty text for the bare `false` retry answer, and
    /// [`TRANSPORT_REASON`] when the retry's send failed and the error map's
    /// `Message` read (165) answered the pin's runtime transport text.
    pub reason: String,
    /// Whether the compressed answer's top `success` read false — the bare
    /// `false` text or the error map — and the uncompressed post ran
    /// (143–158).
    pub retried_uncompressed: bool,
}

/// One `LaunchAgentDirectly` attempt (1153–1162): the question's answer
/// when it failed and the create's when it ran, with the reason the method
/// carries out.
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchAttempt {
    /// The attempt's success.
    pub success: bool,
    /// The attempt's reason.
    pub reason: String,
}

/// `LaunchAgentDirectly` (1153–1162): the fresh context, the access
/// question and the create. The context the question negotiates is the one
/// the create packs at — the pin's single `ctx` carries through both calls —
/// so the negotiated outbound version decides the appearance form the
/// circuit sends.
pub async fn launch_agent_directly(
    sender: &dyn LaunchSender,
    region: &LaunchRegion,
    circuit: &mut AgentCircuit,
    flags: u32,
) -> LaunchAttempt {
    // 1155: a fresh EntityTransferContext per attempt.
    let mut context = LaunchContext::fresh();
    // 1157–1158: the access question — the agent id, a null home URI, true,
    // the circuit's start position, an empty feature list. The question
    // fills the list; the method discards it, as 1157–1158's caller does.
    let query = LaunchQuery {
        agent_id: circuit.agent_id,
        agent_home_uri: None,
        via_teleport: true,
        position: circuit.start_pos,
        features: &[],
    };
    let outcome = query_access(sender, region, &query, &mut context).await;
    if !outcome.success {
        // 1159: the question's answer is the attempt's.
        return LaunchAttempt {
            success: false,
            reason: outcome.reason,
        };
    }
    // 1161: the create, at the negotiated context, with a null source.
    let created = create_agent(sender, region, circuit, flags, &context).await;
    LaunchAttempt {
        success: created.success,
        reason: created.reason,
    }
}

/// `QueryAccess` (300–443): one `QUERYACCESS` send to the region's
/// `ServerURI + "agent/" + agentID + "/" + regionID + "/"` (312), the reply
/// canonicalized and read member by member in the pin's order. The context
/// the question negotiates is written back into `context` — the pin mutates
/// its `ctx` through the call — and the answer's features and capability
/// come back for the caller that wants them.
///
/// The reads are lenient throughout, as the pin's `OSDMap` indexer makes
/// them: a missing or null member answers the `Unknown` OSD whose reads are
/// the empty text, `false` and `0`, so the 304 reason initializer never
/// survives a wire answer — every path reassigns it. The one read that can
/// throw is the legacy version's `float.Parse` (377–378): its `catch`
/// (437–440) only logs, so the method falls to the `return false` at 442
/// with the reason the member read assigned. A send that could not answer
/// arrives as the error map, whose `Message` the failure test assigns at
/// 403 — Ferroan's [`TRANSPORT_REASON`] for it.
pub async fn query_access(
    sender: &dyn LaunchSender,
    region: &LaunchRegion,
    query: &LaunchQuery<'_>,
    context: &mut LaunchContext,
) -> QueryOutcome {
    // 304: the initializer. No wire answer leaves it standing — the member
    // read at 361 reassigns it on every reply and the send failure answers
    // the error map's `Message` — but it stands here until then.
    let mut outcome = QueryOutcome {
        success: false,
        reason: String::new(),
        inbound: context.inbound,
        outbound: context.outbound,
        wearables_count: context.wearables_count,
        features: Vec::new(),
        carried_riders: false,
    };
    // 307: the capability is the question's to clear. The pin's
    // `ReadAnswer(result)` over the top-level map (348–349) runs only when
    // `_Result` is absent — the error map the send failure answers — and
    // the canonical map always carries it (706–743), so on the reply path
    // the read at 355 over the member map is the only one that runs.
    context.carried_riders = false;

    // 312: the agent path with the region id. The ServerURI is concatenated
    // onto verbatim — the grid store's `serverURI` carries the trailing
    // slash, the convention the god-kill sender answers — and the pin trims
    // nothing.
    let url = format!(
        "{}agent/{}/{}/",
        region.server_uri, query.agent_id, region.region_id
    );
    // 326: the context packs into the request here, before any of the
    // answer's writes back into it.
    let body = pack_query(query, context);
    // 340: ServiceOSDRequest(uri, request, "QUERYACCESS", 30000, false,
    // false, true) — uncompressed, keep-alive.
    let reply = match sender
        .send(LaunchMethod::QueryAccess, &url, &body, false, true)
        .await
    {
        Ok(reply) => reply,
        // The send failure arrives as the error map (666–695, 869–877): no
        // lowercase `success` member, so the read at 342 answers false;
        // `has_Result` stays false (347–352), `ReadAnswer` over the error
        // map (348–349) clears the capability, the failure test at 388
        // fires on `!success`, and the `!has_Result` branch (392–409)
        // assigns the error map's `Message` at 403 — the runtime transport
        // text, which Ferroan answers with the fixed [`TRANSPORT_REASON`].
        // The MethodNotAllowed return-true (397–401) compares against a
        // literal the numeric-status form (666–670) never produces, and
        // "Communications failure" (407) has no map that lacks a Message.
        Err(_) => {
            outcome.success = false;
            outcome.reason = TRANSPORT_REASON.to_string();
            return outcome;
        }
    };
    let canon = canonicalize(&reply.body);
    // 342–361: the canonical map always carries `_Result` (706–743), so
    // `has_Result` is true on every 200 answer — bare texts included — and
    // the member read at 360–361 replaces the top-level success and assigns
    // the reason. The top answers nothing on its own here.
    let result = &canon.result;

    // 350–355: `ReadAnswer` over the member map reads the capability: the
    // member's truth when present, and false when it is missing or null —
    // the `Unknown` OSD's `AsBoolean` is false — which is also what the
    // fully guarded read answers (63–70).
    let carried = result.get("carried_riders").is_some_and(osd_bool);
    outcome.carried_riders = carried;
    context.carried_riders = carried;

    // 360–361: the success and the reason, lenient throughout — the
    // indexer's Unknown answers false and the empty text for a missing or
    // null member, so no read throws and no answer leaves the 304
    // initializer standing.
    outcome.success = result.get("success").is_some_and(osd_bool);
    outcome.reason = result.get("reason").map(osd_string).unwrap_or_default();

    // 364–368: the negotiated versions. The branch opens on the member's
    // presence — `TryGetValue` is true for a null member too, and the
    // indexer's Unknown is not null — so a null `negotiated_inbound_version`
    // opens the branch and zeroes both reads: `AsReal` answers 0 for the
    // Unknown, and the outbound member's lenient read answers 0 for missing
    // or null alike.
    if result.contains_key("negotiated_inbound_version") {
        outcome.inbound = osd_real(result.get("negotiated_inbound_version"));
        outcome.outbound = osd_real(result.get("negotiated_outbound_version"));
        // 366–367: the context carries the negotiated versions as they are
        // read — the write happens with the branch, before the failure test
        // below, which reads the context's.
        context.inbound = outcome.inbound;
        context.outbound = outcome.outbound;
    } else if let Some(version) = result.get("version") {
        // 369–381: the legacy "SIMULATION/x.y" text sets both versions.
        // The member read is lenient — a null member's `AsString` is the
        // empty text, which the pin's `!= string.Empty` test skips — and
        // the split takes every occurrence: a version with fewer than two
        // parts leaves both standing.
        let text = osd_string(version);
        if !text.is_empty() {
            let parts: Vec<&str> = text.split('/').collect();
            if parts.len() > 1 {
                // 377–378: `float.Parse(parts[1], Culture.FormatProvider)` —
                // the probed grammar, which answers the `NaN` word and throws
                // on the `Infinity` ones.
                match dotnet_number_parse(parts[1]) {
                    Some(parsed) => {
                        let parsed = parsed as f32;
                        outcome.inbound = parsed;
                        outcome.outbound = parsed;
                        // The same write, one parse feeding both.
                        context.inbound = parsed;
                        context.outbound = parsed;
                    }
                    // 377–378: the parse throws into the catch (437–440),
                    // which only logs — the method answers false at 442
                    // with the reason the member read assigned and the
                    // versions the context stood at.
                    None => {
                        outcome.success = false;
                        return outcome;
                    }
                }
            }
        }
    }

    // 383–385: the pin's debug readout.
    tracing::debug!(
        "[REMOTE SIMULATION CONNECTOR]: QueryAccess to {} returned {}, reason {}, version {}/{}",
        url,
        outcome.success,
        outcome.reason,
        outcome.inbound,
        outcome.outbound
    );

    // 388–412: the failure test on the success and the negotiated versions
    // — the context's, which the version branch above writes as it reads
    // them. The `!has_Result` branch inside (392–409) belongs to the error
    // map the send failure answers above: on every 200 answer `has_Result`
    // is true (706–743 always carries `_Result`), so the failure answers
    // the reason as it stands.
    if !outcome.success || outcome.inbound == 0.0 || outcome.outbound == 0.0 {
        // 411: the failure answers the literal false, whatever the member
        // read — zeroed versions fail the test with the success still true.
        outcome.success = false;
        return outcome;
    }

    // 414–425: the features the destination answered, each entry a UUID the
    // parse accepted. The answer is bounded by the reply cap, so the list
    // is too.
    outcome.features = features_of(result.get("features"));
    // 427–433: the wearable count the outbound version negotiates.
    outcome.wearables_count = if outcome.outbound < 0.5 {
        LEGACY_WEARABLES as i32
    } else if outcome.outbound < 0.6 {
        (LEGACY_WEARABLES + 1) as i32
    } else {
        -1
    };
    // 433: the context carries the count as it reads it; the versions went
    // in with the version branch above.
    context.wearables_count = outcome.wearables_count;
    // 435: the success the test above let through.
    outcome.success = true;
    outcome
}

/// `CreateAgent` (109–174): the compressed post first, the uncompressed
/// retry every answer whose top `success` reads false — the bare `false`
/// text and the error map alike — and the member map's `reason`, `success`
/// and rotated `service_session_id` the answer. The circuit's
/// `ServiceSessionID` is written the way `ApplyCreateAgentResponse`
/// (96–106) writes it: on success only, and only with a non-empty token.
///
/// The pin's null-destination guard (113–118) and its `PackData` source
/// members (79–87) have no counterpart: the login's only call site (1161)
/// passes a destination it already holds and a null source, and Ferroan's
/// types make the destination non-null.
pub async fn create_agent(
    sender: &dyn LaunchSender,
    destination: &LaunchRegion,
    circuit: &mut AgentCircuit,
    flags: u32,
    context: &LaunchContext,
) -> CreateOutcome {
    // 120: the pin's debug readout.
    tracing::debug!(
        "[REMOTE SIMULATION CONNECTOR]: Creating agent at {}",
        destination.server_uri
    );
    // 122: the agent path, the ServerURI concatenated onto verbatim.
    let url = format!("{}agent/{}/", destination.server_uri, circuit.agent_id);
    // 126–130: the packed circuit at the negotiated context, then the
    // context, then the destination block with the null source.
    let body = pack_create(destination, circuit, flags, context);

    // 132: the compressed post. The send never throws into the pin's catch
    // (168–171): a transport failure arrives as the error map (869–877),
    // whose `success` read at 133 answers false — the indexer finds no
    // lowercase member — so every send that could not answer falls through
    // to the uncompressed retry (143–144) like the bare `false` answer.
    let first = sender
        .send(LaunchMethod::Post, &url, &body, true, false)
        .await;

    // 133–140: the top success is true for every 200 answer but the bare
    // `false` text (706–743), and the canonical map always carries `_Result`
    // as a map, so the member read runs on it and answers the attempt: the
    // reason first, then the success, then the rotated session — every read
    // lenient, none able to throw.
    if let Ok(reply) = &first {
        let canon = canonicalize(&reply.body);
        if canon.success {
            return read_create_member(&canon.result, circuit);
        }
    }

    // 143–158: the old version, uncompressed — the retry the bare `false`
    // text and the error map alike earn.
    let second = match sender
        .send(LaunchMethod::Post, &url, &body, false, false)
        .await
    {
        Ok(reply) => reply,
        // The retry's send failed too, so the answer is the error map: the
        // member read is skipped, the warning at 162–164 stands, and the
        // `Message` read at 165 answers the pin's runtime transport text —
        // Ferroan's fixed [`TRANSPORT_REASON`] for it.
        Err(_) => {
            tracing::warn!(
                "[REMOTE SIMULATION CONNECTOR]: Failed to create agent {} {} at remote simulator {}",
                circuit.first_name,
                circuit.last_name,
                destination.region_name
            );
            return CreateOutcome {
                success: false,
                reason: TRANSPORT_REASON.to_string(),
                retried_uncompressed: true,
            };
        }
    };
    let canon = canonicalize(&second.body);
    if canon.success {
        // 146–158: the top success, so the member read runs and the retry's
        // answer is the attempt's, with the pin's warning for a simulator
        // that did not accept the compressed transfer (156–157).
        let outcome = read_create_member(&canon.result, circuit);
        tracing::warn!(
            "[REMOTE SIMULATION CONNECTOR]: Remote simulator {} did not accept compressed transfer, suggest updating that simulator.",
            destination.region_name
        );
        return CreateOutcome {
            retried_uncompressed: true,
            ..outcome
        };
    }
    // 161–165: the top success is false and the send worked, so the answer
    // is the bare `false` text: the member read is skipped, the warning at
    // 162–164 stands, and the `Message` read at 165 answers — the canonical
    // map carries no `Message` member, the indexer's Unknown is not null,
    // and the ternary's true arm gives the empty text. The `error` arm is
    // dead on every wire answer, and the flow oracle's bare-`false`
    // recording confirms it.
    tracing::warn!(
        "[REMOTE SIMULATION CONNECTOR]: Failed to create agent {} {} at remote simulator {}",
        circuit.first_name,
        circuit.last_name,
        destination.region_name
    );
    CreateOutcome {
        success: false,
        reason: String::new(),
        retried_uncompressed: true,
    }
}

/// The member read either post runs (136–140, 151–158): the reason first,
/// then the success, then `ApplyCreateAgentResponse` (96–106) — on success
/// only, and only with a non-empty token. Every read is lenient: the
/// indexer's Unknown answers the empty text for a missing or null member,
/// so no read throws into the catch (168–171), and a null
/// `service_session_id` reads as the empty text and leaves the circuit's
/// session standing the way `IsNullOrEmpty` does.
fn read_create_member(result: &Map<String, Value>, circuit: &mut AgentCircuit) -> CreateOutcome {
    // 136, 151: the reason, lenient — missing or null the empty text.
    let reason = result.get("reason").map(osd_string).unwrap_or_default();
    // 137, 152: then the success.
    let success = result.get("success").is_some_and(osd_bool);
    let outcome = CreateOutcome {
        success,
        reason,
        retried_uncompressed: false,
    };
    // 138, 153: ApplyCreateAgentResponse (96–106) — on success only, and
    // only with a non-empty token.
    if success && let Some(rotated) = result.get("service_session_id") {
        let token = osd_string(rotated);
        if !token.is_empty() {
            circuit.service_session_id = token;
        }
    }
    outcome
}

/// `features` from the answer's array (416–425): each entry a UUID the parse
/// accepted. The list is bounded by the reply cap the body went through.
fn features_of(value: Option<&Value>) -> Vec<Uuid> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| item.as_str().and_then(|text| Uuid::parse_str(text).ok()))
        .collect()
}

/// `OSD.AsBoolean` over one answer member: the JSON boolean, and the
/// coercion grammar the package's own overrides answer on — a number
/// non-zero and not NaN, a text that is not empty, `0` or `false`
/// (ignore-case, untrimmed), and a container with content; the `Unknown`
/// a null member parses to answers false. The grammar is the recording's,
/// not a reading: `fixtures/login/osd-numbers.json`'s `member_reads` rows
/// measure the package's three reads over the JSON member forms the
/// launch's answers carry, and
/// [`the_member_reads_are_the_probed_ones_on_every_wire_form`] reads every
/// arm from them. The number arm's NaN guard mirrors the recorded
/// `Real:NaN` rule (StructuredData.cs 102-104's `!Double.IsNaN(d) &&
/// d != 0`, the same form the region's port carries); serde_json's number
/// cannot hold NaN, so no wire form reaches it.
fn osd_bool(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|number| !number.is_nan() && number != 0.0),
        Value::String(text) => {
            !text.is_empty() && text != "0" && !text.eq_ignore_ascii_case("false")
        }
        // The content arm: the package answers a one-member map or array
        // true and an empty one false, which is what tells the containers
        // apart from the `Unknown`'s flat false.
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        // The null the indexer's leniency answers `Unknown` on.
        _ => false,
    }
}

/// `OSD.AsString` over one answer member: the text; a boolean member the
/// `1` and `0` it converts to; a number member its shortest round-trip
/// spelling in the form the probe of the pin's OSD package settled
/// ([`dotnet_real_string`]), an integral float the integer text (`0.0`
/// answers `0`, `-0.0` the signed `-0`); and the empty text for every other
/// form — the `Unknown` OSD, arrays and maps included. The `member_reads`
/// rows carry the boolean and container forms, measured on the wire's own.
fn osd_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(flag) => u8::from(*flag).to_string(),
        Value::Number(number) => number
            .as_i64()
            .or_else(|| {
                number
                    .as_u64()
                    .and_then(|number| i64::try_from(number).ok())
            })
            .map_or_else(
                || number.as_f64().map_or_else(String::new, dotnet_real_string),
                |number| number.to_string(),
            ),
        _ => String::new(),
    }
}

/// The runtime's own `float.ToString()` under the culture the pin installs,
/// which the launch's two vector members carry inside `Vector3.ToString()`
/// (316's `position`, `AgentCircuitData.cs` 214's `startpos`): the shortest
/// round-trip digits in fixed notation for decimal exponents -4 through 8
/// (`1e8` answers `100000000`, `0.0001` the text — the digit count does not
/// move the boundary, `1200` and `12345678` answer their integer texts) and
/// .NET's upper-case `E` form with a two-digit exponent below -4 and past 8
/// (`5E-05`, `1E+09`, `3.4028235E+38`). `NaN` answers the word, the
/// infinite words the culture's own symbols — `∞` and `-∞` under en-US on
/// Linux, the words under Windows' NLS data, the split
/// `docs/found/Q36d.md`'s culture bullet records for `AsReal` — and `-0.0`
/// keeps its sign. The rule is neither neighbour's: the writer's Real form
/// holds fixed notation through exponent 16 and appends `.0`, and
/// `AsString`'s exponent form is lower-case.
/// `fixtures/login/osd-numbers.json`'s `float_to_string` rows carry the
/// runtime's own spelling for every class the reachable domain spans, the
/// uri branch's decimal texts and the stored rows' bits included, and
/// `the_float_spelling_is_the_probed_one_across_the_band` reads them.
fn dotnet_float_to_string(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-∞".to_string()
        } else {
            "∞".to_string()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    // Rust's exponent form always carries the `e` and the digits for a
    // nonzero finite float, so the fallbacks are unreachable; they answer
    // the fixed notation rather than panic on an input the probe never
    // showed.
    let form = format!("{:e}", value);
    let (mantissa, exponent) = match form.split_once('e') {
        Some(pair) => pair,
        None => return value.to_string(),
    };
    let exponent: i32 = match exponent.parse() {
        Ok(value) => value,
        Err(_) => return value.to_string(),
    };
    if (-4..=8).contains(&exponent) {
        // Rust's Display answers fixed notation with the same shortest
        // round-trip digits inside the range the recording settled.
        return value.to_string();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let digits: String = mantissa
        .chars()
        .filter(|c| *c != '.' && *c != '-')
        .collect();
    let (first, rest) = digits.split_at(1);
    let tail = if rest.is_empty() {
        String::new()
    } else {
        format!(".{rest}")
    };
    format!(
        "{sign}{first}{tail}E{}{:02}",
        if exponent < 0 { '-' } else { '+' },
        exponent.abs()
    )
}

/// The spelling the pin's `AsString` answers for a Real member, probed on
/// the shipped OSD package across the exponent range: the shortest
/// round-trip digits — the same digits Rust's own formatting answers — in
/// fixed notation for decimal exponents -4 through 16 (`1e16` answers
/// `10000000000000000`, `0.0001` the text) and an `e+xx`/`e-xx` form below
/// that (`1e20` answers `1e+20`, `0.00001` the text `1e-05`): a lowercase
/// `e`, an explicit sign, at least two exponent digits and no trailing `.0`
/// on the mantissa. `-0.0` keeps its sign; an integral float answers the
/// integer text.
fn dotnet_real_string(number: f64) -> String {
    if number == 0.0 {
        return if number.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let form = format!("{:e}", number.abs());
    // Rust's exponent form always carries the `e` and the digits, so the
    // fallbacks are unreachable; they answer the fixed notation rather than
    // panic on an input the probe never showed.
    let (mantissa, exponent) = match form.split_once('e') {
        Some(pair) => pair,
        None => return number.to_string(),
    };
    let exponent: i32 = match exponent.parse() {
        Ok(value) => value,
        Err(_) => return number.to_string(),
    };
    if (-4..=16).contains(&exponent) {
        // Rust's Display answers fixed notation with the same shortest
        // round-trip digits inside the range the probe settled.
        return number.to_string();
    }
    let sign = if number.is_sign_negative() { "-" } else { "" };
    let mark = if exponent < 0 { "-" } else { "+" };
    format!("{sign}{mantissa}e{mark}{:02}", exponent.abs())
}

/// The pin's JSON writer's spelling of a Real member: the package's
/// `SerializeJsonString` (`WebUtil.cs` 609/614 — the writer the launch's
/// bodies go through) answers the shortest round-trip digits in fixed
/// notation for decimal exponents -4 through 16 and .NET's upper-case `E`
/// form past it, with a `.0` appended to any text carrying neither a dot
/// nor an `E`. The rule is neither neighbour's: `AsString`'s fixed form
/// carries no `.0` — `10000000000000000` where the writer answers
/// `10000000000000000.0` — and its exponent form is lower-case (`1e+17`
/// where the writer answers `1E+17`), and Rust's `Display` answers `inf`
/// where the writer answers `Infinity.0`.
/// `fixtures/login/osd-numbers.json`'s `json_writer` rows carry the
/// serializer's own member text for every class the reachable domain spans,
/// and the two special words are the pin's spelling all the way down: not
/// valid JSON on either side of the wire, and matched here so a negotiated
/// version outside the launch's range — an answer member is external input
/// — rides with the text the pin writes for it.
fn dotnet_json_real_string(number: f64) -> String {
    if number.is_nan() {
        return dot_if_bare("NaN");
    }
    if number.is_infinite() {
        return dot_if_bare(if number.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        });
    }
    // The digits both spellings answer are the shortest round-trip ones and
    // the boundary the two cross is the exponent `AsString` settled, so the
    // fixed side is Rust's own Display — the digits the recording's version
    // members carry — and the exponent side is .NET's upper-case form.
    let form = format!("{:e}", number);
    let (mantissa, exponent) = match form.split_once('e') {
        Some(pair) => pair,
        None => return dot_if_bare(&form),
    };
    let exponent: i32 = match exponent.parse() {
        Ok(value) => value,
        Err(_) => return number.to_string(),
    };
    let text = if (-4..=16).contains(&exponent) {
        number.to_string()
    } else {
        format!(
            "{mantissa}E{}{:02}",
            if exponent < 0 { '-' } else { '+' },
            exponent.abs()
        )
    };
    dot_if_bare(&text)
}

/// The writer's `.0` rule: a text carrying neither a dot nor an `E` gets
/// one — `5` and `10000000000000000` ride as `5.0` and
/// `10000000000000000.0`, and the special words as `Infinity.0` and
/// `NaN.0` — while every text that already carries a dot or an exponent
/// goes as written.
fn dot_if_bare(text: &str) -> String {
    if text.contains('.') || text.contains('E') {
        text.to_string()
    } else {
        format!("{text}.0")
    }
}

/// `OSD.AsReal` over one answer member: the number; a boolean member `1` or
/// `0`; a string member the number its text parses to under the package's
/// probed rules ([`dotnet_number_parse`]) and `0` for everything the parse
/// refuses — the parse answers `0` rather than throwing; and `0` for every
/// other form, the `Unknown` OSD, arrays and maps included. The
/// `member_reads` rows carry the boolean and container forms, measured on
/// the wire's own. The `Infinity`
/// words are no exception: the package's parse matches them against the
/// *current* culture's positive-infinity symbol, which is `∞` under the
/// fixed en-US culture the pin's handler installs (`BaseHttpServer.cs` 620)
/// on Linux, so under the culture that does the reading every word is a
/// refusal answering `0` — which `fixtures/login/osd-numbers.json` records
/// for all of them, and which [the found record](../../../../docs/found/Q36d.md)
/// carries beside the Windows split.
fn osd_real(value: Option<&Value>) -> f32 {
    match value {
        Some(Value::Number(number)) => number.as_f64().map_or(0.0, |number| number as f32),
        Some(Value::Bool(flag)) => f32::from(u8::from(*flag)),
        Some(Value::String(text)) => dotnet_number_parse(text).unwrap_or(0.0) as f32,
        _ => 0.0,
    }
}

/// The grammar the pin's two parses share, recorded on the shipped OSD
/// package's `AsReal` and on .NET 10's `float.Parse` under the connector's
/// fixed en-US provider (`Culture.cs`'s `new CultureInfo("en-US", false)`,
/// installed by the `Culture.SetCurrentCulture()` at `BaseHttpServer.cs`
/// 620) in `fixtures/login/osd-numbers.json`: ASCII whitespace trimmed —
/// Unicode whitespace is not — `,` separators dropped without group
/// validation (`10,00` answers 1000), one optional sign, a leading or
/// trailing `.` allowed, and an `e`/`E` exponent with sign and digits. The
/// `NaN` word answers `NaN` for both. The `Infinity` words answer neither
/// parse under that culture on Linux: the package matches them against the
/// current culture's positive-infinity symbol — `∞` under en-US here, the
/// word only under Windows' NLS data, the split [the found record][found]
/// carries — so they are refusals for both. `None` is what the version
/// branch's `float.Parse` throws on — and what `AsReal` answers `0` for.
///
/// [found]: ../../../../docs/found/Q36d.md
fn dotnet_number_parse(text: &str) -> Option<f64> {
    let trimmed = text.trim_matches(|c: char| c.is_ascii_whitespace());
    if trimmed.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    let cleaned: String = trimmed.chars().filter(|&c| c != ',').collect();
    // A run with no digit in it parses to nothing the pin accepts either,
    // and a `.` must be followed by a digit or end the mantissa: `.e5`
    // throws in both the package's parse and `float.Parse`, where the
    // normalization below would otherwise hand Rust `0.e5` and it answers
    // 0.
    if !cleaned.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(dot) = cleaned.find('.') {
        let rest = &cleaned[dot + 1..];
        if !rest.is_empty() && !rest.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
    }
    let mut normalized = String::new();
    if cleaned.starts_with('.') {
        normalized.push('0');
    }
    normalized.push_str(&cleaned);
    if normalized.ends_with('.') {
        normalized.push('0');
    }
    normalized.parse::<f64>().ok()
}

#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[cfg(test)]
mod tests {
    use super::*;

    fn circuit_with(wearables: usize) -> AgentCircuit {
        AgentCircuit {
            agent_id: Uuid::from_bytes([1; 16]),
            appearance: WireAppearance {
                serial: 7,
                height: 1.9,
                aphz: 0.0,
                wearables: (0..wearables)
                    .map(|slot| {
                        vec![AppearanceItem {
                            item: Uuid::from_bytes(
                                [u8::try_from(slot).unwrap_or_default() + 2; 16],
                            ),
                            asset: Uuid::from_bytes(
                                [u8::try_from(slot).unwrap_or_default() + 3; 16],
                            ),
                        }]
                    })
                    .collect(),
                visual_params: vec![33, 61],
                attachments: Vec::new(),
            },
            caps_path: "caps".to_string(),
            child: false,
            children_seeds: Vec::new(),
            circuit_code: 1234,
            first_name: "Test".to_string(),
            last_name: "Avatar".to_string(),
            secure_session_id: Uuid::from_bytes([4; 16]),
            session_id: Uuid::from_bytes([5; 16]),
            start_pos: Vector3 {
                x: 128.0,
                y: 256.0,
                z: 30.0,
            },
            client_ip: "127.0.0.1".to_string(),
            viewer: "7.2.0".to_string(),
            channel: "login".to_string(),
            mac: String::new(),
            id0: String::new(),
            service_session_id: String::new(),
            service_urls: Vec::new(),
        }
    }

    fn packed_map(appearance: &WireAppearance, outbound: f32) -> Vec<(String, Osd)> {
        let Osd::Map(entries) = pack_appearance(appearance, outbound) else {
            panic!("the pack answers a map");
        };
        entries
    }

    fn array_len(entries: &[(String, Osd)], key: &str) -> usize {
        let Some((_, Osd::Array(items))) = entries.iter().find(|(name, _)| name == key) else {
            panic!("the {key} member is missing or is not an array");
        };
        items.len()
    }

    #[test]
    fn the_default_texture_is_the_pins_literal() {
        // AppearanceManager.DEFAULT_AVATAR_TEXTURE, the same sixteen bytes
        // the client and scene crates carry beside their ports.
        assert_eq!(
            DEFAULT_AVATAR_TEXTURE.to_string(),
            "c228d1cf-4b5d-4ba8-84f4-899a0796aa97"
        );
    }

    #[test]
    fn the_random_circuit_code_stays_under_the_pins_half_range() {
        // (uint)Random.Shared.Next() answers [0, 2^31): the high bit stays
        // clear across draws.
        for _ in 0..64 {
            assert!(random_circuit_code() < 0x8000_0000);
        }
    }

    #[test]
    fn the_viewer_getter_prefixes_the_channel_without_a_space() {
        // AgentCircuitData.Viewer (138–149): the old-style text with a
        // space goes as stored; the new-style bare version takes the
        // channel prefix.
        let mut circuit = circuit_with(15);
        assert_eq!(circuit.packed_viewer(), "login 7.2.0");
        circuit.viewer = "Firestorm 7.2.0".to_string();
        assert_eq!(circuit.packed_viewer(), "Firestorm 7.2.0");
    }

    #[test]
    fn the_wrbls8_tail_takes_every_slot_past_sixteen() {
        // AvatarAppearance.Pack (811–823): at 0.8 and above with more than
        // sixteen slots, the tail past sixteen packs as `wrbls8`, the main
        // array stops at sixteen, and the count never runs past the slots.
        let mut stored = AvatarAppearance::default();
        while stored.wearables.len() < 17 {
            stored
                .wearables
                .push(crate::avatar::WearableLayers::default());
        }
        let appearance = WireAppearance::from_stored(&stored);
        let entries = packed_map(&appearance, 0.8);
        assert_eq!(array_len(&entries, "wrbls8"), 1);
        assert_eq!(array_len(&entries, "wearables"), 16);
        // The key order the pack writes: serial, height, aphz, wrbls8,
        // wearables, te8, visualparams, attachments.
        let keys: Vec<&str> = entries.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "serial",
                "height",
                "aphz",
                "wrbls8",
                "wearables",
                "te8",
                "visualparams",
                "attachments"
            ]
        );
        // Below 0.8 the tail has no counterpart and the count caps at
        // sixteen (806–809, 822–823).
        let entries = packed_map(&appearance, 0.7);
        assert!(!entries.iter().any(|(key, _)| key == "wrbls8"));
        assert_eq!(array_len(&entries, "wearables"), 16);
        let entries = packed_map(&appearance, 0.5);
        assert_eq!(array_len(&entries, "wearables"), 15);
    }

    #[test]
    fn the_canonicalizer_guesses_the_three_shapes() {
        // CanonicalizeResults (706–743): the bare texts answer before any
        // parse, a byte-order mark goes with the reader that dropped it, and
        // everything else keeps the empty member map when it does not parse
        // as an object.
        assert!(canonicalize(b"true").success);
        assert!(canonicalize(b"TRUE").success);
        assert!(!canonicalize(b"false").success);
        assert!(canonicalize(b"\xef\xbb\xbffalse").result.is_empty());
        let canon = canonicalize(b"{\"success\":false,\"reason\":\"no\"}");
        assert!(canon.success);
        assert_eq!(
            canon.result.get("reason").and_then(Value::as_str),
            Some("no")
        );
        assert!(canonicalize(b"not json at all").success);
        assert!(canonicalize(b"not json at all").result.is_empty());
    }

    #[test]
    fn the_set_service_urls_merge_keeps_the_pins_order() {
        // SetServiceURLs (1096–1151): the stored keys with a slash on the
        // circuit's copy only, the SRV_ overrides in place or appended, the
        // gatekeeper account-side, and the write-back's test.
        let stored = vec![
            ("GridURI".to_string(), "http://grid.example".to_string()),
            (
                "MapTileURI".to_string(),
                "http://tiles.example/".to_string(),
            ),
        ];
        let keys = vec![
            ("Other".to_string(), "x".to_string()),
            ("SRV_GridURI".to_string(), "http://new.example".to_string()),
            ("SRV_FriendURI".to_string(), String::new()),
        ];
        let merged = set_service_urls(Some(&stored), &keys, "http://gate.example");
        assert_eq!(
            merged.circuit,
            vec![
                ("GridURI".to_string(), "http://new.example/".to_string()),
                (
                    "MapTileURI".to_string(),
                    "http://tiles.example/".to_string()
                ),
                ("FriendURI".to_string(), "/".to_string()),
            ]
        );
        assert_eq!(
            merged.account,
            vec![
                ("GridURI".to_string(), "http://new.example/".to_string()),
                (
                    "MapTileURI".to_string(),
                    "http://tiles.example/".to_string()
                ),
                ("FriendURI".to_string(), "/".to_string()),
                (
                    "GatekeeperURI".to_string(),
                    "http://gate.example".to_string()
                ),
            ]
        );
        assert!(merged.write_back);
        // The null answer (1099–1100) returns before the SRV_ branch.
        let none = set_service_urls(None, &keys, "http://gate.example");
        assert!(none.circuit.is_empty());
        assert!(none.account.is_empty());
        assert!(!none.write_back);
    }

    /// How many times a limit id has refused in this process, read from
    /// `ferroan_diag::metrics()` — the same shape as the groups tests'
    /// helper (`crates/ferroan-region/src/groups.rs`).
    fn limit_hits(id: &str) -> u64 {
        ferroan_diag::metrics()
            .lines()
            .find(|line| {
                line.contains(&format!("limit=\"{id}\"")) && line.contains("action=\"refuse\"")
            })
            .and_then(|line| line.rsplit_once(' '))
            .and_then(|(_, count)| count.parse().ok())
            .unwrap_or(0)
    }

    /// The two cap tests below are the only ones in this crate that move the
    /// `login.launch-reply-bytes` counter, and libtest runs their bodies in
    /// parallel against one process-global diagnostics state, so they share
    /// this mutex: a refusal from one landing between another's `before`
    /// snapshot and its re-read would satisfy the counter delta even when
    /// that read never reported. Each holds the guard for its whole body,
    /// and so does the failure-shapes test below, which moves nothing but
    /// reads the counter while asserting its stillness.
    static REPLY_CAP_SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
        std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

    /// A loopback region answering `/big` with a body one byte past
    /// `login.launch-reply-bytes` and `/small` with one byte under it, so the
    /// streaming read's bound is measured from both sides, and the three
    /// failure shapes the production send's error branches answer — `/reset`
    /// dying before a status line, `/refused` the 404 the pin's
    /// `EnsureSuccessStatusCode` throws on, `/truncated` the declared length
    /// the socket comes short of. The task is aborted when the test ends, so
    /// nothing is left listening behind it.
    async fn cap_region() -> (u16, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the loopback listener");
        let port = listener.local_addr().expect("its address").port();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut head = Vec::new();
                let mut buffer = [0u8; 1024];
                // The request head only: the bound is over the reply, and a
                // client that stopped reading would hang the test.
                while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                    match tokio::io::AsyncReadExt::read(&mut socket, &mut buffer).await {
                        Ok(0) | Err(_) => break,
                        // Only the n bytes that arrived — the buffer's rest is
                        // NULs or the previous chunk's, and a split head must
                        // not fuse the request line's tokens.
                        Ok(n) => head.extend_from_slice(&buffer[..n]),
                    }
                    if head.len() > 8192 {
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&head).to_string();
                if request.contains("/reset") {
                    // The send's own failure shape: the socket dies before
                    // a status line, which reqwest answers as a send error.
                    let _ = tokio::io::AsyncWriteExt::shutdown(&mut socket).await;
                    continue;
                }
                // The two cap rows and the two body failure shapes, each
                // the status line, the declared body length and the bytes
                // the socket actually carries.
                let (status, declared, written) = if request.contains("/big") {
                    (
                        "HTTP/1.1 200 OK",
                        LAUNCH_REPLY_CAP + 1,
                        LAUNCH_REPLY_CAP + 1,
                    )
                } else if request.contains("/refused") {
                    ("HTTP/1.1 404 Not Found", 0, 0)
                } else if request.contains("/truncated") {
                    ("HTTP/1.1 200 OK", 40, 10)
                } else {
                    (
                        "HTTP/1.1 200 OK",
                        LAUNCH_REPLY_CAP - 1,
                        LAUNCH_REPLY_CAP - 1,
                    )
                };
                let mut response = format!(
                    "{status}\r\nContent-Type: application/json\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n"
                )
                .into_bytes();
                response.extend(std::iter::repeat_n(b'x', written));
                let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, &response).await;
                let _ = tokio::io::AsyncWriteExt::shutdown(&mut socket).await;
            }
        });
        (port, handle)
    }

    /// `login.launch-reply-bytes` measured over the production send's
    /// streaming read: one byte past the cap is the refusal the report
    /// counts, and one byte under it parses, so a cap of one byte — or of
    /// the body's own length — would not answer this pair.
    #[tokio::test]
    async fn the_streaming_read_refuses_one_byte_past_the_cap_and_parses_one_under_it() {
        let _serial = REPLY_CAP_SERIAL.lock().await;
        let (port, handle) = cap_region().await;
        let client = reqwest::Client::new();
        // A reference, because the closure runs twice and each run's future
        // would otherwise move the client out of its environment.
        let http = &client;
        let send_to = |path: &'static str| {
            let url = format!("http://127.0.0.1:{port}{path}");
            async move { send(http, LaunchMethod::Post, &url, b"{}", false, false).await }
        };
        let before = limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES);
        assert!(matches!(
            send_to("/big").await,
            Err(LaunchError::ReplyLimit)
        ));
        // The refusal is reported once, under the row's own id.
        assert_eq!(
            limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES),
            before + 1
        );
        let small = send_to("/small")
            .await
            .expect("the reply one byte under the cap");
        assert_eq!(small.body.len(), LAUNCH_REPLY_CAP - 1);
        // The parse reports nothing.
        assert_eq!(
            limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES),
            before + 1
        );
        handle.abort();

        // The bound and the id docs/limits' row names are the same pair, so
        // neither can be dropped without the other.
        assert_eq!(LAUNCH_REPLY_CAP, 64 * 1024);
        assert_eq!(
            ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES,
            "login.launch-reply-bytes"
        );
    }

    /// The recording seam's bound check: `settle` answers a programmed reply
    /// the way the streaming read does — one byte past the cap refuses and
    /// reports, and the cap itself parses, because the bound is `>` and not
    /// `>=`.
    #[tokio::test]
    async fn settle_refuses_one_byte_past_the_cap_and_parses_the_cap_itself() {
        let _serial = REPLY_CAP_SERIAL.lock().await;
        let before = limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES);
        assert!(matches!(
            settle(vec![b'x'; LAUNCH_REPLY_CAP + 1]),
            Err(LaunchError::ReplyLimit)
        ));
        assert_eq!(
            limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES),
            before + 1
        );
        assert_eq!(
            settle(vec![b'x'; LAUNCH_REPLY_CAP])
                .expect("the cap itself")
                .body
                .len(),
            LAUNCH_REPLY_CAP
        );
        assert_eq!(
            limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES),
            before + 1
        );
    }

    /// The production send's three failure shapes, each answered
    /// `LaunchError::Transport` — the error the caller's lenient reads turn
    /// into the error map — and none of them reporting: the reply-byte
    /// counter stands still across all three, because no body past a failed
    /// status head is ever read. `/refused` is the pin's own shape: 652's
    /// `EnsureSuccessStatusCode` throws into the `HttpRequestException`
    /// catch that logs nothing and answers the error map. `/truncated` is
    /// the streaming read's: the declared length short of the bytes the
    /// socket carries, the chunk read's error. `/reset` is the send's own:
    /// the socket dies before a status line. A dead status branch answers
    /// the empty body `Ok` here and reddens the first assertion.
    #[tokio::test]
    async fn the_failure_shapes_answer_transport_and_move_no_reply_counter() {
        let _serial = REPLY_CAP_SERIAL.lock().await;
        let (port, handle) = cap_region().await;
        let client = reqwest::Client::new();
        // A reference, because the closure runs three times and each run's
        // future would otherwise move the client out of its environment.
        let http = &client;
        let send_to = |path: &'static str| {
            let url = format!("http://127.0.0.1:{port}{path}");
            async move { send(http, LaunchMethod::Post, &url, b"{}", false, false).await }
        };
        let before = limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES);
        assert!(matches!(
            send_to("/refused").await,
            Err(LaunchError::Transport)
        ));
        assert!(matches!(
            send_to("/truncated").await,
            Err(LaunchError::Transport)
        ));
        assert!(matches!(
            send_to("/reset").await,
            Err(LaunchError::Transport)
        ));
        assert_eq!(
            limit_hits(ferroan_diag::LOGIN_LAUNCH_REPLY_BYTES),
            before,
            "no body past a failed status head is read"
        );
        handle.abort();
    }

    /// The connector's number recording: `fixtures/login/osd-numbers.json`,
    /// which `cargo xtask login generate` writes from the pin's shipped OSD
    /// package and `cargo xtask login verify` re-derives byte for byte. The
    /// table tests below take every expected value from this file and
    /// nowhere else; the tables the review's first pass asked to be made
    /// regenerable are the recording's own rows.
    fn osd_numbers() -> Value {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/login/osd-numbers.json");
        let text = std::fs::read_to_string(&path)
            .expect("the recording cargo xtask login generate writes");
        serde_json::from_str(&text).expect("osd-numbers.json is JSON")
    }

    /// A recorded value's text, in the round-trip form the oracle wrote.
    fn recorded(text: &str) -> f64 {
        text.parse().expect("the recording's own text")
    }

    /// The agreement a recorded value answers: the `NaN` word by class, the
    /// infinite words by class and sign, every finite value bit for bit.
    fn agrees(got: f64, want: f64) -> bool {
        if want.is_nan() {
            got.is_nan()
        } else if want.is_infinite() {
            got.is_infinite() && got.is_sign_negative() == want.is_sign_negative()
        } else {
            got.to_bits() == want.to_bits()
        }
    }

    /// The `AsString` spelling table of the pin's OSD package and the reader
    /// that feeds it, against the recording: every row's expected spelling is
    /// the shipped package's own `AsString` output for the row's own value —
    /// fixed notation for decimal exponents -4 through 16, `e+xx`/`e-xx`
    /// below that, `-0` keeping its sign — and the reader's rows are the
    /// package's own JSON parser's answers for the same members.
    #[test]
    fn the_real_spelling_is_the_probed_one_across_the_exponent_range() {
        let recording = osd_numbers();
        let rows = recording["real_string"]
            .as_array()
            .expect("the spelling rows");
        assert_eq!(rows.len(), 32, "the recording's own row count");
        for row in rows {
            let value = recorded(row["value"].as_str().expect("the row's value"));
            let spelling = row["spelling"].as_str().expect("the row's spelling");
            assert_eq!(
                dotnet_real_string(value),
                spelling,
                "the spelling of {value}"
            );
        }
        // The reader that feeds it: JSON number members, both arms.
        let readers = recording["json_reader"]
            .as_array()
            .expect("the reader rows");
        assert_eq!(readers.len(), 4, "the recording's own reader count");
        for row in readers {
            let text = row["text"].as_str().expect("the reader's text");
            let member = serde_json::from_str::<Value>(text).expect("the number member");
            let spelling = row["spelling"].as_str().expect("the row's spelling");
            assert_eq!(osd_string(&member), spelling, "the reader of {text}");
        }
    }

    /// The two parses' grammar, against the recording's forty-two rows: the
    /// version branch's `float.Parse` verdict at every text and its value at
    /// the width the branch consumes; the shared f64 grammar against the
    /// package's own `AsReal`; and [`osd_real`] over every row at the width
    /// the pin casts — the `NaN` word both answer, the `Infinity` words the
    /// recording's culture refuses in both, and the refusals' zeroes
    /// included. Every expected value here is the recording's own.
    #[test]
    fn the_number_parse_answers_the_probed_grammars() {
        let recording = osd_numbers();
        let rows = recording["number_parse"]
            .as_array()
            .expect("the parse rows");
        assert_eq!(rows.len(), 42, "the recording's own row count");
        for row in rows {
            let text = row["text"].as_str().expect("the row's text");
            let as_real_text = row["as_real"].as_str().expect("the row's AsReal");
            let as_real = recorded(as_real_text);
            let got = dotnet_number_parse(text);
            // 377-378: the version branch's own parse. Its verdict is the
            // grammar's verdict, and its value is what the branch consumes,
            // narrowed to the float it stores — where the pin's parse
            // overflows to infinity, the narrowing carries it there too.
            match row.get("float_parse_exception") {
                Some(exception) => assert!(
                    got.is_none(),
                    "[{text}] must not parse: the recording's {exception}"
                ),
                None => {
                    let want = recorded(row["float_parse"].as_str().expect("the row's parse"));
                    // The message formats, so the panic names the row:
                    // `expect` would print the braces as written.
                    let got =
                        got.unwrap_or_else(|| panic!("[{text}] parses where the recording parsed"));
                    assert!(
                        agrees(got as f32 as f64, want as f32 as f64),
                        "[{text}]: the branch consumes {got} where the pin's parse answered {want}"
                    );
                    // The shared f64 grammar: the package's own parse.
                    assert!(
                        agrees(got, as_real),
                        "[{text}]: the grammar answers {got} where the package's AsReal answered {as_real_text}"
                    );
                }
            }
            // osd_real over every row: the package's parse narrowed the way
            // the pin casts it, the Infinity words' refusals included.
            let real = osd_real(Some(&Value::String(text.to_string())));
            assert!(
                agrees(real as f64, as_real as f32 as f64),
                "[{text}]: osd_real answered {real} where the recording answers {as_real_text}"
            );
        }
    }

    /// The writer's spelling of a Real member, against the recording's
    /// nineteen `json_writer` rows: every row's expected text is the
    /// serializer's own member text for the row's own value — fixed notation
    /// through exponent 16, the upper-case `E` form past it, a `.0` on a bare
    /// text, and the specials as `Infinity.0` and `NaN.0`. The wiring is
    /// observed too, at the width the member holds: every row whose value
    /// survives `Osd::Real`'s float rides the same text through [`write_json`],
    /// so a writer arm answering anything else — Rust's `Display` above all —
    /// goes red here and not only at the function.
    #[test]
    fn the_writer_spells_reals_with_the_pins_number_rule() {
        let recording = osd_numbers();
        let rows = recording["json_writer"]
            .as_array()
            .expect("the writer rows");
        assert_eq!(rows.len(), 19, "the recording's own writer count");
        for row in rows {
            let value = recorded(row["value"].as_str().expect("the row's value"));
            let text = row["text"].as_str().expect("the row's text");
            assert_eq!(
                dotnet_json_real_string(value),
                text,
                "the writer's spelling of {value}"
            );
            // The writer arm at the member's own width.
            let member = value as f32;
            if f64::from(member) == value || (value.is_nan() && member.is_nan()) {
                let mut out = Vec::new();
                write_json(&mut out, &Osd::Real(member));
                assert_eq!(out, text.as_bytes(), "the writer's member for {value}");
            }
        }
    }

    /// The launch's two vector members' component rule, against the
    /// recording's `float_to_string` rows: every row's expected spelling is
    /// the runtime's own `float.ToString()` under the culture the pin
    /// installs — fixed notation through exponent 8, the upper-case `E` form
    /// with a two-digit exponent past it and below -4, `NaN` the word and
    /// the culture's infinite symbols — and every row's vector is the
    /// `Vector3.ToString()` compound, so the wiring is observed too:
    /// [`format_vec3`] at the member's own width rides the same text. A
    /// component spelled by Rust's `Display` — the digits agree inside the
    /// fixed band, and `0.00001` and `100000000000000000000` answer where
    /// the pin answers `1E-05` and `1E+20` — goes red here, and at the
    /// launch recording's `launch-uri-position-wire` case on the wire.
    #[test]
    fn the_float_spelling_is_the_probed_one_across_the_band() {
        let recording = osd_numbers();
        let rows = recording["float_to_string"]
            .as_array()
            .expect("the float rows");
        assert_eq!(rows.len(), 46, "the recording's own float count");
        for row in rows {
            let text = row["value"].as_str().expect("the row's value");
            let spelling = row["spelling"].as_str().expect("the row's spelling");
            let vector = row["vector"].as_str().expect("the row's vector");
            let value: f32 = text.parse().expect("the recording's own float text");
            assert_eq!(
                dotnet_float_to_string(value),
                spelling,
                "the float rule's spelling of {text}"
            );
            // The compound at the member's own width: the pin's
            // Vector3.ToString() over the value and two zeros.
            assert_eq!(
                format_vec3(Vector3 {
                    x: value,
                    y: 0.0,
                    z: 0.0
                }),
                vector,
                "the compound for {text}"
            );
        }
    }

    /// The read helpers' grammar on the wire's own member forms, against
    /// the recording's rows: every JSON form the launch's answers carry —
    /// the two `success` reads (133/138/146/153, 342/360), the
    /// `carried_riders` capability (`EntityTransferContext.cs` 64-70's
    /// `ReadAnswer`, called at 349 and 355) and the version members
    /// (364-381) — through [`osd_bool`], [`osd_string`] and [`osd_real`],
    /// each expected value the shipped package's own answer for the member
    /// its parser produces on the form. The content arm is what the rows
    /// tell apart: a one-member map or array answers `true` where the
    /// `Unknown` and the empty containers answer false, so a port refusing
    /// every container goes red on `{"a":1}` and `["x"]`. The wire's empty
    /// string parses to the package's `Unknown`, and the port's empty-text
    /// arm answers the same three values, so the form difference is not
    /// observable through the reads.
    #[test]
    fn the_member_reads_are_the_probed_ones_on_every_wire_form() {
        let recording = osd_numbers();
        let rows = recording["member_reads"]
            .as_array()
            .expect("the member-read rows");
        assert_eq!(rows.len(), 20, "the recording's own row count");
        for row in rows {
            let text = row["text"].as_str().expect("the row's text");
            let parsed = serde_json::from_str::<Value>(&format!("{{\"m\": {text}}}"))
                .expect("the member form");
            let member = parsed.get("m").expect("the member");
            let want_bool = row["bool"].as_bool().expect("the row's AsBoolean");
            assert_eq!(osd_bool(member), want_bool, "the bool read of {text}");
            let want_string = row["string"].as_str().expect("the row's AsString");
            assert_eq!(osd_string(member), want_string, "the string read of {text}");
            match row.get("real_exception") {
                // The package's AsReal throwing is the connector's catch's
                // business, not a value the reads answer; no recorded row
                // throws, and the arm fails loudly if a regeneration ever
                // produces one.
                Some(exception) => panic!(
                    "[{text}]: the package's AsReal throws ({exception}) where the port answers a value"
                ),
                None => {
                    let want = recorded(row["real"].as_str().expect("the row's AsReal"));
                    // The connector casts the answer to the float it stores,
                    // so the comparison runs at the width the cast carries.
                    let got = osd_real(Some(member));
                    assert!(
                        agrees(got as f64, want as f32 as f64),
                        "[{text}]: osd_real answered {got} where the package's AsReal answered {want}"
                    );
                }
            }
        }
    }
}
