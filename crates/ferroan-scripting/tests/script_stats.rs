// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ferroan_protocol::msgs::SimStats;
use ferroan_protocol::parse_packet;
use ferroan_scripting::{
    FrameTicks, ScriptInputs, ScriptThread, VIEWER_STAT_IDS, script_stat_blocks, script_stats,
};
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/script-stats")
        .join(name)
}

fn bits(text: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(text, 16).unwrap())
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0xf) as usize] as char);
    }
    out
}

fn inputs(case: &serde_json::Value) -> ScriptInputs {
    let frames = case["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|frame| FrameTicks {
            ticks: frame["ticks"].as_i64().unwrap(),
            frequency: frame["frequency"].as_i64().unwrap(),
        })
        .collect();
    ScriptInputs {
        active: case["active"].as_i64().unwrap().try_into().unwrap(),
        frames,
        per_frame_factor: bits(case["per_frame_bits"].as_str().unwrap()),
        events: case["events"].as_i64().unwrap().try_into().unwrap(),
        update_time_factor: bits(case["update_bits"].as_str().unwrap()),
    }
}

fn row_packet(name: &str) -> String {
    let literals: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("literals.json")).unwrap()).unwrap();
    literals["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()["packet"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn canonical(cases: &[serde_json::Value]) -> String {
    let mut out = String::new();
    out.push_str("ids active=15 eps=31 ms=10 slots active=19 eps=28 ms=37\n");
    for case in cases {
        let wire = script_stats(&inputs(case));
        let block = script_stat_blocks(&wire);
        let packet = row_packet(case["name"].as_str().unwrap());
        out.push_str(&format!(
            "{} active={:08x} ms={:08x} eps={:08x} block={} packet={}\n",
            case["name"].as_str().unwrap(),
            wire.active_scripts.to_bits(),
            wire.script_ms.to_bits(),
            wire.script_eps.to_bits(),
            hex(&block),
            packet,
        ));
    }
    out
}

#[test]
fn script_stats_match_dotnet_digest_and_literals() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let text = canonical(&cases);
    let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    assert_eq!(recorded["runtime"], "10.0.14");
    assert_eq!(recorded["pin"], "41f18f983bb2bfc82e033fed410d361ba57d5aa4");
    assert_eq!(recorded["cases"], cases.len());
    assert_eq!(digest, recorded["digest"].as_str().unwrap());

    let literals: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("literals.json")).unwrap()).unwrap();
    assert_eq!(literals["order"], "active,eps,ms");
    let rows = literals["cases"].as_array().unwrap();
    assert_eq!(rows.len(), cases.len());
    for (case, row) in cases.iter().zip(rows) {
        let wire = script_stats(&inputs(case));
        assert_eq!(row["name"], case["name"]);
        assert_eq!(
            row["active"].as_str().unwrap(),
            format!("{:08x}", wire.active_scripts.to_bits())
        );
        assert_eq!(
            row["script_ms"].as_str().unwrap(),
            format!("{:08x}", wire.script_ms.to_bits())
        );
        assert_eq!(
            row["script_eps"].as_str().unwrap(),
            format!("{:08x}", wire.script_eps.to_bits())
        );
        assert_eq!(
            row["block"].as_str().unwrap(),
            hex(&script_stat_blocks(&wire))
        );
        let packet = decode_packet(row["packet"].as_str().unwrap());
        assert_eq!(packet.flags & 0x80, 0, "SendSimStats does not zerocode");
        assert_eq!(packet.sequence, 0);
        let message = packet.decode::<SimStats>().unwrap();
        assert_eq!(message.stat.len(), VIEWER_STAT_IDS.len());
        assert_eq!(
            stat_value(&message, 15).to_bits(),
            wire.active_scripts.to_bits()
        );
        assert_eq!(
            stat_value(&message, 31).to_bits(),
            wire.script_eps.to_bits()
        );
        assert_eq!(stat_value(&message, 10).to_bits(), wire.script_ms.to_bits());
        assert_eq!(stat_value(&message, 27).to_bits(), 20.0_f32.to_bits());
    }
}

