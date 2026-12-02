// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Local chat between Ferrobot and the companion, against a Pin9 C# run.
//!
//! `ChatModule.TrySendChatMessage` (Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`,
//! the same chat code as Pin8) picks the distance from the chat type:
//! whisper 10 m, say 20 m, shout 100 m (`ChatModule.cs` 47–49 and 428–442,
//! `ChatTypeEnum` Whisper = 0, Say = 1, Shout = 2). Neither `ChatFromViewer`
//! nor `ChatFromSimulator` carries a range field (`message_template.msg`).
//! The type byte is that range. The committed datagrams are the bodies from
//! one `cargo xtask live run ferrobot grid` capture, not a rebuild. `check_udp`
//! on those datagrams is the re-encode proof, and it runs before redaction.
//!
//! The template marks `ChatFromViewer` Zerocoded. The sender keeps that flag
//! only when the coded form is not larger (`LLUDPServer.SendPacketData`,
//! `build_raw`). Either result is a valid client request. The checker accepts
//! both and does not compare that flag with the Pin9 capture, and the pass
//! line leaves the client encoding out. `ChatFromSimulator` is Unencoded, and
//! `LLClientView.ChatFromSimulatorHeader` is `MSG_RELIABLE` only. That server
//! packet stays reliable, unencoded, and field-for-field, and the pass line
//! keeps that server encoding.
#![cfg(target_os = "linux")]

#[cfg(test)]
use ferroan_capture::write_capture;
use ferroan_capture::{Kind, Record, check_udp, read_complete_prefix};
use ferroan_protocol::msgs::{ChatFromSimulator, ChatFromViewer};
use ferroan_protocol::{IncomingPacket, Msg, PacketFlags, field_str, parse_packet};

/// Companion say. The harness text is `{prefix}{uuid}`.
pub(crate) const COMPANION_PREFIX: &str = "ferroan-to-ferrobot-";
/// Ferrobot say. The harness text is `{prefix}{uuid}`.
pub(crate) const FERROBOT_PREFIX: &str = "ferrobot-to-ferroan-";

const FIXTURE: &str = "fixtures/ferrobot/chat-pin9.cap";

/// `ChatFromViewer` fields that stay put across runs. The message text and
/// the agent ids do not. `range_m` is the `ChatModule` distance for `type_`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ViewerShape {
    pub channel: i32,
    pub type_: u8,
    pub range_m: u32,
    pub reliable: bool,
    pub zerocoded: bool,
}

/// `ChatFromSimulator` fields that stay put across runs. Position, name and
/// ids belong to the run. `range_m` is the distance for `chat_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SimulatorShape {
    pub chat_type: u8,
    pub range_m: u32,
    pub source_type: u8,
    pub audible: u8,
    pub reliable: bool,
    pub zerocoded: bool,
}

/// One `ChatFromSimulator` the companion decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Heard {
    pub message: String,
    pub shape: SimulatorShape,
}

/// What the companion sent and what the region sent back to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompanionExchange {
    pub sent: ViewerShape,
    pub heard: Vec<Heard>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Oracle {
    companion_viewer: ViewerShape,
    companion_simulator: SimulatorShape,
    ferrobot_viewer: ViewerShape,
    ferrobot_simulator: SimulatorShape,
}

/// Whisper, say and shout distances. Any other type has no distance cap.
pub(crate) fn range_metres(chat_type: u8) -> Result<u32, String> {
    match chat_type {
        0 => Ok(10),
        1 => Ok(20),
        2 => Ok(100),
        _ => Err(format!(
            "chat type {chat_type} has no ChatModule distance (whisper 10 m, say 20 m, shout 100 m)"
        )),
    }
}

/// How many companion chat outcomes the harness retains, and their text bytes.
///
/// The two outcomes are the region's echo of the companion's say and
/// Ferrobot's say. A resend of either replaces nothing. Any other local chat
/// is not kept. Past either number the harness refuses `bot.ferrobot-chat`.
pub(crate) const KEPT_CHAT_MESSAGES: usize = 2;
pub(crate) const KEPT_CHAT_BYTES: usize = 512;

