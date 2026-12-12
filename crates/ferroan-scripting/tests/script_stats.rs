// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ferroan_protocol::msgs::SimStats;
use ferroan_protocol::parse_packet;
use ferroan_scripting::{
    EngineLayout, FrameTicks, RegionClock, RegionReport, RezError, RezRouting, ScriptInputs,
    ScriptThread, VIEWER_SLOT_UNACKED_BYTES, VIEWER_STAT_IDS, script_sim_stats_packet,
    script_stat_blocks, script_stats,
};
use sha2::{Digest, Sha256};

/// The revision `docs/REFERENCES.md` records for the `OpenSim-Tranquillity`
/// row, which P5.78 cites and D157 puts at every oracle but the Jolt ones.
/// `tools/script-stats-oracle` reads the pin from that table, so this is the
/// revision the recording names.
const REFERENCE_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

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

/// The oracle's `new Scene(new RegionInfo())`: factor 1, one
/// `AddFrameStats(1, 1, 0, 0, 0, 0, 0, scriptMs)` per case frame, and a forced
/// frame window (one second unless specified). The update window is `1 / update_factor`.
fn short_scene(case: &serde_json::Value) -> (ferroan_scripting::RegionReport, f32) {
    use ferroan_physics::{StatsInputs, report_stats, statistics_fps_factor};
    use ferroan_scripting::{REGION_OBJECT_CAPACITY, RegionInputs};

    let frames = u32::try_from(case["frames"].as_array().unwrap().len()).unwrap();
    let update = bits(case["update_bits"].as_str().unwrap());
    let stats = report_stats(StatsInputs {
        frames,
        dilation_sum: frames as f32,
        physics_sum: frames as f32,
        frame_elapsed_seconds: (case["frame_ms"].as_f64().unwrap_or(1000.0) / 1000.0) as f32,
        update_elapsed_seconds: 1.0 / update,
        factor: statistics_fps_factor(false, 0.0),
    });
    let field = |name: &str| {
        case[name]
            .as_u64()
            .map(|value| u32::try_from(value).unwrap())
    };
    let region = RegionReport::from_inputs(&RegionInputs {
        region_x: field("region_x").unwrap_or(0),
        region_y: field("region_y").unwrap_or(0),
        object_capacity: field("object_capacity").unwrap_or(REGION_OBJECT_CAPACITY),
        root_agents: field("root_agents").unwrap_or(0).try_into().unwrap(),
        child_agents: field("child_agents").unwrap_or(0).try_into().unwrap(),
        time_dilation: stats.time_dilation,
        sim_fps: stats.sim_fps,
        physics_fps: stats.physics_fps,
        physics_step_ms: stats.physics_step_ms,
        agent_updates: case["agent_updates"]
            .as_i64()
            .unwrap_or(0)
            .try_into()
            .unwrap(),
        update_time_factor: update,
        active_prims: field("physical_prims").unwrap_or(0).try_into().unwrap(),
        ..RegionInputs::default()
    });

    (region, stats.last_reported_sim_fps)
}

/// `StatsIndex.AgentMS`, the slot immediately after `VIEWER_SLOT_UNACKED_BYTES`.
const SLOT_AGENT_MS: usize = 16;

/// The values the case does not carry and the recorded row does, placed so the
/// encoder sees what the pinned reporter and sender produced.
///
/// Slot 15, `StatsIndex.UnAckedBytes`, holds `m_unAckedBytes` in bytes
/// (`SimStatsReporter.cs` 383 at Pin10 `7dbaf74dd6`), and `SendSimStats` writes
/// that one slot as kilobytes (`LLClientView.cs` 6144–6152). The case names the
/// count and the row carries what the reporter's own `AddunAckedBytes` clamped
/// it to (517–521). Slot 16, `StatsIndex.AgentMS`, is the stat immediately
/// after it and goes out raw, so a division applied to a window of slots cannot
/// match the recording.
///
/// `region_flags` is the word the pinned report sent at offset 18: the
/// `EstateManagementModule.GetRegionFlags` value for the case's settings pair,
/// 0 for the cases whose short scene has no estate module. Ferroan's own
/// computation of that word is compared against the same recording in
/// ferroan-scene's estate tests; what this test proves is that the encoder
/// carries the word it is given into the datagram.
///
/// The authority for all three is the recorded packet, not these values.
fn with_reporter_slots(region: RegionReport, row: &serde_json::Value) -> RegionReport {
    let mut region = region;
    let bytes = i32::try_from(row["unacked_bytes"].as_i64().unwrap()).unwrap();
    region.viewer_stats[VIEWER_SLOT_UNACKED_BYTES] = bytes as f32;
    region.viewer_stats[SLOT_AGENT_MS] = bits(row["agent_ms_slot"].as_str().unwrap());
    region.region_flags = u32::from_str_radix(row["region_flags"].as_str().unwrap(), 16).unwrap();
    region
}

