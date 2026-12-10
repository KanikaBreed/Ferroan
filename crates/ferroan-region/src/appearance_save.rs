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
//   Source/OpenSim.Region.CoreModules/Avatar/AvatarFactory/AvatarFactoryModule.cs
//     (SaveAppearance 884, SetAppearanceAssets 940)
//   Source/OpenSim.Services.Connectors/Avatar/AvatarServicesConnector.cs
//     (SetAppearance 93, SetAvatar 142, the `setavatar` form)
//   Source/OpenSim.Services.Interfaces/IAvatarService.cs (AvatarData 139,
//     ToKeyValuePairs, ToAvatarAppearance)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//     (AvatarFactoryModule.cs, AvatarServicesConnector.cs, IAvatarService.cs
//      and AvatarServerPostHandler.cs — the reply forms the tests below
//      drive — are byte-identical at Pin10 7dbaf74dd6, verified 9 December
//      2026; the connector's `setavatar`/`getavatar` forms and the reply
//      acceptance are observed at Pin10 by fixtures/avatar/connector.json,
//      recorded by `cargo xtask avatar connector-generate`)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's appearance save worker (Q52, P2.3c2).
//!
//! One task drains the save channel the frame's appearance timer fills, the way
//! `take_drive` drains the copy channel. Each job is one agent's deferred row
//! write (`SaveAppearance`): the worker re-reads the stored appearance
//! (`getavatar`), replaces its visual parameters and height with the look's
//! values when the save fired, and writes the row back through `setavatar`
//! (`AvatarServicesConnector.SetAvatar`'s form).
//!
//! C# resolves the `ScenePresence` when the timer fires and saves the appearance
//! it holds, resolving each worn item's asset id through the inventory service
//! first (`SetAppearanceAssets`). Ferroan keeps no per-agent record, so it reads
//! the stored row at save time instead; for the default wearable set the
//! inventory resolution changes nothing, and the row it writes is the row C#
//! writes. The two flows part company when the presence's outfit differs from
//! the stored row — an agent who changed outfit on a C# region and teleported
//! here — and D171 records that gap and the rest of the appearance path's
//! unported pin behaviour. A failed read or write is logged and the worker keeps
//! draining, as C# ignores the `SetAppearance` result. Shutdown abandons a write
//! in flight, as it abandons a take copy.

use ferroan_http::{Field, FieldMap};
use ferroan_scene::set_appearance::AppearanceSave;
use ferroan_services::avatar::{AvatarAppearance, AvatarData};
use ferroan_services::parse_i32;

use crate::grid::{GridError, service_fields, service_form};

/// One save job that could not be written. The worker logs it and continues.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error(transparent)]
    Http(#[from] GridError),
    #[error("avatar service reply has no appearance record")]
    Record,
    #[error("avatar service refused the row")]
    Refused,
}

/// Spawn the save worker. It drains `inbox` until the frame drops its sender,
/// then stops.
pub fn spawn(
    inbox: tokio::sync::mpsc::Receiver<AppearanceSave>,
    uri: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move { run(inbox, uri).await })
}

async fn run(mut inbox: tokio::sync::mpsc::Receiver<AppearanceSave>, uri: String) {
    while let Some(job) = inbox.recv().await {
        if let Err(error) = save(&uri, &job).await {
            tracing::warn!("ferroan-region: appearance save for {}: {error}", job.agent);
        }
    }
}