/// Keep one copy of each required say. Other messages are left out.
pub(crate) fn keep_heard(
    kept: &mut Vec<Heard>,
    item: Heard,
    outgoing: &str,
    incoming: &str,
) -> Result<(), String> {
    if item.message != outgoing && item.message != incoming {
        return Ok(());
    }
    if kept.iter().any(|heard| heard.message == item.message) {
        return Ok(());
    }
    let next_count = kept.len().saturating_add(1);
    let next_bytes = kept.iter().fold(item.message.len(), |total, heard| {
        total.saturating_add(heard.message.len())
    });
    if next_count > KEPT_CHAT_MESSAGES || next_bytes > KEPT_CHAT_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::BOT_FERROBOT_CHAT,
            ferroan_diag::Kind::Hard,
            u64::try_from(KEPT_CHAT_BYTES).unwrap_or(u64::MAX),
            u64::try_from(next_bytes).unwrap_or(u64::MAX),
            "ferrobot",
        );
        return Err(format!(
            "companion local chat exceeded bot.ferrobot-chat ({next_count} messages, {next_bytes} bytes)"
        ));
    }
    kept.push(item);
    Ok(())
}

/// Reliable. Zero-coded only when coding this body does not grow it.
pub(crate) fn viewer_sent(chat: &ChatFromViewer) -> Result<ViewerShape, String> {
    let mut bytes = Vec::new();
    ferroan_protocol::build_packet(chat, 1, true, false, &[], &mut bytes);
    let packet = parse_packet(&bytes).map_err(|_| "could not frame ChatFromViewer".to_string())?;
    viewer_shape(&packet, chat)
}

/// An exchange `ChatFromSimulator` the companion received, or nothing when
/// the packet is some other message.
pub(crate) fn heard_simulator(packet: &IncomingPacket) -> Result<Option<Heard>, String> {
    if packet.id != ChatFromSimulator::ID {
        return Ok(None);
    }
    let value = packet
        .decode::<ChatFromSimulator>()
        .map_err(|_| "invalid ChatFromSimulator".to_string())?;
    let message = field_str(&value.chat_data.message);
    if role_prefix(&message).is_none() {
        return Ok(None);
    }
    Ok(Some(Heard {
        message,
        shape: simulator_shape(packet, &value)?,
    }))
}

/// The live exchange against the committed Pin9 datagrams.
///
/// `companion_direct` is a Ferroan region: the relay file has Ferrobot's
/// circuit only, so the companion's `ChatFromViewer` and the
/// `ChatFromSimulator` addressed to the companion come from the session.
pub(crate) fn prove(
    records: &[Record],
    companion: &CompanionExchange,
    companion_direct: bool,
) -> Result<String, String> {
    let oracle = load_oracle()?;
    compare_exchange(records, companion, companion_direct, &oracle)
}

fn load_oracle() -> Result<Oracle, String> {
    let path = crate::repo_root().join(FIXTURE);
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("could not read the Pin9 ferrobot chat fixture: {error}"))?;
    oracle_from_bytes(&bytes)
}

fn oracle_from_bytes(bytes: &[u8]) -> Result<Oracle, String> {
    let records = read_complete_prefix(bytes)
        .map_err(|error| format!("the Pin9 ferrobot chat fixture is invalid: {error}"))?;
    check_udp(&records).map_err(|error| format!("the Pin9 ferrobot chat fixture: {error}"))?;
    let hits = collect(&records)?;
    let oracle = Oracle {
        companion_viewer: one("companion ChatFromViewer", &hits.companion_viewer)?,
        companion_simulator: one("companion ChatFromSimulator", &hits.companion_simulator)?,
        ferrobot_viewer: one("Ferrobot ChatFromViewer", &hits.ferrobot_viewer)?,
        ferrobot_simulator: one("Ferrobot ChatFromSimulator", &hits.ferrobot_simulator)?,
    };
    Ok(oracle)
}

/// The four exchange datagrams, copied from the capture. Every copy of a
/// role must already share one shape. `check_udp` runs before the bytes leave.
#[cfg(test)]
fn fixture_bytes(records: &[Record]) -> Result<Vec<u8>, String> {
    let hits = collect(records)?;
    let picked = [
        first_datagram("companion ChatFromViewer", &hits.companion_viewer)?,
        first_datagram("companion ChatFromSimulator", &hits.companion_simulator)?,
        first_datagram("Ferrobot ChatFromViewer", &hits.ferrobot_viewer)?,
        first_datagram("Ferrobot ChatFromSimulator", &hits.ferrobot_simulator)?,
    ];
    check_udp(&picked).map_err(|error| format!("the selected chat datagrams: {error}"))?;
    write_capture(&picked).map_err(|error| format!("could not store the chat datagrams: {error}"))
}