fn canonical(cases: &[serde_json::Value], rows: &[serde_json::Value]) -> String {
    let mut out = String::new();
    out.push_str("ids active=15 eps=31 ms=10 slots active=19 eps=28 ms=37\n");
    for (case, row) in cases.iter().zip(rows) {
        let wire = script_stats(&inputs(case));
        let block = script_stat_blocks(&wire);
        let region = with_reporter_slots(short_scene(case).0, row);
        let packet = script_sim_stats_packet(&region, &wire);
        out.push_str(&format!(
            "{} active={:08x} ms={:08x} eps={:08x} block={} packet={}\n",
            case["name"].as_str().unwrap(),
            wire.active_scripts.to_bits(),
            wire.script_ms.to_bits(),
            wire.script_eps.to_bits(),
            hex(&block),
            hex(&packet),
        ));
    }
    out
}

#[test]
fn script_stats_match_dotnet_digest_and_literals() {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(fixture("cases.json")).unwrap()).unwrap();
    let literals: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("literals.json")).unwrap()).unwrap();
    assert_eq!(literals["order"], "active,eps,ms");
    let rows = literals["cases"].as_array().unwrap();
    let text = canonical(&cases, rows);
    let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("digest.json")).unwrap()).unwrap();
    assert_eq!(recorded["runtime"], "10.0.14");
    // P5.78 cites Pin10, and REFERENCES.md with D157 put everything but the Jolt
    // oracles there. The oracle takes the pin from that table, so both recorded
    // files name the revision it was built and checked at.
    assert_eq!(recorded["pin"], REFERENCE_PIN);
    assert_eq!(literals["pin"], REFERENCE_PIN);
    assert_eq!(recorded["cases"], cases.len());
    assert_eq!(digest, recorded["digest"].as_str().unwrap());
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
        let (short, raw_fps) = short_scene(case);
        let region = with_reporter_slots(short, row);
        assert_eq!(
            row["last_reported_sim_fps"],
            format!("{:08x}", raw_fps.to_bits())
        );
        let emitted = script_sim_stats_packet(&region, &wire);
        assert_eq!(
            hex(&emitted),
            row["packet"].as_str().unwrap(),
            "{} packet",
            case["name"].as_str().unwrap()
        );
        let packet = decode_packet(&hex(&emitted));
        assert_eq!(packet.flags & 0x80, 0, "SendSimStats does not zerocode");
        assert_eq!(packet.sequence, 0);
        let message = packet.decode::<SimStats>().unwrap();
        assert_eq!(message.region.object_capacity, region.object_capacity);
        assert_eq!(message.region.region_x, region.region_x);
        assert_eq!(message.region.region_y, region.region_y);
        // The estate module's word the pinned report sent, decoded back out of
        // the datagram Ferroan encoded.
        assert_eq!(
            message.region.region_flags,
            u32::from_str_radix(row["region_flags"].as_str().unwrap(), 16).unwrap(),
            "{} region flags",
            case["name"].as_str().unwrap()
        );
        assert_eq!(stat_value(&message, 13), region.viewer_stats[4]);
        assert_eq!(stat_value(&message, 14), region.viewer_stats[5]);
        assert_eq!(message.stat.len(), VIEWER_STAT_IDS.len());
        assert_eq!(
            stat_value(&message, 0).to_bits(),
            region.viewer_stats[0].to_bits()
        );
        assert_eq!(
            stat_value(&message, 1).to_bits(),
            region.viewer_stats[1].to_bits()
        );
        assert_eq!(
            stat_value(&message, 2).to_bits(),
            region.viewer_stats[2].to_bits()
        );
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
        // The unacked-byte stat, `StatsID.UnAckedBytes` 24 at slot 15. The
        // reporter's array holds bytes and only the sender divides, so the
        // datagram's stat 24 is compared with the kilobyte figure the pinned
        // `SendSimStats` recorded for that slot. The expectation is the
        // recording's, and the value is the one Ferroan's encoder produced, so a
        // sender that skipped the division, divided another slot, or divided by
        // 1000 fails here rather than in prose. Recomputing the divisor in the
        // test instead would prove nothing: it reads the byte count placed above
        // and never reaches `sim_stats_message`.
        let unacked_kb = row["unacked_kb"].as_str().unwrap();
        assert_eq!(
            stat_value(&message, 24).to_bits(),
            u32::from_str_radix(unacked_kb, 16).unwrap(),
            "{} unacked bytes on the wire",
            case["name"].as_str().unwrap()
        );
        // Slot 16, `StatsID.AgentMS` 8, is the stat immediately after the
        // unacked byte and goes out raw. `unacked-neighbour` sets it to 2048.0
        // beside an unacked total of 200.0, so a division applied to a window
        // of slots rather than to slot 15 alone changes this figure and the
        // datagram hex above.
        assert_eq!(
            stat_value(&message, 8).to_bits(),
            bits(row["agent_ms_slot"].as_str().unwrap()).to_bits(),
            "{} agent milliseconds raw",
            case["name"].as_str().unwrap()
        );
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

