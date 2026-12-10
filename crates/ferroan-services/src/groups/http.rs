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
// Copyright (c) 2026 Ferroan contributors
//
// Ported to Rust for Ferroan from
//   Addons/OpenSim.Addons.Groups/Remote/GroupsServiceRobustConnector.cs
//     151-166 and 180-189 (ProcessRequest), 196-251 (Dispatch),
//     297-328 (GETGROUP), 389-444 (GETMEMBERSHIP), 446-479 (GETGROUPMEMBERS),
//     533-559 (GETBANS), 580-611 (GETGROUPROLES), 613-644 (GETROLEMEMBERS),
//     676-708 (GETAGENTROLES), 861-900 (GETNOTICES), 902-926 (FINDGROUPS),
//     931-943 (NullResult, FailureResult)
//   Two parts of ProcessRequest 141-189 are not ported, and
//     docs/found/Q33d.md records both: the SecretKey gate at 143-149, which no
//     P1.10 row names and which Q33f's key-conditional notifier sits beside,
//     and the change-notifier branch at 168-179, whose nine methods are all
//     writes (P1.10e) and whose notifier is Q33f's.
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Source/OpenSim.Server.Base/ServerUtils.cs 293-353 (ParseQueryString)
//   and 417-458 (BuildXmlResponse) are a reference, not a ported source:
//   no code is copied from them, `ferroan-http` already ports both
//   (crates/ferroan-http/src/query.rs and crates/ferroan-http/src/xml.rs),
//   and this file calls those two.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `POST /groups`: the Groups V2 Robust connector's read half.

use std::sync::OnceLock;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use ferroan_http::{Field, FieldMap, build_xml_response, parse_query_string};
use uuid::Uuid;

use super::service::{GroupsError, GroupsService};
use super::wire;

/// `groups.request-bytes`: the whole `POST /groups` body. The pin reads it with
/// a `StreamReader` and no cap.
pub const REQUEST_BYTES: usize = 1024 * 1024;

/// `groups.query-bytes`: the `FINDGROUPS` `Query` text. The pin passes it to a
/// bound `LIKE` parameter with no cap.
pub const QUERY_BYTES: usize = 8192;

/// The content type of every reply this file sends.
/// `GroupsServicePostHandler` does not override `ContentType`, so the server's
/// default stands: `BaseRequestHandler.cs` 36-39 answers `application/xml`, and
/// `BaseHttpServer.cs` 729 sets it on the response before `Handle` runs. The
/// pin's own 403 for a missing `[Groups] SecretKey` (143-149) keeps it for the
/// same reason; there is no 403 here, because that gate is not implemented and
/// `docs/found/Q33d.md` records the divergence.
const CONTENT_TYPE: &str = "application/xml";

#[derive(Clone)]
pub struct GroupsHttp {
    service: std::sync::Arc<GroupsService>,
}

/// The handler threw, or the store refused: `Dispatch` catches the exception
/// and answers [`failure`], as `GroupsServiceRobustConnector.cs` 245-250 does.
struct Thrown;

impl From<GroupsError> for Thrown {
    fn from(error: GroupsError) -> Self {
        tracing::debug!("groups handler: {error}");
        Thrown
    }
}

type Handled = Result<FieldMap, Thrown>;

impl GroupsHttp {
    pub fn new(service: GroupsService) -> Self {
        Self {
            service: std::sync::Arc::new(service),
        }
    }

    pub fn service(&self) -> &GroupsService {
        &self.service
    }

    pub fn pool_occupancy(&self) -> (u32, u32) {
        self.service.pool_occupancy()
    }

    /// Close both pools the service opened (see [`GroupsService::close`]).
    pub async fn close(&self) {
        self.service.close().await;
    }

    pub fn into_router(self) -> Router {
        Router::new()
            .route("/groups", axum::routing::post(post_groups))
            .with_state(self)
    }
}

async fn post_groups(State(http): State<GroupsHttp>, body: Body) -> axum::response::Response {
    // The bound gates the copy: `to_bytes` stops at the cap, so an oversized
    // body never becomes a String.
    let Ok(bytes) = axum::body::to_bytes(body, REQUEST_BYTES).await else {
        ferroan_diag::refuse(
            ferroan_diag::GROUPS_REQUEST_BYTES,
            ferroan_diag::Kind::Hard,
            REQUEST_BYTES as u64,
            (REQUEST_BYTES + 1) as u64,
            "groups",
        );
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    // `StreamReader` drops a UTF-8 byte order mark, and the body is trimmed.
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes));
    let reply = match parse_query_string(text.trim()) {
        Ok(request) => dispatch(&http.service, &request).await,
        Err(_) => Err(Thrown),
    };
    let bytes = match reply {
        Ok(fields) => build_xml_response(&fields)
            .map(String::into_bytes)
            .unwrap_or_else(|_| failure()),
        Err(Thrown) => failure(),
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, CONTENT_TYPE)],
        bytes,
    )
        .into_response()
}