fn compare_exchange(
    records: &[Record],
    companion: &CompanionExchange,
    companion_direct: bool,
    oracle: &Oracle,
) -> Result<String, String> {
    let hits = collect(records)?;
    if !client_request_matches(companion.sent, oracle.companion_viewer) {
        return Err(format!(
            "the companion ChatFromViewer {sent:?} differs from the Pin9 capture {want:?}",
            sent = companion.sent,
            want = oracle.companion_viewer
        ));
    }
    if !companion_direct {
        expect_viewer(
            "companion ChatFromViewer",
            &hits.companion_viewer,
            oracle.companion_viewer,
        )?;
        expect_shape(
            "Ferrobot ChatFromSimulator",
            &hits.ferrobot_simulator,
            oracle.ferrobot_simulator,
        )?;
    } else if !hits.companion_viewer.is_empty() || !hits.ferrobot_simulator.is_empty() {
        // A direct companion is absent from the relay. A copy that is here
        // still has to match.
        if !hits.companion_viewer.is_empty() {
            expect_viewer(
                "companion ChatFromViewer",
                &hits.companion_viewer,
                oracle.companion_viewer,
            )?;
        }
        if !hits.ferrobot_simulator.is_empty() {
            expect_shape(
                "Ferrobot ChatFromSimulator",
                &hits.ferrobot_simulator,
                oracle.ferrobot_simulator,
            )?;
        }
    }
    expect_shape(
        "companion ChatFromSimulator",
        &hits.companion_simulator,
        oracle.companion_simulator,
    )?;
    expect_viewer(
        "Ferrobot ChatFromViewer",
        &hits.ferrobot_viewer,
        oracle.ferrobot_viewer,
    )?;
    let mut heard_ferrobot = false;
    for heard in &companion.heard {
        let want = if heard.message.starts_with(COMPANION_PREFIX) {
            oracle.companion_simulator
        } else if heard.message.starts_with(FERROBOT_PREFIX) {
            heard_ferrobot = true;
            oracle.ferrobot_simulator
        } else {
            continue;
        };
        if heard.shape != want {
            return Err(format!(
                "a ChatFromSimulator the companion decoded ({got:?}) differs from the Pin9 capture ({want:?})",
                got = heard.shape
            ));
        }
    }
    if !heard_ferrobot {
        return Err(
            "the companion decoded no ChatFromSimulator of Ferrobot's local chat".to_string(),
        );
    }
    Ok(pass_line(oracle))
}

fn pass_line(oracle: &Oracle) -> String {
    let viewer = &oracle.companion_viewer;
    let simulator = &oracle.companion_simulator;
    let same = viewer.channel == oracle.ferrobot_viewer.channel
        && viewer.type_ == oracle.ferrobot_viewer.type_
        && viewer.range_m == oracle.ferrobot_viewer.range_m
        && viewer.reliable == oracle.ferrobot_viewer.reliable
        && simulator == &oracle.ferrobot_simulator;
    if !same {
        return format!(
            "ferrobot chat bytes: companion ChatFromViewer channel {} type {} ({} m), Ferrobot ChatFromViewer channel {} type {} ({} m), ChatFromSimulator of the companion's text type {} ({} m), ChatFromSimulator of Ferrobot's text type {} ({} m); match the Pin9 C# ferrobot capture",
            viewer.channel,
            viewer.type_,
            viewer.range_m,
            oracle.ferrobot_viewer.channel,
            oracle.ferrobot_viewer.type_,
            oracle.ferrobot_viewer.range_m,
            simulator.chat_type,
            simulator.range_m,
            oracle.ferrobot_simulator.chat_type,
            oracle.ferrobot_simulator.range_m
        );
    }
    let simulator_code = if simulator.zerocoded {
        "zero-coded"
    } else {
        "not zero-coded"
    };
    format!(
        "ferrobot chat bytes: ChatFromViewer channel {channel} type {type_} ({name}, {range} m, {reliable}) both ways and ChatFromSimulator type {chat_type} ({sim_name}, {sim_range} m, source {source}, audible {audible}, {sim_reliable}, {simulator_code}) both ways match the Pin9 C# ferrobot capture",
        channel = viewer.channel,
        type_ = viewer.type_,
        name = type_name(viewer.type_),
        range = viewer.range_m,
        reliable = reliable_word(viewer.reliable),
        chat_type = simulator.chat_type,
        sim_name = type_name(simulator.chat_type),
        sim_range = simulator.range_m,
        source = simulator.source_type,
        audible = simulator.audible,
        sim_reliable = reliable_word(simulator.reliable),
    )
}