fn decode_packet(text: &str) -> ferroan_protocol::IncomingPacket {
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect();
    parse_packet(&bytes).unwrap()
}

fn stat_value(message: &SimStats, id: u32) -> f32 {
    message
        .stat
        .iter()
        .find(|stat| stat.stat_id == id)
        .unwrap()
        .stat_value
}

#[test]
fn script_time_moves_between_a_running_script_and_none() {
    let mut thread = ScriptThread::start().unwrap();
    let caller = std::thread::current().id();
    let idle = received(&thread.sim_stats_datagram(1.0, 1.0).unwrap());
    assert_eq!(idle.active, 0.0);
    assert_eq!(idle.script_ms, 0.0);
    assert_eq!(idle.script_eps, 0.0);
    assert_eq!(thread.last_thread(), thread.worker_id());
    assert_ne!(thread.last_thread(), caller);

    thread.set_running(1).unwrap();
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(2) {
        std::hint::spin_loop();
    }
    let ticks = i64::try_from(started.elapsed().as_nanos()).unwrap();
    thread.add_execution(ticks, 1_000_000_000, 1).unwrap();
    let busy = received(&thread.sim_stats_datagram(1.0, 1.0).unwrap());
    assert_eq!(busy.active, 1.0);
    assert_ne!(busy.script_ms, 0.0);
    assert_ne!(busy.script_eps, 0.0);
    assert_eq!(thread.last_thread(), thread.worker_id());

    thread.set_running(0).unwrap();
    let done = received(&thread.sim_stats_datagram(1.0, 1.0).unwrap());
    assert_eq!(done.active, 0.0);
    assert_eq!(done.script_ms, 0.0);
    assert_eq!(done.script_eps, 0.0);
    thread.stop().unwrap();
}

struct Received {
    active: f32,
    script_ms: f32,
    script_eps: f32,
}

fn received(bytes: &[u8]) -> Received {
    let packet = parse_packet(bytes).unwrap();
    assert_eq!(packet.sequence, 0);
    assert_eq!(packet.flags & 0xc0, 0);
    let message = packet.decode::<SimStats>().unwrap();
    Received {
        active: stat_value(&message, 15),
        script_ms: stat_value(&message, 10),
        script_eps: stat_value(&message, 31),
    }
}

#[test]
fn two_sub_millisecond_frames_stay_at_zero_milliseconds() {
    let mut thread = ScriptThread::start().unwrap();
    thread.set_running(1).unwrap();
    thread.add_execution(6_000, 10_000_000, 1).unwrap();
    thread.add_execution(6_000, 10_000_000, 1).unwrap();
    let wire = thread.report(1.0, 1.0).unwrap();
    assert_eq!(wire.script_ms.to_bits(), 0);
    assert_eq!(wire.script_eps.to_bits(), 2.0_f32.to_bits());
    thread.stop().unwrap();
}

#[test]
fn events_are_counted_apart_from_the_frame() {
    let mut thread = ScriptThread::start().unwrap();
    thread
        .add_execution(1_000_000_000, 1_000_000_000, 0)
        .unwrap();
    let timed = thread.report(1.0, 1.0).unwrap();
    assert_eq!(timed.script_ms.to_bits(), 1_000.0_f32.to_bits());
    assert_eq!(timed.script_eps.to_bits(), 0.0_f32.to_bits());
    thread.add_execution(0, 1, 3).unwrap();
    let many = thread.report(1.0, 1.0).unwrap();
    assert_eq!(many.script_ms.to_bits(), 0);
    assert_eq!(many.script_eps.to_bits(), 3.0_f32.to_bits());
    assert_eq!(thread.last_thread(), thread.worker_id());
    thread.stop().unwrap();
}