/// A `state_entry` that loops before it says, so its run takes well over one
/// millisecond on any host. The fold keeps whole milliseconds per frame, as
/// `GetAndResetScriptExecutionTime` does, so the default script alone (about
/// half a millisecond) reports zero on a fast host.
const BUSY_LSL: &[u8] = b"default
{
    state_entry()
    {
        integer i;
        integer n = 0;
        for (i = 0; i < 2000000; ++i) n += i;
        llSay(0, \"Script running\");
    }
}
";

/// A `state_entry` runs on the script thread through the executor. Nothing
/// here sets a count, a duration or an event.
#[test]
fn script_time_moves_between_a_running_script_and_none() {
    let lsl = BUSY_LSL;
    let mut thread = ScriptThread::start().unwrap();
    let caller = std::thread::current().id();
    let clock = RegionClock {
        sim_fps: 55.0,
        time_dilation: 1.0,
    };

    thread.end_frame(clock).unwrap();
    let idle = thread.report(1.0, 1.0).unwrap();

    let (said_tx, said_rx) = std::sync::mpsc::channel();
    let wall = std::time::Instant::now();
    thread
        .rez_script(
            7,
            lsl,
            true,
            RezRouting {
                object: 0,
                flags: 0,
                layout: EngineLayout::new("InWorldz.Phlox"),
            },
            |_say| {},
            move |result| {
                let _ = said_tx.send((result.map(|say| say.message), std::thread::current().id()));
            },
        )
        .unwrap();
    let (said, ran_on) = said_rx.recv().unwrap();
    let wall_ms = wall.elapsed().as_millis() as f32;
    assert_eq!(said.unwrap(), b"Script running");
    assert_eq!(ran_on, thread.id());
    assert_ne!(ran_on, caller);
    thread.end_frame(clock).unwrap();
    let running = thread.report(1.0, 1.0).unwrap();

    assert!(thread.derez(7).unwrap());
    assert!(!thread.derez(7).unwrap());
    thread.end_frame(clock).unwrap();
    let idle_again = thread.report(1.0, 1.0).unwrap();
    assert_eq!(thread.ran_on(), thread.id());

    assert_eq!(idle.active_scripts, 0.0);
    assert_eq!(idle.script_ms, 0.0);
    assert_eq!(idle.script_eps, 0.0);
    assert_eq!(running.active_scripts, 1.0);
    assert!(running.script_ms >= 1.0, "script ms {}", running.script_ms);
    assert_eq!(running.script_ms.fract(), 0.0, "whole milliseconds");
    assert!(
        running.script_ms <= wall_ms,
        "script ms {} within the caller's {} ms",
        running.script_ms,
        wall_ms
    );
    assert_eq!(running.script_eps, 1.0);
    assert_eq!(idle_again.active_scripts, 0.0);
    assert_eq!(idle_again.script_ms, 0.0);
    assert_eq!(idle_again.script_eps, 0.0);
    thread.stop().unwrap();
}

/// A rezzed id is counted once, and a refused source is not kept.
#[test]
fn a_refused_or_repeated_rez_is_not_counted() {
    let lsl = include_bytes!("../../../fixtures/script-default/lsl.txt");
    let thread = ScriptThread::start().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    for (id, source) in [
        (1_u64, &lsl[..]),
        (1, &lsl[..]),
        (2, &b"default { nope"[..]),
    ] {
        let tx = tx.clone();
        thread
            .rez_script(
                id,
                source,
                true,
                // A Phlox-default region: the refused source is an ordinary
                // error here, not a YEngine-only refusal.
                RezRouting {
                    object: 0,
                    flags: 0,
                    layout: EngineLayout::new("InWorldz.Phlox"),
                },
                |_| {},
                move |result| {
                    let _ = tx.send(result);
                },
            )
            .unwrap();
    }
    let outcomes: Vec<_> = (0..3).map(|_| rx.recv().unwrap()).collect();
    // The first rez ran; the repeated id is refused as already rezzed; and
    // the refused source on a Phlox-default region is an ordinary compile
    // error, `Exec(Compile)` and not `Refused`. Asserting the variant is the
    // point: `is_ok()` is false for either error, so a routing that answered
    // `Refused` here would still have passed.
    assert!(outcomes[0].is_ok(), "{:?}", outcomes[0]);
    assert!(
        matches!(outcomes[1], Err(RezError::Rezzed)),
        "{:?}",
        outcomes[1]
    );
    assert!(
        matches!(
            &outcomes[2],
            Err(RezError::Exec(ferroan_scripting::ExecError::Compile(_)))
        ),
        "expected the ordinary compile error, not a refusal: {:?}",
        outcomes[2]
    );
    let wire = thread.report(1.0, 1.0).unwrap();
    assert_eq!(wire.active_scripts, 1.0);
    assert_eq!(wire.script_eps, 1.0);
}

/// A YEngine-routed compile failure is the refusal, not an ordinary error:
/// the script is not started, the answer is [`RezError::Refused`], and the
/// report named the object, the item and the reason once under the route
/// (D125, Q294).
#[test]
fn a_yengine_routed_compile_failure_is_refused_and_not_started() {
    let mut thread = ScriptThread::start().unwrap();
    // The header routes the script to YEngine on a Phlox-default region; the
    // yoption body is what only YEngine can compile, so the LSL compiler
    // refuses it.
    let source = b"//YEngine:\nyoption arrays\ninteger x = 1;\n";
    let routing = RezRouting {
        object: 90210,
        flags: 0,
        layout: EngineLayout::new("InWorldz.Phlox"),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    thread
        .rez_script(
            424242,
            source,
            true,
            routing,
            |_| {},
            move |result| {
                let _ = tx.send(result);
            },
        )
        .unwrap();
    let result = rx.recv().unwrap();
    let refusal = match result {
        Err(RezError::Refused(refusal)) => refusal,
        other => panic!("expected the refusal, got {other:?}"),
    };
    assert_eq!(refusal.route, ferroan_scripting::YENGINE_ONLY_ROUTE);
    assert!(refusal.message.contains("object=90210"));
    assert!(refusal.message.contains("item=424242"));
    assert!(refusal.message.contains("reason="));
    // The answer fires once: no second completion follows.
    assert!(rx.try_recv().is_err());
    // The report went through log_boundary once under the route, naming the
    // object, the item and the reason.
    let ring = ferroan_diag::render();
    assert_eq!(ring.matches("object=90210 item=424242").count(), 1);
    assert!(ring.contains(ferroan_scripting::YENGINE_ONLY_ROUTE));
    // The script is not started: it is not counted.
    assert!(!thread.derez(424242).unwrap());
    assert_eq!(thread.report(1.0, 1.0).unwrap().active_scripts, 0.0);
    thread.stop().unwrap();
}

/// A runtime failure on a YEngine route stays an ordinary error: the refusal
/// is for a script only YEngine can compile, i.e. a compile refusal (D125).
#[test]
fn a_runtime_failure_on_a_yengine_route_is_an_ordinary_error() {
    let mut thread = ScriptThread::start().unwrap();
    // The header routes the script to YEngine, but this source compiles: its
    // empty state_entry runs and says nothing, so the run fails without a
    // say. That is a run failure, not a compile refusal.
    let source = b"//YEngine:\ndefault { state_entry() { } }\n";
    let routing = RezRouting {
        object: 90211,
        flags: 0,
        layout: EngineLayout::new("InWorldz.Phlox"),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    thread
        .rez_script(
            424243,
            source,
            true,
            routing,
            |_| {},
            move |result| {
                let _ = tx.send(result);
            },
        )
        .unwrap();
    let result = rx.recv().unwrap();
    match result {
        Err(RezError::Exec(ferroan_scripting::ExecError::Engine(reason))) => {
            assert!(reason.contains("did not say"), "{reason}");
        }
        other => panic!("expected an ordinary run error, got {other:?}"),
    }
    assert!(!thread.derez(424243).unwrap());
    thread.stop().unwrap();
}

/// `llGetRegionFPS` and `llGetRegionTimeDilation` read the frame's pair on the
/// script thread, and each follows its own field.
#[test]
fn the_region_clock_is_the_last_frame_pair() {
    let thread = ScriptThread::start().unwrap();
    thread
        .end_frame(RegionClock {
            sim_fps: f32::from_bits(0x4234_0000),
            time_dilation: f32::from_bits(0x3f7d_70a4),
        })
        .unwrap();
    assert_eq!(thread.region_fps().unwrap().to_bits(), 0x4234_0000);
    assert_eq!(
        thread.region_time_dilation().unwrap().to_bits(),
        0x3f7d_70a4
    );
    thread
        .end_frame(RegionClock {
            sim_fps: f32::from_bits(0x4234_0000),
            time_dilation: 0.5,
        })
        .unwrap();
    assert_eq!(thread.region_fps().unwrap().to_bits(), 0x4234_0000);
    assert_eq!(thread.region_time_dilation().unwrap(), 0.5);
    thread
        .end_frame(RegionClock {
            sim_fps: 11.0,
            time_dilation: 0.5,
        })
        .unwrap();
    assert_eq!(thread.region_fps().unwrap(), 11.0);
    assert_eq!(thread.region_time_dilation().unwrap(), 0.5);
    assert_eq!(thread.ran_on(), thread.id());
}

/// A running LSL or SLua script calls `llGetRegionFPS` and
/// `llGetRegionTimeDilation` and says what they return. The pair is the one
/// the last frame stored on the script thread (`LSL_Api.cs` 7860–7871). LSL
/// casts each `LSL_Float` to a string with six decimals.
#[test]
fn a_script_says_the_region_clock_it_reads() {
    let thread = ScriptThread::start().unwrap();
    thread
        .end_frame(RegionClock {
            sim_fps: 54.5,
            time_dilation: f32::from_bits(0x3f7d_70a4),
        })
        .unwrap();
    let fps = b"default { state_entry() { llSay(0, (string)llGetRegionFPS()); } }";
    let (said, ran_on) = thread.run_script(fps, true).unwrap();
    assert_eq!(ran_on, thread.id());
    assert_eq!(said.message, b"54.500000");
    let dilation = b"default { state_entry() { llSay(0, (string)llGetRegionTimeDilation()); } }";
    let (said, _) = thread.run_script(dilation, true).unwrap();
    assert_eq!(said.message, b"0.990000");

    thread
        .end_frame(RegionClock {
            sim_fps: 11.25,
            time_dilation: 0.5,
        })
        .unwrap();
    let lua =
        b"ll.Say(0, tostring(ll.GetRegionFPS()) .. ' ' .. tostring(ll.GetRegionTimeDilation()))";
    let (said, _) = thread.run_script(lua, false).unwrap();
    assert_eq!(said.message, b"11.25 0.5");
    let (said, _) = thread.run_script(fps, true).unwrap();
    assert_eq!(said.message, b"11.250000");
}

/// The reporter owns the FPS a script reads (`SimStatsReporter.cs` 340–341,
/// `LSL_Api.cs` 7869–7871). A region frame that read 55 before a zero-FPS
/// report closed, and reaches the script thread after it, stores only its
/// dilation, so the script still reads the report's zero.
#[test]
fn a_late_frame_does_not_restore_an_older_fps() {
    let thread = ScriptThread::start().unwrap();
    thread.report_interval(1.0, 1.0, 54.99997, |_| {}).unwrap();
    thread.report_interval(1.0, 1.0 / 3.0, 0.0, |_| {}).unwrap();
    thread.end_scene_frame(0.75).unwrap();
    let fps = b"default { state_entry() { llSay(0, (string)llGetRegionFPS()); } }";
    let (said, _) = thread.run_script(fps, true).unwrap();
    assert_eq!(said.message, b"0.000000");
    assert_eq!(thread.region_fps().unwrap(), 0.0);
    assert_eq!(thread.region_time_dilation().unwrap(), 0.75);

    thread
        .report_interval(1.0, 1.0 / 3.0, 11.25, |_| {})
        .unwrap();
    let (said, _) = thread.run_script(fps, true).unwrap();
    assert_eq!(said.message, b"11.250000");
    assert_eq!(thread.region_time_dilation().unwrap(), 0.75);
}
