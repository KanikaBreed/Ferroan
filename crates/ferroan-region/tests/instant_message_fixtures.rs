#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Digest and literal lines from `tools/instant-message-oracle` on .NET 10.0.14.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use ferroan_region::instant_message::{
    Bound, Delivery, GridInstantMessage, InboundFields, InboundStop, MessageTransfer, RemoteCaller,
    SceneAgent, SendReport, caller_address, xmlrpc_fields,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../fixtures/instant-message/{name}"))
}

fn uuid_str(text: &str) -> Uuid {
    Uuid::parse_str(text).unwrap_or_else(|_| panic!("uuid {text}"))
}

fn scenes_of(value: &Value) -> Vec<Vec<SceneAgent>> {
    value
        .as_array()
        .map(|scenes| {
            scenes
                .iter()
                .map(|scene| {
                    scene
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|agent| SceneAgent {
                            agent: uuid_str(agent["agent"].as_str().unwrap()),
                            child: agent["child"].as_bool().unwrap(),
                            deleted: agent["deleted"].as_bool().unwrap(),
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn pages_of(value: &Value) -> Vec<Vec<Uuid>> {
    value
        .as_array()
        .map(|pages| {
            pages
                .iter()
                .map(|page| {
                    page.as_array()
                        .unwrap()
                        .iter()
                        .map(|id| uuid_str(id.as_str().unwrap()))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn set_of(value: &Value) -> BTreeSet<Uuid> {
    value
        .as_array()
        .map(|ids| {
            ids.iter()
                .map(|id| uuid_str(id.as_str().unwrap()))
                .collect()
        })
        .unwrap_or_default()
}

fn cache_of(value: &Value) -> BTreeMap<Uuid, Uuid> {
    value
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(key, region)| (uuid_str(key), uuid_str(region.as_str().unwrap())))
                .collect()
        })
        .unwrap_or_default()
}

fn transfer_of(case: &Value) -> MessageTransfer {
    let trusted = case["trusted"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| caller_address(row.as_str().unwrap()))
                .collect()
        })
        .unwrap_or_default();
    MessageTransfer {
        message_key: case["message_key"].as_str().unwrap_or("").to_owned(),
        to_root_only: case["to_root_only"].as_bool().unwrap_or(false),
        undelivered_handler: case["handler"].as_bool().unwrap_or(false),
        scenes: scenes_of(&case["scenes"]),
        presence_pages: pages_of(&case["presence_pages"]),
        regions: set_of(&case["regions"]),
        send_ok: set_of(&case["send_ok"]),
        cache: cache_of(&case["cache"]),
        trusted,
    }
}

fn wire_message(case: &Value) -> GridInstantMessage {
    let mut im = GridInstantMessage::new(
        uuid_str(case["from"].as_str().unwrap()),
        uuid_str(case["to"].as_str().unwrap()),
    );
    im.from_agent_name = case["name"].as_str().unwrap().to_owned();
    im.dialog = u8::try_from(case["dialog"].as_u64().unwrap()).unwrap();
    im.from_group = case["from_group"].as_bool().unwrap();
    im.message = case["message"].as_str().unwrap().to_owned();
    im.im_session_id = uuid_str(case["session"].as_str().unwrap());
    im.offline = u8::try_from(case["offline"].as_u64().unwrap()).unwrap();
    im.parent_estate_id = u32::try_from(case["estate"].as_u64().unwrap()).unwrap();
    im.region_id = uuid_str(case["region"].as_str().unwrap());
    im.timestamp = u32::try_from(case["timestamp"].as_u64().unwrap()).unwrap();
    im.binary_bucket = case["bucket"]
        .as_array()
        .unwrap()
        .iter()
        .map(|byte| u8::try_from(byte.as_u64().unwrap()).unwrap())
        .collect();
    if let Some(bits) = case["position_bits"].as_array() {
        im.position = [0, 1, 2]
            .map(|index| f32::from_bits(u32::try_from(bits[index].as_u64().unwrap()).unwrap()));
    } else {
        let position = case["position"].as_array().unwrap();
        im.position = [0, 1, 2].map(|index| position[index].as_f64().unwrap() as f32);
    }
    im
}

fn route_message(case: &Value) -> GridInstantMessage {
    let mut im = GridInstantMessage::new(Uuid::nil(), uuid_str(case["to"].as_str().unwrap()));
    im.from_agent_name = "A".to_owned();
    im.message = "m".to_owned();
    im.dialog = u8::try_from(case["dialog"].as_u64().unwrap_or(19)).unwrap();
    im
}

fn field_string(fields: &Value, name: &str) -> Option<String> {
    match fields.get(name) {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_str().unwrap().to_owned()),
    }
}

fn inbound_of(case: &Value) -> InboundFields {
    let fields = &case["fields"];
    InboundFields {
        from_agent_id: field_string(fields, "from_agent_id"),
        to_agent_id: field_string(fields, "to_agent_id"),
        im_session_id: field_string(fields, "im_session_id"),
        timestamp: field_string(fields, "timestamp"),
        from_agent_name: field_string(fields, "from_agent_name"),
        message: field_string(fields, "message"),
        message_is_null: matches!(fields.get("message"), Some(Value::Null)),
        dialog: field_string(fields, "dialog"),
        from_group: field_string(fields, "from_group"),
        offline: field_string(fields, "offline"),
        parent_estate_id: field_string(fields, "parent_estate_id"),
        position_x: field_string(fields, "position_x"),
        position_y: field_string(fields, "position_y"),
        position_z: field_string(fields, "position_z"),
        region_id: field_string(fields, "region_id"),
        binary_bucket: field_string(fields, "binary_bucket"),
        message_key: field_string(fields, "message_key"),
    }
}

fn caller_of(case: &Value) -> Option<RemoteCaller> {
    let caller = case.get("caller")?;
    if caller.is_null() {
        return None;
    }
    Some(RemoteCaller {
        address: caller["address"].as_str().unwrap().to_owned(),
        script: caller["script"].as_bool().unwrap(),
    })
}

fn dash_uuid(value: Option<Uuid>) -> String {
    value
        .map(|id| id.to_string())
        .unwrap_or_else(|| "-".to_owned())
}

fn delivery_word(delivery: Delivery) -> &'static str {
    match delivery {
        Delivery::None => "none",
        Delivery::Root => "root",
        Delivery::Child => "child",
        Delivery::Grid => "grid",
        Delivery::Unhandled => "unhandled",
    }
}

fn inbound_word(delivery: Delivery) -> &'static str {
    match delivery {
        Delivery::Root => "local",
        Delivery::Unhandled => "unhandled",
        Delivery::None => "none",
        Delivery::Child | Delivery::Grid => "none",
    }
}

fn result_word(result: Option<bool>) -> &'static str {
    match result {
        None => "none",
        Some(true) => "true",
        Some(false) => "false",
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn stop_word(stop: InboundStop) -> &'static str {
    match stop {
        InboundStop::Missing => "missing",
        InboundStop::Key => "key",
        InboundStop::Privilege => "privilege",
        InboundStop::Parse => "parse",
        InboundStop::Done => "done",
    }
}

fn join_ids(ids: &[Uuid]) -> String {
    if ids.is_empty() {
        "-".to_owned()
    } else {
        ids.iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn join_scenes(scenes: &[usize]) -> String {
    if scenes.is_empty() {
        "-".to_owned()
    } else {
        scenes
            .iter()
            .map(|scene| scene.to_string())
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn scene_word(scene: Option<usize>) -> String {
    scene
        .map(|index| index.to_string())
        .unwrap_or_else(|| "-".to_owned())
}

fn wire_line(case: &Value) -> String {
    let im = wire_message(case);
    let key = case["message_key"].as_str().unwrap();
    let fields = xmlrpc_fields(&im, key).unwrap();
    let shown_key = fields.message_key.as_deref().unwrap_or("-");
    let bucket = if fields.binary_bucket.is_empty() {
        "-"
    } else {
        fields.binary_bucket.as_str()
    };
    format!(
        "WIRE {id} from={from} to={to} session={session} im={im} timestamp={timestamp} estate={estate} dialog={dialog} offline={offline} group={group} pos={x},{y},{z} region={region} bucket={bucket} key={shown_key} handle={handle} name={name} message={message}",
        id = case["id"].as_str().unwrap(),
        from = fields.from_agent_id,
        to = fields.to_agent_id,
        session = fields.from_agent_session,
        im = fields.im_session_id,
        timestamp = fields.timestamp,
        estate = fields.parent_estate_id,
        dialog = fields.dialog,
        offline = fields.offline,
        group = fields.from_group,
        x = fields.position_x,
        y = fields.position_y,
        z = fields.position_z,
        region = fields.region_id,
        handle = fields.region_handle,
        name = fields.from_agent_name,
        message = fields.message,
    )
}

fn route_line(case: &Value) -> String {
    let mut transfer = transfer_of(case);
    let im = route_message(case);
    let report = transfer
        .send(&im, case["muted"].as_bool().unwrap_or(false))
        .unwrap();
    route_from(case["id"].as_str().unwrap(), &report)
}

fn route_from(id: &str, report: &SendReport) -> String {
    format!(
        "ROUTE {id} delivery={} scene={} result={} undelivered={} cache={} tried={} no_scene={}",
        delivery_word(report.delivery),
        scene_word(report.scene),
        result_word(report.result),
        yes_no(report.undelivered),
        dash_uuid(report.cache_region),
        join_ids(&report.tried),
        yes_no(report.no_scene),
    )
}

fn inbound_line(case: &Value) -> String {
    let transfer = transfer_of(case);
    let report = transfer
        .accept(&inbound_of(case), caller_of(case).as_ref())
        .unwrap();
    let success = if report.success { "TRUE" } else { "FALSE" };
    format!(
        "IN {id} success={success} stop={} delivery={} scenes={} pos={},{},{} dialog={} offline={} timestamp={} estate={} group={} from={} to={} message={} bucket={}",
        stop_word(report.stop),
        inbound_word(report.delivery),
        join_scenes(&report.scenes),
        report.position[0],
        report.position[1],
        report.position[2],
        report.dialog,
        report.offline,
        report.timestamp,
        report.parent_estate_id,
        if report.from_group { "TRUE" } else { "FALSE" },
        report.from_agent_id,
        report.to_agent_id,
        report.message.len(),
        report.bucket_len,
        id = case["id"].as_str().unwrap(),
    )
}

fn line_of(case: &Value) -> String {
    match case["kind"].as_str().unwrap() {
        "wire" => wire_line(case),
        "route" => route_line(case),
        "inbound" => inbound_line(case),
        other => panic!("kind {other}"),
    }
}

#[test]
fn instant_messages_match_dotnet_digest_and_literals() {
    let cases: Vec<Value> =
        serde_json::from_str(&fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let digest_file: Value =
        serde_json::from_str(&fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    assert_eq!(digest_file["runtime"], "10.0.14");
    assert_eq!(
        digest_file["pin"],
        "41f18f983bb2bfc82e033fed410d361ba57d5aa4"
    );
    assert_eq!(digest_file["culture"], "en-US");
    assert_eq!(digest_file["dialogs"], "0,19,25");
    assert_eq!(digest_file["cases"], cases.len());
    let mut canonical = String::new();
    for case in &cases {
        canonical.push_str(&line_of(case));
        canonical.push('\n');
    }
    let digest = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    let expected = digest_file["digest"].as_str().unwrap();
    if digest != expected {
        if let Ok(path) = std::env::var("FERROAN_IM_CANONICAL") {
            fs::write(path, &canonical).unwrap();
        }
        panic!("digest {digest} != {expected}");
    }
    let literals: Value =
        serde_json::from_str(&fs::read_to_string(fixture("literals.json")).unwrap()).unwrap();
    let rows = literals["cases"].as_array().unwrap();
    assert!(rows.len() >= 8, "literal sample is too small");
    for row in rows {
        let id = row["id"].as_str().unwrap();
        let case = cases
            .iter()
            .find(|case| case["id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("literal {id}"));
        assert_eq!(line_of(case), row["line"].as_str().unwrap(), "{id}");
    }
}

#[test]
fn refuses_outside_sizes() {
    let agent = uuid_str("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
    let mut im = GridInstantMessage::new(Uuid::nil(), agent);
    im.message = "x".repeat(65_537);
    let err = MessageTransfer::default().send(&im, false).unwrap_err();
    assert_eq!(err.bound, Bound::Message);
    assert_eq!(err.observed, 65_537);

    im.message = "m".to_owned();
    im.from_agent_name = "n".repeat(1_025);
    let err = MessageTransfer::default().send(&im, false).unwrap_err();
    assert_eq!(err.bound, Bound::Name);

    im.from_agent_name = "A".to_owned();
    im.binary_bucket = vec![1; 65_537];
    let err = MessageTransfer::default().send(&im, false).unwrap_err();
    assert_eq!(err.bound, Bound::Bucket);

    let mut fields = InboundFields::empty();
    fields.from_agent_id = Some("x".repeat(4_097));
    fields.to_agent_id = Some(agent.to_string());
    fields.im_session_id = Some(agent.to_string());
    fields.timestamp = Some("1".to_owned());
    fields.from_agent_name = Some("A".to_owned());
    fields.message = Some("m".to_owned());
    fields.dialog = Some("AA==".to_owned());
    fields.from_group = Some("FALSE".to_owned());
    fields.offline = Some("AA==".to_owned());
    fields.parent_estate_id = Some("1".to_owned());
    fields.position_x = Some("0".to_owned());
    fields.position_y = Some("0".to_owned());
    fields.position_z = Some("0".to_owned());
    fields.region_id = Some(agent.to_string());
    fields.binary_bucket = Some(String::new());
    let err = MessageTransfer::default()
        .accept(&fields, None)
        .unwrap_err();
    assert_eq!(err.bound, Bound::Field);
    assert_eq!(err.observed, 4_097);
}