/// `SaveAppearance` for one agent: read the stored row, apply the change, write
/// it back. The endpoint is the same `/avatar` the login `getavatar` uses.
async fn save(uri: &str, job: &AppearanceSave) -> Result<(), SaveError> {
    let endpoint = format!("{}/avatar", uri.trim_end_matches('/'));
    let mut appearance = stored(&endpoint, job.agent).await?;
    appearance.visual_params = job.visual_params.clone();
    appearance.height = job.height;
    let data = AvatarData::from_appearance(&appearance).map_err(|_| SaveError::Record)?;
    let mut fields = service_fields("setavatar");
    fields.insert("UserID".into(), Field::Str(job.agent.to_string()));
    fields.insert(
        "AvatarType".into(),
        Field::Str(data.avatar_type.to_string()),
    );
    for (name, value) in &data.fields {
        fields.insert(name.clone(), Field::Str(value.clone()));
    }
    let reply = service_form(&endpoint, &fields).await?;
    // The connector's own acceptance (`AvatarServicesConnector.SetAvatar`):
    // the reply's `result` equals `success` ignoring case. A missing field, an
    // empty reply or a transport failure returns false there, and each is
    // `Refused` here for the worker to log. The handler's forms are
    // `<result>Success</result>` / `<result>Failure</result>`
    // (`AvatarServerPostHandler`'s `SuccessResult`/`FailureResult`); the tests
    // below drive both over a stub endpoint.
    match reply.get("result") {
        Some(Field::Str(result)) if result.eq_ignore_ascii_case("success") => Ok(()),
        _ => Err(SaveError::Refused),
    }
}

/// `GetAvatar` (`AvatarServicesConnector.GetAvatar`) read back as the appearance
/// record, so the write replaces only the visual parameters and height.
async fn stored(endpoint: &str, agent: uuid::Uuid) -> Result<AvatarAppearance, SaveError> {
    let mut fields = service_fields("getavatar");
    fields.insert("UserID".into(), Field::Str(agent.to_string()));
    let reply = service_form(endpoint, &fields).await?;
    record(&reply)
}

/// The `result` map of a `getavatar` reply, through the avatar service's own
/// reader so the row Ferroan writes is the row the service stores.
fn record(reply: &FieldMap) -> Result<AvatarAppearance, SaveError> {
    let Some(Field::Map(data)) = reply.get("result") else {
        return Err(SaveError::Record);
    };
    // The reply is outside input, and the pinned handler always carries the
    // field: `AvatarServerPostHandler.GetAvatar` (114) puts
    // `avatar.ToKeyValuePairs()` in the `result` element, and
    // `ToKeyValuePairs` (`IAvatarService.cs` 182) writes `AvatarType`
    // unconditionally — the capture's stored replies carry
    // `<AvatarType>1</AvatarType>`. C#'s own reader is lenient (165–166:
    // an absent field keeps the default, an unparseable value is zeroed by
    // `Int32.TryParse`), but C# never writes a read-back `AvatarType` — its
    // writer builds from the appearance and sets 1 (215) — so no pinned
    // behaviour backs a default here, and writing one back would corrupt the
    // stored row. A missing or unparseable `AvatarType` therefore fails the
    // save (`SaveError::Record`, which `run` logs). The parse is the pin's
    // `Int32.TryParse` itself (`ferroan_services::parse_i32`): it strips the
    // edges .NET's integer parsers strip — the whitespace U+0009 through
    // U+000D and U+0020, then trailing NULs, then the whitespace again — and
    // no others, so a value padded with the Unicode whitespace .NET refuses
    // (`char::is_whitespace` counts it, the parsers do not) fails the save
    // rather than being trimmed and written back.
    let avatar_type = match data.get("AvatarType") {
        Some(field) => parse_i32(&field_text(field)?).ok_or(SaveError::Record)?,
        None => return Err(SaveError::Record),
    };
    let mut fields = Vec::with_capacity(data.len());
    for (name, field) in data {
        if name == "AvatarType" {
            continue;
        }
        fields.push((name.clone(), field_text(field)?));
    }
    let data = AvatarData {
        avatar_type,
        fields,
    };
    data.to_appearance()
        .map_err(|_| SaveError::Record)?
        .ok_or(SaveError::Record)
}