fn type_name(chat_type: u8) -> &'static str {
    match chat_type {
        0 => "whisper",
        1 => "say",
        2 => "shout",
        _ => "other",
    }
}

fn reliable_word(reliable: bool) -> &'static str {
    if reliable { "reliable" } else { "not reliable" }
}

struct Hit<T> {
    shape: T,
    #[cfg(test)]
    datagram: Record,
}

struct Hits {
    companion_viewer: Vec<Hit<ViewerShape>>,
    companion_simulator: Vec<Hit<SimulatorShape>>,
    ferrobot_viewer: Vec<Hit<ViewerShape>>,
    ferrobot_simulator: Vec<Hit<SimulatorShape>>,
}

fn collect(records: &[Record]) -> Result<Hits, String> {
    let mut hits = Hits {
        companion_viewer: Vec::new(),
        companion_simulator: Vec::new(),
        ferrobot_viewer: Vec::new(),
        ferrobot_simulator: Vec::new(),
    };
    for record in records {
        if !matches!(record.kind, Kind::UdpIn | Kind::UdpOut) {
            continue;
        }
        let Ok(packet) = parse_packet(&record.bytes) else {
            continue;
        };
        if packet.id == ChatFromViewer::ID {
            let value = packet
                .decode::<ChatFromViewer>()
                .map_err(|_| "invalid ChatFromViewer".to_string())?;
            let text = field_str(&value.chat_data.message);
            let Some(speaker) = role_prefix(&text) else {
                continue;
            };
            let shape = viewer_shape(&packet, &value)?;
            match speaker {
                Speaker::Companion => push_viewer(&mut hits.companion_viewer, shape, record)?,
                Speaker::Ferrobot => push_viewer(&mut hits.ferrobot_viewer, shape, record)?,
            }
        } else if packet.id == ChatFromSimulator::ID {
            let value = packet
                .decode::<ChatFromSimulator>()
                .map_err(|_| "invalid ChatFromSimulator".to_string())?;
            let text = field_str(&value.chat_data.message);
            let Some(speaker) = role_prefix(&text) else {
                continue;
            };
            let shape = simulator_shape(&packet, &value)?;
            match speaker {
                Speaker::Companion => {
                    push_simulator(&mut hits.companion_simulator, shape, record)?;
                }
                Speaker::Ferrobot => {
                    push_simulator(&mut hits.ferrobot_simulator, shape, record)?;
                }
            }
        }
    }
    Ok(hits)
}

fn push_viewer(
    hits: &mut Vec<Hit<ViewerShape>>,
    shape: ViewerShape,
    record: &Record,
) -> Result<(), String> {
    #[cfg(not(test))]
    let _ = record;
    if let Some(first) = hits.first()
        && first.shape != shape
    {
        return Err(format!(
            "ChatFromViewer copies differ ({:?} then {shape:?})",
            first.shape,
        ));
    }
    hits.push(Hit {
        shape,
        #[cfg(test)]
        datagram: record.clone(),
    });
    Ok(())
}

fn push_simulator(
    hits: &mut Vec<Hit<SimulatorShape>>,
    shape: SimulatorShape,
    record: &Record,
) -> Result<(), String> {
    #[cfg(not(test))]
    let _ = record;
    if let Some(first) = hits.first()
        && first.shape != shape
    {
        return Err(format!(
            "ChatFromSimulator copies differ ({:?} then {shape:?})",
            first.shape,
        ));
    }
    hits.push(Hit {
        shape,
        #[cfg(test)]
        datagram: record.clone(),
    });
    Ok(())
}

fn viewer_shape(packet: &IncomingPacket, value: &ChatFromViewer) -> Result<ViewerShape, String> {
    if !packet.extra.is_empty() {
        return Err("ChatFromViewer has an extra header".to_string());
    }
    Ok(ViewerShape {
        channel: value.chat_data.channel,
        type_: value.chat_data.type_,
        range_m: range_metres(value.chat_data.type_)?,
        reliable: packet.reliable(),
        zerocoded: packet.flags & PacketFlags::ZEROCODED != 0,
    })
}

