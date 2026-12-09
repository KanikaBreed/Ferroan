// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `perm-deny`: what the requester's and the owner's circuits received while
//! a non-owner was refused a move and a take-copy and the owner was allowed
//! both, and the inventory each Objects folder held after each step.
//!
//! The bot keeps one trace per circuit, because the region capture does not
//! record which viewer a datagram went to. The region capture still has to
//! carry the refusal: exactly one `AlertMessage`, reliable and unencoded,
//! with the alert the requester saw. A C# run writes the trace and that
//! alert body as the fixture. A Ferroan run must give the same trace, step
//! by step and circuit by circuit, and the same alert body.

use std::fs;
use std::path::Path;

use ferroan_bot::scenario::perm_deny::Trace;
use ferroan_capture::Kind;
use ferroan_protocol::msgs::AlertMessage;
use ferroan_protocol::{Msg, PacketFlags, Writer, field_str, parse_packet};
use serde_json::{Value, json};

use super::login_capture::records;

/// The trace as JSON: events in order, then the folder contents.
fn trace_json(trace: &Trace, alert: &Value) -> Value {
    json!({
        "events": trace
            .events
            .iter()
            .map(|(step, circuit, event)| json!({"step": step, "circuit": circuit, "event": event}))
            .collect::<Vec<_>>(),
        "inventory": trace
            .inventory
            .iter()
            .map(|(step, circuit, names)| json!({"step": step, "circuit": circuit, "items": names}))
            .collect::<Vec<_>>(),
        "alert": alert,
    })
}

/// The one `AlertMessage` the region sent: its flags and body as hex.
fn region_alert(run: &Path) -> Result<Value, String> {
    let udp = records(&run.join("capture-udp.cap"))?;
    let mut found = Vec::new();
    for record in udp.iter().filter(|record| record.kind == Kind::UdpOut) {
        let packet = parse_packet(&record.bytes).map_err(|e| e.to_string())?;
        if packet.id != AlertMessage::ID || packet.resent() {
            continue;
        }
        let message = packet.decode::<AlertMessage>().map_err(|e| e.to_string())?;
        let mut writer = Writer::new();
        message.encode_body(&mut writer);
        found.push(json!({
            "reliable": packet.flags & PacketFlags::RELIABLE != 0,
            "zerocoded": packet.flags & PacketFlags::ZEROCODED != 0,
            "text": field_str(&message.alert_data.message),
            "info": message.alert_info.len(),
            "body": hex(&writer.buf),
        }));
    }
    match found.as_slice() {
        [one] => Ok(one.clone()),
        _ => Err(format!(
            "the region sent {} AlertMessage packets, not one",
            found.len()
        )),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn finish(run: &Path, trace: &Trace, ferroan: bool) -> Result<String, String> {
    let output = run.join("perm-deny-fixture");
    fs::create_dir_all(&output).map_err(|e| e.to_string())?;
    let alert = region_alert(run)?;
    let requester_alert = trace
        .events
        .iter()
        .find_map(|(step, circuit, event)| {
            (*step == "refused-copy" && *circuit == "requester")
                .then(|| event.strip_prefix("AlertMessage \""))
                .flatten()
                .and_then(|rest| rest.strip_suffix('"'))
        })
        .ok_or("the requester's trace has no alert")?;
    if alert["text"] != requester_alert {
        return Err("the captured alert is not the one the requester saw".into());
    }
    let live = trace_json(trace, &alert);
    fs::write(
        output.join("trace.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&live).map_err(|e| e.to_string())?
        ),
    )
    .map_err(|e| e.to_string())?;
    if !ferroan {
        return Ok(format!("perm-deny fixture: {}", output.display()));
    }
    let reference: Value =
        serde_json::from_str(include_str!("../../fixtures/perm-deny/trace.json"))
            .map_err(|e| e.to_string())?;
    compare(&live, &reference)?;
    Ok(format!(
        "perm-deny fixture: {}; every step, circuit and the alert body match the C# trace",
        output.display()
    ))
}

/// Field by field, so a failure names the channel and the first difference.
fn compare(live: &Value, reference: &Value) -> Result<(), String> {
    for channel in ["events", "inventory"] {
        let ours = live[channel].as_array().cloned().unwrap_or_default();
        let theirs = reference[channel]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if ours != theirs {
            let at = ours
                .iter()
                .zip(&theirs)
                .position(|(left, right)| left != right)
                .unwrap_or(ours.len().min(theirs.len()));
            return Err(format!(
                "perm-deny {channel} differs at {at}: Ferroan {:?} C# {:?}",
                ours.get(at),
                theirs.get(at)
            ));
        }
    }
    if live["alert"] != reference["alert"] {
        return Err(format!(
            "perm-deny alert: Ferroan {} C# {}",
            live["alert"], reference["alert"]
        ));
    }
    Ok(())
}