/// `FailureResult()` (937-943): the failure document, built once.
fn failure() -> Vec<u8> {
    static DOCUMENT: OnceLock<Vec<u8>> = OnceLock::new();
    DOCUMENT
        .get_or_init(|| {
            build_xml_response(&null_result("Unknown method"))
                .map(String::into_bytes)
                .unwrap_or_default()
        })
        .clone()
}

/// `NullResult(result, reason)` (931-935).
fn null_result(reason: &str) -> FieldMap {
    FieldMap::from_iter([
        ("RESULT".to_string(), Field::Str("NULL".to_string())),
        ("REASON".to_string(), Field::Str(reason.to_string())),
    ])
}

/// One record under `RESULT`.
fn result(fields: FieldMap) -> FieldMap {
    FieldMap::from_iter([("RESULT".to_string(), Field::Map(fields))])
}

/// `dict["m-" + i++]`, the numbered list a handler answers.
fn numbered(prefix: &str, records: Vec<FieldMap>) -> FieldMap {
    let mut dict = FieldMap::new();
    for (index, record) in records.into_iter().enumerate() {
        dict.insert(wire::numbered(prefix, index), Field::Map(record));
    }
    dict
}

/// `Dispatch` (196-251): the method switch. The write methods
/// (`PUTGROUP`, `ADDAGENTTOGROUP`, `REMOVEAGENTFROMGROUP`, `PUTROLE`,
/// `REMOVEROLE`, `AGENTROLE`, `SETACTIVE`, `UPDATEMEMBERSHIP`, `INVITE`,
/// `ADDNOTICE`, `BAN`) are P1.10e, Q33e; until then they reach the fall-through
/// at 243-250 and answer the failure document, as an unknown method does.
async fn dispatch(service: &GroupsService, request: &FieldMap) -> Handled {
    let method = match request.get("METHOD") {
        Some(field) => form_text(field),
        // `if (!request.ContainsKey("METHOD")) return FailureResult();` (165-166)
        None => return Err(Thrown),
    };
    match method.as_str() {
        "GETGROUP" => get_group(service, request).await,
        "GETMEMBERSHIP" => get_membership(service, request).await,
        "GETGROUPMEMBERS" => get_group_members(service, request).await,
        "GETBANS" => get_bans(service, request).await,
        "GETGROUPROLES" => get_group_roles(service, request).await,
        "GETROLEMEMBERS" => get_role_members(service, request).await,
        "GETAGENTROLES" => get_agent_roles(service, request).await,
        "GETNOTICES" => get_notices(service, request).await,
        "FINDGROUPS" => find_groups(service, request).await,
        _ => {
            tracing::debug!("[GROUPS HANDLER]: unknown method request: {method}");
            Err(Thrown)
        }
    }
}

/// `GETGROUP` (297-328). The pin reads `RequestingAgentID` for presence and
/// then calls `.ToString()` on it (301-305), which no value from
/// `ParseQueryString` can make throw; `GetGroupRecord` ignores the text
/// (`GroupsService.cs` 250-262), so only the presence test is observable.
async fn get_group(service: &GroupsService, request: &FieldMap) -> Handled {
    if present(request, "RequestingAgentID").is_none() {
        return Ok(null_result("Bad network data"));
    }
    let mut record = None;
    if let Some(value) = present(request, "GroupID") {
        let group_id = parse_id(&form_text(value))?;
        record = service.group_by_id(group_id).await?;
    } else if let Some(value) = present(request, "Name") {
        record = service.group_by_name(&form_text(value)).await?;
    }
    match record {
        None => Ok(null_result("Group not found")),
        Some(record) => Ok(result(wire::group_record(&record))),
    }
}