fn simulator_shape(
    packet: &IncomingPacket,
    value: &ChatFromSimulator,
) -> Result<SimulatorShape, String> {
    if !packet.extra.is_empty() {
        return Err("ChatFromSimulator has an extra header".to_string());
    }
    Ok(SimulatorShape {
        chat_type: value.chat_data.chat_type,
        range_m: range_metres(value.chat_data.chat_type)?,
        source_type: value.chat_data.source_type,
        audible: value.chat_data.audible,
        reliable: packet.reliable(),
        zerocoded: packet.flags & PacketFlags::ZEROCODED != 0,
    })
}

#[derive(Clone, Copy)]
enum Speaker {
    Companion,
    Ferrobot,
}

fn role_prefix(text: &str) -> Option<Speaker> {
    if text.starts_with(COMPANION_PREFIX) {
        Some(Speaker::Companion)
    } else if text.starts_with(FERROBOT_PREFIX) {
        Some(Speaker::Ferrobot)
    } else {
        None
    }
}

fn one<T: Copy>(name: &str, hits: &[Hit<T>]) -> Result<T, String> {
    let Some(hit) = hits.first() else {
        return Err(format!("the Pin9 capture has no {name}"));
    };
    if hits.len() != 1 {
        return Err(format!(
            "the Pin9 chat fixture has {} {name} datagrams, not one",
            hits.len()
        ));
    }
    Ok(hit.shape)
}

#[cfg(test)]
fn first_datagram<T>(name: &str, hits: &[Hit<T>]) -> Result<Record, String> {
    hits.first()
        .map(|hit| hit.datagram.clone())
        .ok_or_else(|| format!("the capture has no {name}"))
}

/// Channel, type, distance and reliability. Either client zero-coding is allowed.
fn client_request_matches(sent: ViewerShape, want: ViewerShape) -> bool {
    sent.channel == want.channel
        && sent.type_ == want.type_
        && sent.range_m == want.range_m
        && sent.reliable == want.reliable
}

fn expect_viewer(name: &str, hits: &[Hit<ViewerShape>], want: ViewerShape) -> Result<(), String> {
    let Some(hit) = hits.first() else {
        return Err(format!("the capture has no {name}"));
    };
    if !client_request_matches(hit.shape, want) {
        return Err(format!(
            "{name} {got:?} differs from the Pin9 capture {want:?}",
            got = hit.shape
        ));
    }
    Ok(())
}

fn expect_shape<T: Copy + PartialEq + std::fmt::Debug>(
    name: &str,
    hits: &[Hit<T>],
    want: T,
) -> Result<(), String> {
    let Some(hit) = hits.first() else {
        return Err(format!("the capture has no {name}"));
    };
    if hit.shape != want {
        return Err(format!(
            "{name} {got:?} differs from the Pin9 capture {want:?}",
            got = hit.shape
        ));
    }
    Ok(())
}

/// The four datagrams, redacted. `fixture_bytes` has already run `check_udp`
/// on the unredacted selection. Scrubbing must not change a compared field.
#[cfg(test)]
fn published_fixture(records: &[Record]) -> Result<Vec<u8>, String> {
    let raw = fixture_bytes(records)?;
    let selected = read_complete_prefix(&raw)
        .map_err(|error| format!("the selected chat datagrams are invalid: {error}"))?;
    let before = collect(&selected)?;
    let redacted = ferroan_capture::redact_records(&selected)
        .map_err(|error| format!("could not redact the chat datagrams: {error}"))?;
    check_udp(&redacted).map_err(|error| format!("the redacted chat datagrams: {error}"))?;
    let after = collect(&redacted)?;
    same_shape(
        "companion ChatFromViewer",
        &before.companion_viewer,
        &after.companion_viewer,
    )?;
    same_shape(
        "companion ChatFromSimulator",
        &before.companion_simulator,
        &after.companion_simulator,
    )?;
    same_shape(
        "Ferrobot ChatFromViewer",
        &before.ferrobot_viewer,
        &after.ferrobot_viewer,
    )?;
    same_shape(
        "Ferrobot ChatFromSimulator",
        &before.ferrobot_simulator,
        &after.ferrobot_simulator,
    )?;
    write_capture(&redacted).map_err(|error| format!("could not store the chat datagrams: {error}"))
}