fn field_text(field: &Field) -> Result<String, SaveError> {
    match field {
        Field::Str(text) => Ok(text.clone()),
        Field::Int(number) => Ok(number.to_string()),
        Field::Uuid(text) => Ok(text.clone()),
        _ => Err(SaveError::Record),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `result` map a `getavatar` reply carries is read back as the
    /// record. A constructed reply: the two wearable rows carry the pinned
    /// `DEFAULT_BODY_ITEM`/`DEFAULT_SKIN_ITEM` pairs (`AvatarWearable.cs`
    /// 78–85), and the `VisualParams` list is a short synthetic one — the
    /// pinned default (`SetDefaultParams`) is the long array
    /// `ferroan_types::DEFAULT_VISUAL_PARAMS` carries, which the
    /// connector-capture test in `fixtures/avatar/connector.json` exercises
    /// for real.
    #[test]
    fn a_getavatar_reply_reads_as_the_stored_record() {
        let reply: FieldMap = FieldMap::from([(
            "result".into(),
            Field::Map(FieldMap::from_iter([
                ("AvatarType".into(), Field::Str("1".into())),
                ("Serial".into(), Field::Str("0".into())),
                ("AvatarHeight".into(), Field::Str("1.9".into())),
                (
                    "VisualParams".into(),
                    Field::Str("128,128,128,64,32,16,8,4,2,1,0,0,0,0,0,0,0,0,0,0,0".into()),
                ),
                (
                    "Wearable 0:0".into(),
                    Field::Str(
                        "66c41e39-38f9-f75a-024e-585989bfaba9:66c41e39-38f9-f75a-024e-585989bfab73"
                            .into(),
                    ),
                ),
            ])),
        )]);
        let appearance = record(&reply).unwrap();
        assert_eq!(appearance.serial, 0);
        assert_eq!(appearance.height, 1.9);
        assert_eq!(appearance.wearables[0].items().len(), 1);
        assert!(!appearance.visual_params.is_empty());
    }

    /// A reply with no `result` map, one the service cannot read, or a row
    /// whose `AvatarType` is unparseable or absent is a record error the
    /// worker logs; it never panics on the reply, and it never writes a
    /// default `AvatarType` back into the stored row.
    #[test]
    fn a_malformed_reply_is_a_record_error() {
        let empty: FieldMap = FieldMap::new();
        assert!(matches!(record(&empty), Err(SaveError::Record)));
        let null: FieldMap = FieldMap::from([("result".into(), Field::Null)]);
        assert!(matches!(record(&null), Err(SaveError::Record)));
        let row = |avatar_type: Option<Field>| {
            let mut data = FieldMap::from([
                ("Serial".into(), Field::Str("0".into())),
                ("AvatarHeight".into(), Field::Str("1.9".into())),
            ]);
            if let Some(field) = avatar_type {
                data.insert("AvatarType".into(), field);
            }
            FieldMap::from([("result".into(), Field::Map(data))])
        };
        assert!(matches!(
            record(&row(Some(Field::Str("one".into())))),
            Err(SaveError::Record)
        ));
        assert!(matches!(record(&row(None)), Err(SaveError::Record)));
    }

    /// The pin's `Int32.TryParse` edges decide what counts as unparseable:
    /// the ASCII-space padding and the trailing NUL parse here as they parse
    /// there (probed on .NET 10, `crates/ferroan-services/src/dotnet.rs`),
    /// and a value padded with the Unicode whitespace .NET's integer parsers
    /// refuse fails the save instead of being trimmed and written back.
    #[test]
    fn the_avatar_type_parse_uses_the_pinned_int32_edges() {
        let reply = |avatar_type: &str| -> FieldMap {
            FieldMap::from([(
                "result".into(),
                Field::Map(FieldMap::from_iter([
                    ("AvatarType".into(), Field::Str(avatar_type.to_owned())),
                    ("Serial".into(), Field::Str("0".into())),
                ])),
            )])
        };
        for ok in [" 1 ", "\t1\r\n", "1\0", "0001"] {
            assert!(
                matches!(record(&reply(ok)), Ok(_)),
                "{ok:?}: the pin parses it, so the save must continue"
            );
        }
        for refused in ["1\u{a0}", "\u{a0}1", "1\u{200b}", "\0 1", "1,024"] {
            assert!(
                matches!(record(&reply(refused)), Err(SaveError::Record)),
                "{refused:?}: the pin refuses it, so the save must fail"
            );
        }
    }

    use std::sync::{Arc, Mutex};

    /// The two `setavatar` reply forms the pinned handler writes:
    /// `AvatarServerPostHandler.SuccessResult` (224) and `FailureResult` (246),
    /// both `Util.DocToBytes` of a `<ServerResponse><result>…</result>` document
    /// — the same bytes `ferroan-services`' `griduser::wire` SUCCESS_XML and
    /// FAILURE_XML carry. The connector accepts only `result` equal to `success`
    /// ignoring case (AvatarServicesConnector.cs 170), so `Success` passes and
    /// `Failure` does not.
    const SUCCESS_XML: &str =
        "<?xml version=\"1.0\"?>\n<ServerResponse>\n  <result>Success</result>\n</ServerResponse>";
    const FAILURE_XML: &str =
        "<?xml version=\"1.0\"?>\n<ServerResponse>\n  <result>Failure</result>\n</ServerResponse>";

    /// The agents the stub answers for: the write succeeds, the write is
    /// refused, the write carries no `result` field, the read carries no
    /// record, and the read carries an unreadable `AvatarType`.
    const WRITTEN: u128 = 101;
    const REFUSED: u128 = 102;
    const RESULTLESS: u128 = 103;
    const UNREADABLE: u128 = 104;
    const BAD_TYPE: u128 = 105;

    /// A constructed stored row the stub reads back for the failure-path
    /// tests, in the wire form the pinned C# writes:
    /// `AvatarServerPostHandler.GetAvatar` puts `avatar.ToKeyValuePairs()` in
    /// a `result` element typed `List`, and `ServerUtils.BuildXmlData` (441)
    /// encodes every element name with `XmlConvert.EncodeLocalName`, so the
    /// space and colon of `Wearable 0:0` travel as `_x0020_` and `_x003a_` —
    /// the escaping `parse_xml_response` decodes back. Its row content is
    /// synthetic; the pinned-form test serves the capture's `stored_reply`
    /// instead, and `fixtures/avatar/connector.json` is the reference for the
    /// row's real shape.
    const STORED_XML: &str = concat!(
        "<?xml version=\"1.0\"?><ServerResponse><result type=\"List\">",
        "<AvatarType>1</AvatarType><Serial>0</Serial><AvatarHeight>1.9</AvatarHeight>",
        "<VisualParams>128,128,128,64,32,16,8,4,2,1,0,0,0,0,0,0,0,0,0,0,0</VisualParams>",
        "<Wearable_x0020_0_x003a_0>66c41e39-38f9-f75a-024e-585989bfaba9:66c41e39-38f9-f75a-024e-585989bfab73</Wearable_x0020_0_x003a_0>",
        "<Wearable_x0020_1_x003a_0>77c41e39-38f9-f75a-024e-585989bfabc9:77c41e39-38f9-f75a-024e-585989bbabbb</Wearable_x0020_1_x003a_0>",
        "</result></ServerResponse>"
    );

    /// A reply with no `result` field: the connector logs "does not contain
    /// result field" and returns false (AvatarServicesConnector.cs 168..177).
    const NO_RESULT_XML: &str =
        "<?xml version=\"1.0\"?><ServerResponse><note>1</note></ServerResponse>";

    /// The stub `/avatar` endpoint's state.
    #[derive(Default)]
    struct Stub {
        /// The `setavatar` forms received, decoded, in arrival order.
        posts: Vec<Vec<(String, String)>>,
        /// The `getavatar` forms received, decoded, in arrival order.
        reads: Vec<Vec<(String, String)>>,
        /// The agents whose `setavatar` reply is the failure form.
        refuse: Vec<String>,
        /// The agents whose `setavatar` reply carries no `result` field.
        resultless: Vec<String>,
        /// The agents whose `getavatar` reply carries no record.
        unreadable: Vec<String>,
        /// The `getavatar` reply the pinned-form test serves instead of
        /// `STORED_XML`: the capture's `stored_reply`.
        stored_reply: Option<String>,
        /// The `setavatar` reply it serves instead of the built-in forms: the
        /// capture's `write_reply`.
        write_reply: Option<String>,
    }

    /// A stub avatar service on loopback. `getavatar` reads back
    /// `STORED_XML` (or the `stored_reply` override the pinned-form test
    /// supplies), except for an `unreadable` agent. `setavatar` is recorded —
    /// with its form — and answered with the pinned reply forms,
    /// `SUCCESS_XML`/`FAILURE_XML` (or the `write_reply` override), the
    /// `Util.DocToBytes` of `<result>Success</result>` / `<result>Failure</result>`
    /// that `AvatarServerPostHandler`'s `SuccessResult` (224) and
    /// `FailureResult` (246) build, and that the connector accepts at
    /// `AvatarServicesConnector.cs` 170 (`result.ToString().ToLower() ==
    /// "success"`). Returns the base uri, the shared state and the serve task.
    async fn spawn_stub(stub: Stub) -> (String, Arc<Mutex<Stub>>, tokio::task::JoinHandle<()>) {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let stub = Arc::new(Mutex::new(stub));
        let handler_state = Arc::clone(&stub);
        let app = axum::Router::new().route(
            "/avatar",
            axum::routing::post(move |body: String| {
                let stub = Arc::clone(&handler_state);
                async move {
                    let fields = form_fields(&body);
                    let value = |name: &str| {
                        fields
                            .iter()
                            .find(|(key, _)| key == name)
                            .map(|(_, value)| value.clone())
                            .unwrap_or_default()
                    };
                    let mut state = stub.lock().unwrap_or_else(|poison| poison.into_inner());
                    match value("METHOD").as_str() {
                        "getavatar" => {
                            let unreadable = state
                                .unreadable
                                .iter()
                                .any(|agent| *agent == value("UserID"));
                            state.reads.push(fields);
                            let stored = state.stored_reply.clone();
                            drop(state);
                            if unreadable {
                                NO_RESULT_XML.to_owned()
                            } else {
                                stored.unwrap_or_else(|| STORED_XML.to_owned())
                            }
                        }
                        "setavatar" => {
                            let user = value("UserID");
                            state.posts.push(fields);
                            let refused = state.refuse.contains(&user);
                            let resultless = state.resultless.contains(&user);
                            let write = state.write_reply.clone();
                            drop(state);
                            if refused {
                                FAILURE_XML.to_owned()
                            } else if resultless {
                                NO_RESULT_XML.to_owned()
                            } else {
                                write.unwrap_or_else(|| SUCCESS_XML.to_owned())
                            }
                        }
                        _ => NO_RESULT_XML.to_owned(),
                    }
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        (format!("http://127.0.0.1:{port}"), stub, task)
    }

    /// The percent-decoded form fields of a posted body: `build_query_string`
    /// writes `+` for a space and `%xx` (lowercase) for every other unsafe byte.
    fn form_fields(body: &str) -> Vec<(String, String)> {
        body.split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                (decode_form(name), decode_form(value))
            })
            .collect()
    }

    fn decode_form(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'+' => {
                    out.push(b' ');
                    index += 1;
                }
                b'%' if index + 3 <= bytes.len() => {
                    let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap();
                    out.push(u8::from_str_radix(hex, 16).unwrap());
                    index += 3;
                }
                byte => {
                    out.push(byte);
                    index += 1;
                }
            }
        }
        String::from_utf8(out).unwrap()
    }

    /// The `fixtures/avatar/connector.json` capture, with its pin: the
    /// recorded forms, replies and rows the pinned connector ran against the
    /// pinned Robust avatar service.
    fn connector_fixture() -> serde_json::Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/avatar/connector.json"
        );
        let fixture: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            fixture["pin"],
            ferroan_http::REFERENCE_TRANQUILLITY_REVISION
        );
        fixture
    }

    /// A recorded form's `fields` as ordered (name, value) pairs.
    fn pairs(value: &serde_json::Value) -> Vec<(String, String)> {
        value
            .as_array()
            .expect("a recorded form's fields")
            .iter()
            .map(|pair| {
                (
                    pair[0].as_str().expect("a field name").to_owned(),
                    pair[1].as_str().expect("a field value").to_owned(),
                )
            })
            .collect()
    }

    /// `save()` posts the `setavatar` form the pinned connector posts
    /// (`AvatarServicesConnector.cs` 142: VERSIONMIN, VERSIONMAX, METHOD,
    /// UserID, then the row's key-value pairs), field for field, in the
    /// connector's order and count, and takes its `Success` reply.
    ///
    /// The expectations are the reference's, not this run's: the stub serves
    /// the capture's `stored_reply` and `write_reply`, and the worker's read
    /// and write forms must equal the capture's `read_form` and `write_form`
    /// exactly. The capture is recorded by `cargo xtask avatar
    /// connector-generate`: the pinned `AvatarServicesConnector`, pointed at
    /// a recording handler in front of the pinned Robust avatar service
    /// (`AvatarServerPostHandler` + `AvatarService` + the SQLite plugin) at
    /// Pin10 `7dbaf74dd6`, runs the deferred-save scenario end to end — seed
    /// the row, read it back, apply the packet's visual parameters and size,
    /// write it back, read it back — so the stored wearable rows, the default
    /// slots C#'s `ToAvatarAppearance` fills, the field count and the reply
    /// bytes are all the pinned C#'s own. A worker that wrote a form the
    /// pinned service would reject, or one that dropped or added a field,
    /// diverges from the capture and fails here. The capture's fifth step, the
    /// read-back after the write, is not consulted here: every value an
    /// assertion on it could take is already pinned by those exact comparisons,
    /// and `the_capture_stores_the_job_it_records` checks that row against the
    /// job on its own terms. The two scenarios differ:
    /// "partial" stores only the two default wearable rows, so the form must
    /// carry the HAIR and EYES defaults C# fills into the empty slots;
    /// "defaults" stores the whole default appearance, so every stored row
    /// must survive and no slot be filled.
    #[tokio::test]
    async fn a_save_posts_the_pinned_setavatar_form_and_takes_success() {
        let fixture = connector_fixture();
        let scenarios = fixture["scenarios"].as_array().expect("the scenarios");
        assert_eq!(scenarios.len(), 2, "two recorded scenarios");
        for scenario in scenarios {
            let name = scenario["name"].as_str().expect("a scenario name");
            assert_eq!(
                scenario["write_accepted"],
                serde_json::json!(true),
                "{name}: the pinned service did not accept its own captured form"
            );
            let agent = uuid::Uuid::parse_str(scenario["agent"].as_str().expect("the agent"))
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let job = AppearanceSave {
                agent,
                visual_params: scenario["job"]["visual_params"]
                    .as_array()
                    .expect("the job's visual parameters")
                    .iter()
                    .map(|value| value.as_u64().expect("a parameter byte") as u8)
                    .collect(),
                height: scenario["job"]["height"]
                    .as_f64()
                    .expect("the job's height") as f32,
            };
            let stub = Stub {
                stored_reply: Some(
                    scenario["stored_reply"]
                        .as_str()
                        .expect("the captured stored reply")
                        .to_owned(),
                ),
                write_reply: Some(
                    scenario["write_reply"]
                        .as_str()
                        .expect("the captured write reply")
                        .to_owned(),
                ),
                ..Default::default()
            };
            let (uri, stub, task) = spawn_stub(stub).await;
            save(&uri, &job)
                .await
                .unwrap_or_else(|error| panic!("{name}: the save failed: {error}"));
            task.abort();

            let state = stub.lock().unwrap_or_else(|poison| poison.into_inner());
            assert_eq!(state.reads.len(), 1, "{name}: one read arrives");
            assert_eq!(state.posts.len(), 1, "{name}: one write arrives");
            assert_eq!(
                state.reads[0],
                pairs(&scenario["read_form"]["fields"]),
                "{name}: the getavatar form differs from the connector's"
            );
            let write = &scenario["write_form"];
            assert_eq!(
                write["method"].as_str(),
                Some("setavatar"),
                "{name}: the capture's write form is not a setavatar"
            );
            assert_eq!(
                state.posts[0].len(),
                write["count"].as_u64().expect("the count") as usize,
                "{name}: the form count differs from the connector's"
            );
            assert_eq!(
                state.posts[0],
                pairs(&write["fields"]),
                "{name}: the setavatar form differs from the connector's"
            );
            // The capture's fifth step — the row the pinned service read back
            // after the write — is deliberately not consulted here. Every value
            // an assertion on it could take is already pinned by the two exact
            // comparisons above, so such an assertion cannot fail for anything
            // `save()` does; `the_capture_stores_the_job_it_records` below checks
            // that row on its own terms, against the job.
        }
    }

    /// The capture's own consistency, not the worker's: the row the pinned
    /// service read back after the write carries the job's height and visual
    /// parameters. This test cannot fail for anything `save()` does, and that is
    /// its purpose — a regenerated capture that recorded the read before the
    /// write, or from another agent, fails here instead of leaving the test above
    /// to pass against a row that never happened. Numeric rather than textual,
    /// because `1.95` and `1.950` are the same height and a string comparison
    /// would call them different.
    #[test]
    fn the_capture_stores_the_job_it_records() {
        let fixture = connector_fixture();
        let scenarios = fixture["scenarios"].as_array().expect("the scenarios");
        assert_eq!(scenarios.len(), 2, "two recorded scenarios");
        for scenario in scenarios {
            let name = scenario["name"].as_str().expect("a scenario name");
            let reply = ferroan_http::parse_xml_response(
                scenario["stored_after_reply"]
                    .as_str()
                    .expect("the captured stored-after reply"),
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
            let result = match reply.get("result") {
                Some(Field::Map(map)) => map,
                other => panic!("{name}: the stored-after reply has no result map: {other:?}"),
            };
            let stored = |field: &str| match result.get(field) {
                Some(Field::Str(text)) => text.as_str(),
                other => panic!("{name}: the stored row has no readable {field}: {other:?}"),
            };
            let stored_height = stored("AvatarHeight")
                .parse::<f64>()
                .unwrap_or_else(|error| panic!("{name}: AvatarHeight is not a number: {error}"));
            let job_height = scenario["job"]["height"]
                .as_f64()
                .expect("the job's height");
            assert!(
                (stored_height - job_height).abs() < 1e-6,
                "{name}: the row the service stored is height {stored_height}, not the job's {job_height}"
            );
            let stored_params: Vec<u64> = stored("VisualParams")
                .split(',')
                .map(|part| part.trim().parse::<u64>().ok())
                .collect::<Option<Vec<u64>>>()
                .unwrap_or_else(|| panic!("{name}: VisualParams is not a list of bytes"));
            let job_params: Vec<u64> = scenario["job"]["visual_params"]
                .as_array()
                .expect("the job's visual parameters")
                .iter()
                .map(|value| value.as_u64().expect("a parameter byte"))
                .collect();
            assert_eq!(
                stored_params, job_params,
                "{name}: the row the service stored is not the job's parameters"
            );
        }
    }

    /// A refused write (the `Failure` form) and a write reply with no `result`
    /// field are both `Refused`: the connector returns false in either case
    /// (AvatarServicesConnector.cs 168..177) and the worker logs it. The
    /// acceptance is the connector's own — `result` equal to `success`,
    /// compared without regard to case, which the pinned `Success` spelling
    /// passes.
    #[tokio::test]
    async fn a_refused_or_resultless_write_is_a_save_error() {
        let stub = Stub {
            refuse: vec![uuid::Uuid::from_u128(REFUSED).to_string()],
            resultless: vec![uuid::Uuid::from_u128(RESULTLESS).to_string()],
            ..Default::default()
        };
        let (uri, _stub, task) = spawn_stub(stub).await;
        let job = |agent: u128| AppearanceSave {
            agent: uuid::Uuid::from_u128(agent),
            visual_params: vec![9, 8, 7],
            height: 1.95,
        };
        assert!(matches!(
            save(&uri, &job(REFUSED)).await,
            Err(SaveError::Refused)
        ));
        assert!(matches!(
            save(&uri, &job(RESULTLESS)).await,
            Err(SaveError::Refused)
        ));
        task.abort();
    }

    /// A `getavatar` reply whose `AvatarType` is unparseable or absent fails
    /// the save before any write goes out: the reply is outside input, and
    /// the pinned handler always carries the field (`ToKeyValuePairs`,
    /// `IAvatarService.cs` 182 — the capture's stored replies carry
    /// `<AvatarType>1</AvatarType>`), so a row without a readable one is
    /// corrupt, and writing a default back would replace the stored value
    /// with the worker's guess. The worker logs the error and the row is
    /// left as it is.
    #[tokio::test]
    async fn an_unreadable_avatar_type_fails_the_save_and_posts_nothing() {
        let unparseable =
            STORED_XML.replace("<AvatarType>1</AvatarType>", "<AvatarType>one</AvatarType>");
        let absent = STORED_XML.replace("<AvatarType>1</AvatarType>", "");
        for (name, reply) in [("unparseable", unparseable), ("absent", absent)] {
            let job = AppearanceSave {
                agent: uuid::Uuid::from_u128(BAD_TYPE),
                visual_params: vec![9, 8, 7],
                height: 1.95,
            };
            let stub = Stub {
                stored_reply: Some(reply),
                ..Default::default()
            };
            let (uri, stub, task) = spawn_stub(stub).await;
            let result = save(&uri, &job).await;
            task.abort();
            assert!(
                matches!(result, Err(SaveError::Record)),
                "{name}: {result:?}"
            );
            let state = stub.lock().unwrap_or_else(|poison| poison.into_inner());
            assert_eq!(state.reads.len(), 1, "{name}: the read arrives");
            assert!(
                state.posts.is_empty(),
                "{name}: no setavatar form is posted"
            );
        }
    }

    /// The worker keeps draining after a failed read or write: a job whose
    /// `getavatar` carries no record and a job whose write is refused are both
    /// logged, and the next job is still written — C# ignores the
    /// `SetAppearance` result and continues.
    #[tokio::test]
    async fn the_worker_keeps_draining_after_a_failed_read_or_write() {
        let stub = Stub {
            unreadable: vec![uuid::Uuid::from_u128(UNREADABLE).to_string()],
            refuse: vec![uuid::Uuid::from_u128(REFUSED).to_string()],
            ..Default::default()
        };
        let (uri, stub, task) = spawn_stub(stub).await;
        let job = |agent: u128| AppearanceSave {
            agent: uuid::Uuid::from_u128(agent),
            visual_params: vec![9, 8, 7],
            height: 1.95,
        };
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.send(job(UNREADABLE)).await.unwrap();
        tx.send(job(REFUSED)).await.unwrap();
        tx.send(job(WRITTEN)).await.unwrap();
        drop(tx);
        // `run` returns once the frame's sender is gone.
        run(rx, uri).await;
        task.abort();

        let posts = stub
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .posts
            .clone();
        assert_eq!(
            posts.len(),
            2,
            "the failed read posted nothing; the refused and good writes did"
        );
        let user = |fields: &[(String, String)]| {
            fields
                .iter()
                .find(|(key, _)| key == "UserID")
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        };
        assert_eq!(user(&posts[0]), uuid::Uuid::from_u128(REFUSED).to_string());
        assert_eq!(user(&posts[1]), uuid::Uuid::from_u128(WRITTEN).to_string());
    }
}