/// `GETMEMBERSHIP` (389-444). The pin tests `RequestingAgentID` and `AgentID`
/// together (393) and reads `RequestingAgentID` at 401, which
/// `GetAgentActiveMembership`, `GetAgentGroupMembership` and
/// `GetAgentGroupMemberships` all ignore, so only the presence test is
/// observable. `ALL` is a presence test too, not a value (402).
async fn get_membership(service: &GroupsService, request: &FieldMap) -> Handled {
    let (Some(_requesting), Some(agent)) = (
        present(request, "RequestingAgentID"),
        present(request, "AgentID"),
    ) else {
        return Ok(null_result("Bad network data"));
    };
    let agent = form_text(agent);
    let mut group_id = Uuid::nil();
    if let Some(value) = present(request, "GroupID") {
        group_id = parse_id(&form_text(value))?;
    }
    // `bool all = request.ContainsKey("ALL");` — presence only, not the value.
    if present(request, "ALL").is_none() {
        let membership = if group_id.is_nil() {
            service.active_membership(&agent).await?
        } else {
            service.membership(&agent, group_id).await?
        };
        return Ok(match membership {
            None => null_result("No such membership"),
            Some(record) => result(wire::membership_record(&record)),
        });
    }
    let memberships = service.memberships(&agent).await?;
    if memberships.is_empty() {
        return Ok(null_result("No memberships"));
    }
    let records: Vec<FieldMap> = memberships.iter().map(wire::membership_record).collect();
    Ok(result(numbered("m-", records)))
}

/// `GETGROUPMEMBERS` (446-479).
async fn get_group_members(service: &GroupsService, request: &FieldMap) -> Handled {
    let Some((requesting, group_id)) = group_and_requester(request)? else {
        return Ok(null_result("Bad network data"));
    };
    let members = service.group_members(&requesting, group_id).await?;
    if members.is_empty() {
        return Ok(null_result("No members"));
    }
    let records: Vec<FieldMap> = members.iter().map(wire::members_record).collect();
    Ok(result(numbered("m-", records)))
}

/// `GETBANS` (533-559). Unlike the others it tests only for null, so a group
/// with no ban answers `RESULT` `OK` and an empty `BANS` list.
async fn get_bans(service: &GroupsService, request: &FieldMap) -> Handled {
    let Some(requesting) = present(request, "RequestingAgentID") else {
        return Ok(null_result("Bad network data"));
    };
    let Some(group) = present(request, "GroupID") else {
        return Ok(null_result("Bad network data"));
    };
    let bans = service
        .group_bans(&form_text(requesting), parse_id(&form_text(group))?)
        .await?;
    let Some(bans) = bans else {
        return Ok(null_result("Insufficient permission"));
    };
    let records: Vec<FieldMap> = bans.iter().map(wire::ban_record).collect();
    Ok(FieldMap::from_iter([
        ("RESULT".to_string(), Field::Str("OK".to_string())),
        ("BANS".to_string(), Field::Map(numbered("b-", records))),
    ]))
}

/// `GETGROUPROLES` (580-611). The empty answer's reason is the pin's own
/// `"No members"`, a copy of the members handler's.
async fn get_group_roles(service: &GroupsService, request: &FieldMap) -> Handled {
    let Some((_requesting, group_id)) = group_and_requester(request)? else {
        return Ok(null_result("Bad network data"));
    };
    let roles = service.group_roles(group_id).await?;
    if roles.is_empty() {
        return Ok(null_result("No members"));
    }
    let records: Vec<FieldMap> = roles.iter().map(wire::roles_record).collect();
    Ok(result(numbered("r-", records)))
}

/// `GETROLEMEMBERS` (613-644).
async fn get_role_members(service: &GroupsService, request: &FieldMap) -> Handled {
    let Some((requesting, group_id)) = group_and_requester(request)? else {
        return Ok(null_result("Bad network data"));
    };
    let members = service.group_role_members(&requesting, group_id).await?;
    if members.is_empty() {
        return Ok(null_result("No members"));
    }
    let records: Vec<FieldMap> = members.iter().map(wire::role_members_record).collect();
    Ok(result(numbered("rm-", records)))
}

/// `GETAGENTROLES` (676-708). `GetAgentGroupRoles` ignores
/// `RequestingAgentID` (`GroupsService.cs` 699-724), so the pin's read of it at
/// 686 is not observable.
async fn get_agent_roles(service: &GroupsService, request: &FieldMap) -> Handled {
    let (Some(_requesting), Some(group), Some(agent)) = (
        present(request, "RequestingAgentID"),
        present(request, "GroupID"),
        present(request, "AgentID"),
    ) else {
        return Ok(null_result("Bad network data"));
    };
    let roles = service
        .agent_roles(&form_text(agent), parse_id(&form_text(group))?)
        .await?;
    if roles.is_empty() {
        return Ok(null_result("No members"));
    }
    let records: Vec<FieldMap> = roles.iter().map(wire::roles_record).collect();
    Ok(result(numbered("r-", records)))
}