#[cfg(test)]
fn same_shape<T: PartialEq + std::fmt::Debug>(
    name: &str,
    before: &[Hit<T>],
    after: &[Hit<T>],
) -> Result<(), String> {
    match (before.first(), after.first()) {
        (Some(left), Some(right))
            if before.len() == 1 && after.len() == 1 && left.shape == right.shape =>
        {
            Ok(())
        }
        _ => Err(format!("{name} changed when the datagram was redacted")),
    }
}

/// Read a raw `ferrobot grid` capture and write the redacted four datagrams.
///
/// Set `FERROBOT_CHAT_CAPTURE` to the raw capture and `FERROBOT_CHAT_OUT` to
/// the fixture path. Ordinary runs leave both unset.
#[cfg(test)]
fn export_fixture(capture: &std::path::Path, out: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(capture)
        .map_err(|error| format!("could not read the ferrobot capture: {error}"))?;
    let records = read_complete_prefix(&bytes)
        .map_err(|error| format!("the ferrobot capture is invalid: {error}"))?;
    let fixture = published_fixture(&records)?;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create the fixture directory: {error}"))?;
    }
    std::fs::write(out, fixture)
        .map_err(|error| format!("could not write the chat fixture: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_protocol::Msg;

    fn text(prefix: &str) -> String {
        format!("{prefix}11111111-1111-1111-1111-111111111111")
    }

    fn viewer_record(prefix: &str, channel: i32, type_: u8) -> Record {
        let mut message = ChatFromViewer::default();
        message.chat_data.message = ferroan_protocol::str_field(&text(prefix));
        message.chat_data.channel = channel;
        message.chat_data.type_ = type_;
        let mut bytes = Vec::new();
        ferroan_protocol::build_packet(&message, 1, true, false, &[], &mut bytes);
        Record {
            kind: Kind::UdpIn,
            time_ms: 1,
            bytes,
        }
    }

    fn simulator_record(prefix: &str, chat_type: u8) -> Record {
        let mut message = ChatFromSimulator::default();
        message.chat_data.message = ferroan_protocol::str_field(&text(prefix));
        message.chat_data.chat_type = chat_type;
        message.chat_data.source_type = 1;
        message.chat_data.audible = 1;
        message.chat_data.from_name = ferroan_protocol::str_field("A");
        let mut bytes = Vec::new();
        ferroan_protocol::build_packet(&message, 2, true, false, &[], &mut bytes);
        Record {
            kind: Kind::UdpOut,
            time_ms: 2,
            bytes,
        }
    }

    fn say_chat(prefix: &str) -> ChatFromViewer {
        let mut message = ChatFromViewer::default();
        message.chat_data.message = ferroan_protocol::str_field(&text(prefix));
        message.chat_data.channel = 0;
        message.chat_data.type_ = 1;
        message
    }

    fn sent_say() -> ViewerShape {
        viewer_sent(&say_chat(COMPANION_PREFIX)).unwrap()
    }

    fn say_oracle() -> Oracle {
        let viewer = sent_say();
        Oracle {
            companion_viewer: viewer,
            companion_simulator: SimulatorShape {
                chat_type: 1,
                range_m: 20,
                source_type: 1,
                audible: 1,
                reliable: true,
                zerocoded: false,
            },
            ferrobot_viewer: viewer,
            ferrobot_simulator: SimulatorShape {
                chat_type: 1,
                range_m: 20,
                source_type: 1,
                audible: 1,
                reliable: true,
                zerocoded: false,
            },
        }
    }

    fn exchange_records() -> Vec<Record> {
        vec![
            viewer_record(COMPANION_PREFIX, 0, 1),
            simulator_record(COMPANION_PREFIX, 1),
            viewer_record(FERROBOT_PREFIX, 0, 1),
            simulator_record(FERROBOT_PREFIX, 1),
        ]
    }

    fn companion_heard(records: &[Record]) -> CompanionExchange {
        let packet = parse_packet(&records[3].bytes).unwrap();
        let heard = heard_simulator(&packet).unwrap().unwrap();
        CompanionExchange {
            sent: sent_say(),
            heard: vec![heard],
        }
    }

    fn sample_simulator() -> SimulatorShape {
        SimulatorShape {
            chat_type: 1,
            range_m: 20,
            source_type: 1,
            audible: 1,
            reliable: true,
            zerocoded: false,
        }
    }

    #[test]
    fn both_client_encodings_are_valid_says() {
        let plain = viewer_sent(&say_chat(COMPANION_PREFIX)).unwrap();
        assert_eq!(plain.channel, 0);
        assert_eq!(plain.type_, 1);
        assert_eq!(plain.range_m, 20);
        assert!(plain.reliable);
        assert!(plain.zerocoded);

        let mut sparse = ChatFromViewer::default();
        sparse.agent_data.agent_id = uuid::Uuid::from_bytes([0x11; 16]);
        sparse.agent_data.session_id = uuid::Uuid::from_bytes([0x22; 16]);
        sparse.chat_data.type_ = 1;
        sparse.chat_data.channel = 0x0101_0101;
        let mut message = Vec::new();
        for _ in 0..24 {
            message.push(0x01);
            message.push(0x00);
        }
        sparse.chat_data.message = message;
        let shape = viewer_sent(&sparse).unwrap();
        assert_eq!(shape.channel, 0x0101_0101);
        assert_eq!(shape.type_, 1);
        assert_eq!(shape.range_m, 20);
        assert!(shape.reliable);
        assert!(!shape.zerocoded);
    }

    #[test]
    fn the_companion_keeps_the_two_required_says() {
        let outgoing = text(COMPANION_PREFIX);
        let incoming = text(FERROBOT_PREFIX);
        let shape = sample_simulator();
        let echo = Heard {
            message: outgoing.clone(),
            shape,
        };
        let reply = Heard {
            message: incoming.clone(),
            shape,
        };
        let other = Heard {
            message: format!("{FERROBOT_PREFIX}dddddddd-dddd-4ddd-8ddd-dddddddddddd"),
            shape,
        };
        let mut kept = Vec::new();
        keep_heard(&mut kept, echo.clone(), &outgoing, &incoming).unwrap();
        keep_heard(&mut kept, echo, &outgoing, &incoming).unwrap();
        keep_heard(&mut kept, other, &outgoing, &incoming).unwrap();
        keep_heard(&mut kept, reply, &outgoing, &incoming).unwrap();
        assert_eq!(kept.len(), KEPT_CHAT_MESSAGES);
        assert_eq!(kept[0].message, outgoing);
        assert_eq!(kept[1].message, incoming);
    }

    #[test]
    fn an_oversized_companion_say_is_refused() {
        let outgoing = "x".repeat(KEPT_CHAT_BYTES + 1);
        let mut kept = Vec::new();
        let error = keep_heard(
            &mut kept,
            Heard {
                message: outgoing.clone(),
                shape: sample_simulator(),
            },
            &outgoing,
            "no",
        )
        .unwrap_err();
        assert!(error.contains("bot.ferrobot-chat"), "{error}");
        assert!(kept.is_empty());
    }

    #[test]
    fn the_pin9_fixture_is_a_channel_zero_say_both_ways() {
        let oracle = load_oracle().unwrap();
        let line = pass_line(&oracle);
        assert_eq!(
            line,
            "ferrobot chat bytes: ChatFromViewer channel 0 type 1 (say, 20 m, reliable) both ways and ChatFromSimulator type 1 (say, 20 m, source 1, audible 1, reliable, not zero-coded) both ways match the Pin9 C# ferrobot capture"
        );
        for viewer in [oracle.companion_viewer, oracle.ferrobot_viewer] {
            assert_eq!(viewer.channel, 0);
            assert_eq!(viewer.type_, 1);
            assert_eq!(viewer.range_m, 20);
            assert!(viewer.reliable);
            assert!(!viewer.zerocoded);
        }
        for simulator in [oracle.companion_simulator, oracle.ferrobot_simulator] {
            assert_eq!(simulator.chat_type, 1);
            assert_eq!(simulator.range_m, 20);
            assert_eq!(simulator.source_type, 1);
            assert_eq!(simulator.audible, 1);
            assert!(simulator.reliable);
            assert!(!simulator.zerocoded);
        }
    }

    #[test]
    fn a_zero_coded_direct_companion_request_leaves_the_client_encoding_off_the_pass_line() {
        let bytes = std::fs::read(crate::repo_root().join(FIXTURE)).unwrap();
        let records = read_complete_prefix(&bytes).unwrap();
        let oracle = load_oracle().unwrap();
        let mut sent = oracle.companion_viewer;
        assert!(!sent.zerocoded);
        sent.zerocoded = true;
        let heard = records
            .iter()
            .find_map(|record| {
                let packet = parse_packet(&record.bytes).ok()?;
                let heard = heard_simulator(&packet).ok()??;
                heard.message.starts_with(FERROBOT_PREFIX).then_some(heard)
            })
            .unwrap();
        let line = compare_exchange(
            &records,
            &CompanionExchange {
                sent,
                heard: vec![heard],
            },
            true,
            &oracle,
        )
        .unwrap();
        let viewer = line.split(" and ChatFromSimulator").next().unwrap();
        assert!(!viewer.contains("zero-coded"), "{line}");
        assert!(
            line.contains(
                "ChatFromSimulator type 1 (say, 20 m, source 1, audible 1, reliable, not zero-coded) both ways"
            ),
            "{line}"
        );
    }

    #[test]
    fn say_is_twenty_metres_and_a_typing_type_has_no_range() {
        assert_eq!(range_metres(0).unwrap(), 10);
        assert_eq!(range_metres(1).unwrap(), 20);
        assert_eq!(range_metres(2).unwrap(), 100);
        assert!(range_metres(4).is_err());
    }

    #[test]
    fn both_directions_match_when_the_packets_are_a_channel_zero_say() {
        let records = exchange_records();
        let oracle = say_oracle();
        let line = compare_exchange(&records, &companion_heard(&records), false, &oracle).unwrap();
        assert_eq!(
            line,
            "ferrobot chat bytes: ChatFromViewer channel 0 type 1 (say, 20 m, reliable) both ways and ChatFromSimulator type 1 (say, 20 m, source 1, audible 1, reliable, not zero-coded) both ways match the Pin9 C# ferrobot capture"
        );
        const { assert!(ChatFromViewer::ZEROCODED) };
        const { assert!(!ChatFromSimulator::ZEROCODED) };
    }

    #[test]
    fn a_direct_companion_omits_its_own_circuit_and_still_matches() {
        let records = vec![
            simulator_record(COMPANION_PREFIX, 1),
            viewer_record(FERROBOT_PREFIX, 0, 1),
        ];
        let oracle = say_oracle();
        let companion = CompanionExchange {
            sent: sent_say(),
            heard: vec![Heard {
                message: text(FERROBOT_PREFIX),
                shape: oracle.ferrobot_simulator,
            }],
        };
        let line = compare_exchange(&records, &companion, true, &oracle).unwrap();
        assert!(line.contains("both ways"));
    }

    #[test]
    fn a_whisper_does_not_match_the_say() {
        let mut records = exchange_records();
        records[2] = viewer_record(FERROBOT_PREFIX, 0, 0);
        let error = compare_exchange(&records, &companion_heard(&records), false, &say_oracle())
            .unwrap_err();
        assert!(error.contains("Ferrobot ChatFromViewer"), "{error}");
        assert!(error.contains("10"), "{error}");
    }

    #[test]
    fn a_direct_companion_that_never_hears_ferrobot_fails() {
        let records = vec![
            simulator_record(COMPANION_PREFIX, 1),
            viewer_record(FERROBOT_PREFIX, 0, 1),
        ];
        let companion = CompanionExchange {
            sent: sent_say(),
            heard: Vec::new(),
        };
        let error = compare_exchange(&records, &companion, true, &say_oracle()).unwrap_err();
        assert!(error.contains("no ChatFromSimulator"), "{error}");
    }

    #[test]
    fn the_selected_datagrams_reencode_and_keep_the_captured_bytes() {
        let records = exchange_records();
        let bytes = fixture_bytes(&records).unwrap();
        let stored = read_complete_prefix(&bytes).unwrap();
        check_udp(&stored).unwrap();
        assert_eq!(stored.len(), 4);
        assert_eq!(stored[0].bytes, records[0].bytes);
        assert_eq!(stored[1].bytes, records[1].bytes);
        assert_eq!(stored[2].bytes, records[2].bytes);
        assert_eq!(stored[3].bytes, records[3].bytes);
    }

    #[test]
    fn write_the_pin9_fixture_when_asked() {
        let Ok(capture) = std::env::var("FERROBOT_CHAT_CAPTURE") else {
            return;
        };
        let out = std::env::var("FERROBOT_CHAT_OUT").unwrap();
        export_fixture(std::path::Path::new(&capture), std::path::Path::new(&out)).unwrap();
    }
}