/// `GETNOTICES` (861-900): one notice by id, or every notice of a group.
/// `NoticeID` is tested before `GroupID` (869, 878). Both service reads ignore
/// `RequestingAgentID` (`GroupsService.cs` 897-922), so the pin's reads of it
/// are not observable.
async fn get_notices(service: &GroupsService, request: &FieldMap) -> Handled {
    if present(request, "RequestingAgentID").is_none() {
        return Ok(null_result("Bad network data"));
    }
    if let Some(value) = present(request, "NoticeID") {
        let notice = service.notice(parse_id(&form_text(value))?).await?;
        return Ok(match notice {
            None => null_result("NO such notice"),
            Some(info) => result(wire::notice_info(&info)),
        });
    }
    if let Some(value) = present(request, "GroupID") {
        let notices = service.notices(parse_id(&form_text(value))?).await?;
        if notices.is_empty() {
            return Ok(null_result("No notices"));
        }
        let records: Vec<FieldMap> = notices.iter().map(wire::notice_record).collect();
        return Ok(result(numbered("n-", records)));
    }
    Ok(null_result("Bad OP in request"))
}

/// `FINDGROUPS` (902-926). The C# has no `else` after its
/// `NullResult(result, "Bad network data")` at 907, so the handler falls
/// through to `FindGroups`, whose `request["Query"]` throws for the missing key
/// and `Dispatch` answers the failure document. A missing `RequestingAgentID`
/// or a missing `Query` therefore answers `Unknown method`, never
/// `Bad network data`; both reads below throw, and the discarded
/// `NullResult` is unobservable because `FailureResult` builds a new document.
async fn find_groups(service: &GroupsService, request: &FieldMap) -> Handled {
    let Some(requesting) = present(request, "RequestingAgentID") else {
        return Err(Thrown);
    };
    let Some(query) = present(request, "Query") else {
        return Err(Thrown);
    };
    let _ = form_text(requesting);
    let query = form_text(query);
    let bytes = query.len();
    if bytes > QUERY_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::GROUPS_QUERY_BYTES,
            ferroan_diag::Kind::Hard,
            QUERY_BYTES as u64,
            bytes as u64,
            "groups",
        );
        return Err(Thrown);
    }
    let hits = service.find_groups(&query).await?;
    if hits.is_empty() {
        return Ok(null_result("No hits"));
    }
    let records: Vec<FieldMap> = hits.iter().map(wire::find_hit).collect();
    Ok(result(numbered("n-", records)))
}

/// The two keys `GETGROUPMEMBERS`, `GETGROUPROLES` and `GETROLEMEMBERS` all
/// test first, and the id they parse: `request["RequestingAgentID"].ToString()`
/// and `new UUID(request["GroupID"].ToString())`. `None` is the pin's
/// `"Bad network data"`; a `GroupID` that is not an id throws instead.
fn group_and_requester(request: &FieldMap) -> Result<Option<(String, Uuid)>, Thrown> {
    let (Some(requesting), Some(group)) = (
        present(request, "RequestingAgentID"),
        present(request, "GroupID"),
    ) else {
        return Ok(None);
    };
    Ok(Some((form_text(requesting), parse_id(&form_text(group))?)))
}

/// `request.ContainsKey(key)`, which is what every handler tests first.
fn present<'a>(request: &'a FieldMap, key: &str) -> Option<&'a Field> {
    request.get(key)
}

/// `request[key].ToString()` for a value `ParseQueryString` can store. A list
/// or a nested map answers .NET's type name, which no id, integer or boolean
/// accepts, so the C# throws on it and this refuses it the same way.
fn form_text(field: &Field) -> String {
    match field {
        Field::Str(text) => text.clone(),
        Field::Bool(true) => "True".to_string(),
        Field::Bool(false) => "False".to_string(),
        Field::Int(number) => number.to_string(),
        Field::Uuid(text) => text.clone(),
        Field::List(_) => "System.Collections.Generic.List`1[System.String]".to_string(),
        Field::Map(_) => {
            "System.Collections.Generic.Dictionary`2[System.String,System.Object]".to_string()
        }
        Field::Null => String::new(),
    }
}

/// `new UUID(request[key].ToString())`, which throws on text the constructor
/// refuses. That acceptance is [`super::model::omv_uuid_ctor`]'s, and it is
/// wider than `UUID.TryParse`'s: a leading id with trailing text constructs, so
/// `…00000000000ax`, `…00000000000a%0A` and the Hypergrid UUI form
/// `…00000000000a;http://grid/;Name` all reach the record, and
/// `fixtures/groups/service.json` records each one against the pin.
fn parse_id(text: &str) -> Result<Uuid, Thrown> {
    super::model::omv_uuid_ctor(text).map_err(|_| {
        tracing::debug!("[GROUPS HANDLER]: an id in the request is not a UUID");
        Thrown
    })
}
