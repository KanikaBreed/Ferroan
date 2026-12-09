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
//   Source/OpenSim.Region.CoreModules/Avatar/Chat/ChatModule.cs
//     (OnChatFromClient, DeliverChatToAvatars, TrySendChatMessage)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (SendChatMessage, SendAgentAlertMessage)
//   KanikaBreed/OpenSim-Tranquillity @ c70fee205f64ee8672a8d607cef6a733931da951
// Viewer chat channels and delivery to active clients follow ChatModule.cs and
// Source/OpenSim.Framework/ChatTypeEnum.cs at c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// Chat message bytes follow LLClientView.SendChatMessage at the same Pin8 revision.
// The seat map and the outbound queue are new Rust. Parcel hide, the god
// prefix and instant messages are not ported. An object say on channel 0
// uses this same seat queue and the 20 m say range. Distances are the
// ChatModule defaults (whisper 10 m, say 20 m, shout 100 m), not INI keys.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Public and debug chat from avatars connected to one region.
//!
//! A whisper, say or shout is limited to 10 m, 20 m or 100 m. Typing and any
//! other channel-0 type have no distance cap, as `TrySendChatMessage` does
//! when `maxDistSQ` stays negative. DEBUG_CHANNEL reaches every connected
//! avatar with a scene pose as chat type 6. The caller provides positions from
//! the scene. The production freeze set stays empty.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use ferroan_protocol::msgs::{AgentAlertMessage, ChatFromSimulator};
use ferroan_protocol::str_field;
use glam::Vec3;
use tokio::sync::mpsc;
use uuid::Uuid;

const WHISPER: u8 = 0;
const SAY: u8 = 1;
const SHOUT: u8 = 2;
const START_TYPING: u8 = 4;
const STOP_TYPING: u8 = 5;
pub(crate) const DEBUG_CHANNEL: i32 = i32::MAX;
const DEBUG_CHAT_TYPE: u8 = 6;
const SOURCE_AGENT: u8 = 1;
const AUDIBLE_FULLY: u8 = 1;
const WHISPER_SQ: f32 = 10.0 * 10.0;
const SAY_SQ: f32 = 20.0 * 20.0;
const SHOUT_SQ: f32 = 100.0 * 100.0;
/// `ChatModule` cuts a message longer than this many UTF-16 code units.
const CUT_OVER: usize = 1100;
const CUT_TO: usize = 1000;
const OUTBOUND_QUEUE: usize = 64;
const FREEZE_ALERT: &str = "/You may not talk as you are frozen.";

#[derive(Debug, Clone)]
pub(crate) enum ViewerBound {
    Chat(ChatFromSimulator),
    Alert(AgentAlertMessage),
}

#[derive(Clone)]
struct Seat {
    generation: u64,
    name: String,
    frozen: bool,
    tx: mpsc::Sender<ViewerBound>,
}

impl Seat {
    fn send(&self, packet: ViewerBound) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.tx.try_send(packet) {
            ferroan_diag::drop_bound(
                ferroan_diag::CLIENT_CHAT_QUEUE,
                ferroan_diag::Kind::Hard,
                OUTBOUND_QUEUE as u64,
                OUTBOUND_QUEUE as u64 + 1,
                "local chat",
            );
        }
    }
}

struct Hub {
    seats: Mutex<Arc<HashMap<Uuid, Seat>>>,
    next_generation: AtomicU64,
}

/// Avatars that can hear local chat. Cloning shares the seat map.
#[derive(Clone)]
pub(crate) struct RegionChat {
    hub: Arc<Hub>,
}

/// One seated avatar. Dropping it removes only this registration.
pub(crate) struct ChatSeat {
    pub(crate) hub: RegionChat,
    /// Removes this avatar when the serve ends. Drop is the only use.
    _guard: SeatGuard,
    pub(crate) rx: mpsc::Receiver<ViewerBound>,
}

struct SeatGuard {
    hub: RegionChat,
    id: Uuid,
    generation: u64,
}

impl Drop for SeatGuard {
    fn drop(&mut self) {
        let mut seats = self
            .hub
            .hub
            .seats
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if seats
            .get(&self.id)
            .is_some_and(|seat| seat.generation == self.generation)
        {
            Arc::make_mut(&mut seats).remove(&self.id);
        }
    }
}

impl RegionChat {
    pub(crate) fn new() -> Self {
        Self {
            hub: Arc::new(Hub {
                seats: Mutex::default(),
                next_generation: AtomicU64::new(1),
            }),
        }
    }

    pub(crate) fn seat(&self, id: Uuid, name: String) -> ChatSeat {
        let (tx, rx) = mpsc::channel(OUTBOUND_QUEUE);
        let generation = self.hub.next_generation.fetch_add(1, Ordering::Relaxed);
        let mut seats = self
            .hub
            .seats
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        Arc::make_mut(&mut seats).insert(
            id,
            Seat {
                generation,
                name,
                frozen: false,
                tx,
            },
        );
        ChatSeat {
            hub: self.clone(),
            _guard: SeatGuard {
                hub: self.clone(),
                id,
                generation,
            },
            rx,
        }
    }

    /// Test hook. Production never freezes an avatar; parcel freeze is not ported.
    #[cfg(test)]
    pub(crate) fn freeze(&self, id: Uuid, frozen: bool) {
        let mut seats = self
            .hub
            .seats
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(seat) = Arc::make_mut(&mut seats).get_mut(&id) {
            seat.frozen = frozen;
        }
    }

    /// Keep the actual circuits present when the line was spoken. A replacement
    /// can have the same agent id while the frame is answering the pose query.
    ///
    /// This locks the seat map and copies it. The lock is module-private and
    /// no holder of it survives this call: a caller that held the map's lock
    /// across `audience()` would block forever, a `std` `Mutex` not being
    /// reentrant (F002). `publish` and `publish_object` work on the copy and
    /// take no lock.
    pub(crate) fn audience(&self) -> ChatAudience {
        ChatAudience(
            self.hub
                .seats
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone(),
        )
    }
}

/// Seats that can receive a chat datagram. The region builds one from the
/// live circuits and passes it to [`deliver_script_say`].
pub struct ChatAudience(Arc<HashMap<Uuid, Seat>>);

impl ChatAudience {
    /// An audience with no seats. A fresh region start delivers its says
    /// before any viewer circuit exists: the object-say path still builds
    /// the prim's packet, and the empty seat map means nobody receives it.
    /// The chat wiring that supplies the seats from live circuits is a
    /// later row.
    pub fn empty() -> Self {
        ChatAudience(Arc::new(HashMap::new()))
    }

    /// The agents seated in this audience, for the caller's pose lookup.
    pub fn seated_ids(&self) -> Vec<Uuid> {
        self.0.keys().copied().collect()
    }

    /// Deliver one viewer chat line. The caller has already checked the circuit identity.
    /// `places` are the scene poses. An agent with no pose is not in the scene.
    pub(crate) fn publish(
        &self,
        from: Uuid,
        chat_type: u8,
        channel: i32,
        message: &str,
        places: &HashMap<Uuid, [f32; 3]>,
    ) {
        if !matches!(channel, 0 | DEBUG_CHANNEL) {
            return;
        }
        let Some(speaker) = self.0.get(&from) else {
            return;
        };
        let Some(&from_pos) = places.get(&from) else {
            return;
        };
        if speaker.frozen {
            // A frozen sender is told only for real chat. Typing while frozen
            // is not delivered and is not alerted, as C# does since TB37 was
            // fixed (#488, Pin7 `1052cbae82`).
            if !is_typing(chat_type) {
                speaker.send(ViewerBound::Alert(freeze_alert(from)));
            }
            return;
        }
        let chat_type = if channel == DEBUG_CHANNEL {
            DEBUG_CHAT_TYPE
        } else {
            chat_type
        };
        let packet = chat_packet(
            from,
            &speaker.name,
            from_pos,
            chat_type,
            cut_message(message),
        );
        let limit = range_limit(chat_type);
        for (id, seat) in self.0.iter() {
            if let Some(&to) = places.get(id)
                && !limit.is_some_and(|max_sq| distance_squared(from_pos, to) > max_sq)
            {
                seat.send(ViewerBound::Chat(packet.clone()));
            }
        }
    }

    /// Deliver one object say. The packet is already the prim's channel-0
    /// record. A viewer farther than the say range is left out, as
    /// `TrySendChatMessage` leaves out a squared distance above the say cap.
    /// The seat queue is the same `client.chat-queue` an avatar say uses.
    pub(crate) fn publish_object(
        &self,
        packet: &ChatFromSimulator,
        places: &HashMap<Uuid, [f32; 3]>,
    ) {
        let from = [
            packet.chat_data.position.x,
            packet.chat_data.position.y,
            packet.chat_data.position.z,
        ];
        for (id, seat) in self.0.iter() {
            if let Some(&to) = places.get(id)
                && !matches!(
                    SAY_SQ.partial_cmp(&distance_squared(from, to)),
                    Some(std::cmp::Ordering::Less)
                )
            {
                seat.send(ViewerBound::Chat(packet.clone()));
            }
        }
    }
}

/// Where a caller outside the circuit serves reads the region's chat
/// audience when it delivers: the seats of the live circuits at that moment,
/// not a snapshot taken earlier. A say made later than the region start
/// (a script resumed after a sleep) reaches a viewer who arrived in between,
/// as the pin's `ChatModule` checks each present avatar when the say is
/// made (`ChatModule.cs` 451-456).
pub type AudienceSource = Arc<dyn Fn() -> ChatAudience + Send + Sync>;

/// One listener seated on its own seat map, outside any circuit serve. A
/// region's seats come from its live circuits; this is for a caller that
/// checks what an object say delivered without a viewer circuit (tests in
/// the crates that deliver object says).
#[doc(hidden)]
pub struct ChatListener {
    seat: ChatSeat,
}

#[doc(hidden)]
impl ChatListener {
    /// Seat `agent` under `name` on a new seat map.
    pub fn seat(agent: Uuid, name: &str) -> Self {
        ChatListener {
            seat: RegionChat::new().seat(agent, name.to_owned()),
        }
    }

    /// The seat map's audience now: this listener alone.
    pub fn audience(&self) -> ChatAudience {
        self.seat.hub.audience()
    }

    /// The chat packets that reached this listener so far, in order.
    pub fn take(&mut self) -> Vec<ChatFromSimulator> {
        let mut packets = Vec::new();
        while let Ok(bound) = self.seat.rx.try_recv() {
            if let ViewerBound::Chat(packet) = bound {
                packets.push(packet);
            }
        }
        packets
    }
}

/// Take one object say from the scene and queue it for viewers in say range.
///
/// Channel 0 returns the prim packet and queues that same packet. Any other
/// channel, and a missing prim, return `Ok(None)` and queue nothing.
pub fn deliver_script_say(
    frame: &ferroan_scene::TerrainFrame,
    audience: &ChatAudience,
    places: &HashMap<Uuid, [f32; 3]>,
    source: Uuid,
    channel: i32,
    message: &str,
) -> Result<Option<ChatFromSimulator>, ferroan_scene::TerrainError> {
    let packet = frame.object_say(source, channel, message)?;
    if let Some(packet) = &packet {
        audience.publish_object(packet, places);
    }
    Ok(packet)
}

fn is_typing(chat_type: u8) -> bool {
    chat_type == START_TYPING || chat_type == STOP_TYPING
}

fn range_limit(chat_type: u8) -> Option<f32> {
    match chat_type {
        WHISPER => Some(WHISPER_SQ),
        SAY => Some(SAY_SQ),
        SHOUT => Some(SHOUT_SQ),
        _ => None,
    }
}

fn distance_squared(from: [f32; 3], to: [f32; 3]) -> f32 {
    let dx = from[0] - to[0];
    let dy = from[1] - to[1];
    let dz = from[2] - to[2];
    dx * dx + dy * dy + dz * dz
}

/// Keep a message of 1100 UTF-16 code units. A longer one is cut to 1000.
/// A code unit that would cross the cut is left out, so the result stays valid UTF-8.
fn cut_message(message: &str) -> &str {
    if message.encode_utf16().count() <= CUT_OVER {
        return message;
    }
    let mut units = 0usize;
    for (index, ch) in message.char_indices() {
        let width = ch.len_utf16();
        if units + width > CUT_TO {
            return &message[..index];
        }
        units += width;
    }
    message
}

fn chat_packet(
    from: Uuid,
    name: &str,
    position: [f32; 3],
    chat_type: u8,
    message: &str,
) -> ChatFromSimulator {
    let mut packet = ChatFromSimulator::default();
    packet.chat_data.from_name = str_field(name);
    packet.chat_data.source_id = from;
    packet.chat_data.owner_id = from;
    packet.chat_data.source_type = SOURCE_AGENT;
    packet.chat_data.chat_type = chat_type;
    packet.chat_data.audible = AUDIBLE_FULLY;
    packet.chat_data.position = Vec3::from_array(position);
    if !message.is_empty() {
        // StringToBytes1024 reserves the last byte for the terminator.
        packet.chat_data.message = str_field(&message[..message.floor_char_boundary(1023)]);
    }
    packet
}

fn freeze_alert(agent: Uuid) -> AgentAlertMessage {
    let mut alert = AgentAlertMessage::default();
    alert.agent_data.agent_id = agent;
    alert.alert_data.modal = false;
    alert.alert_data.message = str_field(FREEZE_ALERT);
    alert
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_protocol::{Msg, field_str, str_field};
    use std::sync::TryLockError;

    fn take(rx: &mut mpsc::Receiver<ViewerBound>) -> Vec<ViewerBound> {
        let mut out = Vec::new();
        while let Ok(item) = rx.try_recv() {
            out.push(item);
        }
        out
    }

    fn chat_of(items: &[ViewerBound]) -> Vec<&ChatFromSimulator> {
        items
            .iter()
            .filter_map(|item| match item {
                ViewerBound::Chat(packet) => Some(packet),
                ViewerBound::Alert(_) => None,
            })
            .collect()
    }

    fn alerts_of(items: &[ViewerBound]) -> Vec<&AgentAlertMessage> {
        items
            .iter()
            .filter_map(|item| match item {
                ViewerBound::Alert(packet) => Some(packet),
                ViewerBound::Chat(_) => None,
            })
            .collect()
    }

    fn seat_pair() -> (RegionChat, ChatSeat, ChatSeat, Uuid, Uuid) {
        let hub = RegionChat::new();
        let speaker = Uuid::from_u128(1);
        let listener = Uuid::from_u128(2);
        let left = hub.seat(speaker, "Test User".to_string());
        let right = hub.seat(listener, "Chat Bot".to_string());
        (hub, left, right, speaker, listener)
    }

    fn places(at: &[(Uuid, [f32; 3])]) -> HashMap<Uuid, [f32; 3]> {
        at.iter().copied().collect()
    }

    #[test]
    fn a_say_in_range_reaches_both_avatars_with_the_speaker_fields() {
        let (hub, mut speaker, mut listener, speaker_id, listener_id) = seat_pair();
        let here = places(&[
            (speaker_id, [0.0, 0.0, 0.0]),
            (listener_id, [0.0, 0.0, 0.0]),
        ]);
        hub.audience()
            .publish(speaker_id, SAY, 0, "ferroan harness chat", &here);
        for items in [take(&mut speaker.rx), take(&mut listener.rx)] {
            let heard = chat_of(&items);
            assert_eq!(heard.len(), 1);
            assert!(alerts_of(&items).is_empty());
            let packet = heard[0];
            assert_eq!(field_str(&packet.chat_data.from_name), "Test User");
            assert_eq!(packet.chat_data.source_id, speaker_id);
            assert_eq!(packet.chat_data.owner_id, speaker_id);
            assert_eq!(packet.chat_data.source_type, SOURCE_AGENT);
            assert_eq!(packet.chat_data.chat_type, SAY);
            assert_eq!(packet.chat_data.audible, AUDIBLE_FULLY);
            assert_eq!(packet.chat_data.position, Vec3::ZERO);
            assert_eq!(packet.chat_data.message, b"ferroan harness chat\0".to_vec());
        }
        const {
            assert!(!ChatFromSimulator::ZEROCODED);
            assert!(!AgentAlertMessage::ZEROCODED);
        }
    }

    #[test]
    fn whisper_say_and_shout_stop_at_their_squared_distances() {
        let (hub, mut speaker, mut listener, speaker_id, listener_id) = seat_pair();
        let cases = [
            (WHISPER, [10.0, 0.0, 0.0], [10.0, 1.0, 0.0]),
            (SAY, [20.0, 0.0, 0.0], [20.0, 1.0, 0.0]),
            (SHOUT, [100.0, 0.0, 0.0], [100.0, 1.0, 0.0]),
        ];
        for (chat_type, inside, outside) in cases {
            let near = places(&[(speaker_id, [0.0, 0.0, 0.0]), (listener_id, inside)]);
            hub.audience()
                .publish(speaker_id, chat_type, 0, "near", &near);
            assert_eq!(chat_of(&take(&mut listener.rx)).len(), 1, "{chat_type}");
            assert_eq!(chat_of(&take(&mut speaker.rx)).len(), 1, "{chat_type}");
            let far = places(&[(speaker_id, [0.0, 0.0, 0.0]), (listener_id, outside)]);
            hub.audience()
                .publish(speaker_id, chat_type, 0, "far", &far);
            assert!(chat_of(&take(&mut listener.rx)).is_empty(), "{chat_type}");
            let own_items = take(&mut speaker.rx);
            let own = chat_of(&own_items);
            assert_eq!(own.len(), 1, "{chat_type}");
            assert_eq!(field_str(&own[0].chat_data.message), "far");
        }
    }

    #[test]
    fn typing_has_no_distance_cap_and_other_channels_are_dropped() {
        let (hub, mut speaker, mut listener, speaker_id, listener_id) = seat_pair();
        let far = places(&[
            (speaker_id, [0.0, 0.0, 0.0]),
            (listener_id, [500.0, 0.0, 0.0]),
        ]);
        hub.audience()
            .publish(speaker_id, START_TYPING, 0, "", &far);
        hub.audience().publish(speaker_id, STOP_TYPING, 0, "", &far);
        assert_eq!(chat_of(&take(&mut listener.rx)).len(), 2);
        assert_eq!(chat_of(&take(&mut speaker.rx)).len(), 2);
        hub.audience().publish(speaker_id, SAY, 1, "private", &far);
        assert!(take(&mut listener.rx).is_empty());
        assert!(take(&mut speaker.rx).is_empty());
        hub.audience()
            .publish(Uuid::from_u128(9), SAY, 0, "missing", &far);
        assert!(take(&mut listener.rx).is_empty());
    }

    #[test]
    fn debug_channel_converts_a_whisper_to_type_six_across_the_region() {
        let (hub, mut speaker, mut listener, from, to) = seat_pair();
        let far = places(&[(from, [0.0; 3]), (to, [250.0, 250.0, 0.0])]);
        hub.audience()
            .publish(from, WHISPER, i32::MAX, "debug", &far);
        for seat in [&mut speaker, &mut listener] {
            let ViewerBound::Chat(chat) = seat.rx.try_recv().unwrap() else {
                panic!("expected chat")
            };
            assert_eq!(chat.chat_data.chat_type, 6);
            assert_eq!(chat.chat_data.source_type, SOURCE_AGENT);
            assert_eq!(chat.chat_data.source_id, from);
            assert_eq!(chat.chat_data.owner_id, from);
            assert_eq!(field_str(&chat.chat_data.message), "debug");
        }
    }

    #[test]
    fn a_reconnected_listener_does_not_inherit_a_line_waiting_for_positions() {
        let (hub, _speaker, listener, from, to) = seat_pair();
        let audience = hub.audience();
        let here = places(&[(from, [0.0; 3]), (to, [0.0; 3])]);
        drop(listener);
        let mut replacement = hub.seat(to, "Chat Bot".into());
        audience.publish(from, SAY, 0, "before reconnect", &here);
        hub.audience()
            .publish(from, SAY, 0, "after reconnect", &here);
        let items = take(&mut replacement.rx);
        let heard = chat_of(&items);
        assert_eq!(heard.len(), 1);
        assert_eq!(field_str(&heard[0].chat_data.message), "after reconnect");
    }

    #[test]
    fn a_message_longer_than_1100_utf16_units_is_cut_to_1000() {
        let (hub, mut speaker, mut listener, speaker_id, listener_id) = seat_pair();
        let here = places(&[
            (speaker_id, [0.0, 0.0, 0.0]),
            (listener_id, [0.0, 0.0, 0.0]),
        ]);
        let kept = "a".repeat(1100);
        hub.audience().publish(speaker_id, SAY, 0, &kept, &here);
        let kept_items = take(&mut listener.rx);
        let heard = chat_of(&kept_items);
        assert_eq!(heard[0].chat_data.message, str_field(&"a".repeat(1023)));
        let _ = take(&mut speaker.rx);
        let long = "b".repeat(1101);
        hub.audience().publish(speaker_id, SAY, 0, &long, &here);
        let cut_items = take(&mut listener.rx);
        let heard = chat_of(&cut_items);
        assert_eq!(heard[0].chat_data.message, str_field(&"b".repeat(1000)));
    }

    #[test]
    fn multibyte_chat_ends_at_a_utf8_boundary_before_the_nul() {
        let prefix = format!("{}a", "界".repeat(340));
        let message = format!("{prefix}界");
        let packet = chat_packet(Uuid::nil(), "Test User", [0.0; 3], SAY, &message);
        assert_eq!(packet.chat_data.message, str_field(&prefix));
    }

    #[test]
    fn empty_typing_messages_have_zero_wire_length() {
        for kind in [START_TYPING, STOP_TYPING] {
            let packet = chat_packet(Uuid::nil(), "Test User", [0.0; 3], kind, "");
            assert!(packet.chat_data.message.is_empty());
        }
    }

    #[test]
    fn a_full_chat_queue_reports_the_drop_only_for_that_viewer() {
        let (hub, mut speaker, mut listener, from, to) = seat_pair();
        let here = places(&[(from, [0.0; 3]), (to, [0.0; 3])]);
        let audience = hub.audience();
        for _ in 0..OUTBOUND_QUEUE {
            audience.publish(from, SAY, 0, "queued", &here);
            speaker.rx.try_recv().unwrap();
        }
        audience.publish(from, SAY, 0, "overflow", &here);
        let delivered = take(&mut speaker.rx);
        assert_eq!(chat_of(&delivered)[0].chat_data.message, b"overflow\0");
        let queued = take(&mut listener.rx);
        assert_eq!(queued.len(), OUTBOUND_QUEUE);
        assert!(
            chat_of(&queued)
                .iter()
                .all(|p| p.chat_data.message == b"queued\0")
        );
        assert!(
            ferroan_diag::metrics().lines().any(|line| line
                == r#"ferroan_limit_hits_total{limit="client.chat-queue",action="drop"} 1"#)
        );
    }

    /// F002: the generated test held the seat map's lock across
    /// `hub.audience()`, which locks the same mutex. A `std` `Mutex` is not
    /// reentrant, so that closure blocked forever before it reached
    /// `publish`; the input bytes never ran. `publish` completes on the
    /// finding's input through the normal seat API.
    ///
    /// The outbound assertion follows the viewer path: `field_str` stops at
    /// the first NUL, so the finding's message field decodes to the empty
    /// text, and the empty text publishes a zero-byte message field. Pin9
    /// writes the same zero bytes from the other direction: its inbound
    /// `BytesToString` (LLClientView.cs:9077) yields a string whose first
    /// character is the NUL, and `StringToBytes1024` in `SendChatMessage`
    /// (LLClientView.cs:1137) breaks at that first NUL character, so the
    /// length is 0 and the field carries no message bytes (probe: the f002
    /// chain, BytesToString -> StringToBytes1024, length 0). The lossy
    /// decode of the saved bytes is not what the viewer path publishes.
    #[test]
    fn f002_chat_publish() {
        let input = [0x00u8, 0x00, 0xb7, 0xb7];
        // The viewer path decodes the packet's message field with field_str.
        let text = field_str(&input);
        assert!(
            text.is_empty(),
            "the leading NUL decodes to empty: {text:?}"
        );
        let (hub, mut speaker, mut listener, from, to) = seat_pair();
        let here = places(&[(from, [0.0; 3]), (to, [0.0; 3])]);
        hub.audience().publish(from, SAY, 0, &text, &here);
        for rx in [&mut speaker.rx, &mut listener.rx] {
            let items = take(rx);
            let heard = chat_of(&items);
            assert_eq!(heard.len(), 1);
            assert!(heard[0].chat_data.message.is_empty());
        }
        // The seat map's lock is module-private and no caller holds it across
        // `audience()`. This shows why holding it there would block.
        let _seats = hub.hub.seats.lock().unwrap();
        assert!(matches!(
            hub.hub.seats.try_lock(),
            Err(TryLockError::WouldBlock)
        ));
    }

    #[test]
    fn a_frozen_sender_is_alerted_only_for_real_chat() {
        let (hub, mut speaker, mut listener, speaker_id, listener_id) = seat_pair();
        let here = places(&[
            (speaker_id, [0.0, 0.0, 0.0]),
            (listener_id, [0.0, 0.0, 0.0]),
        ]);
        hub.freeze(speaker_id, true);
        hub.audience().publish(speaker_id, SAY, 0, "hello", &here);
        let own = take(&mut speaker.rx);
        assert!(chat_of(&own).is_empty());
        let alerts = alerts_of(&own);
        assert_eq!(alerts.len(), 1);
        assert!(!alerts[0].alert_data.modal);
        assert_eq!(alerts[0].agent_data.agent_id, speaker_id);
        assert_eq!(
            field_str(&alerts[0].alert_data.message),
            "/You may not talk as you are frozen."
        );
        assert!(take(&mut listener.rx).is_empty());
        hub.audience()
            .publish(speaker_id, START_TYPING, 0, "", &here);
        hub.audience()
            .publish(speaker_id, STOP_TYPING, 0, "", &here);
        assert!(take(&mut speaker.rx).is_empty());
        assert!(take(&mut listener.rx).is_empty());
        hub.freeze(speaker_id, false);
        hub.audience().publish(speaker_id, SAY, 0, "after", &here);
        assert_eq!(chat_of(&take(&mut listener.rx)).len(), 1);
        assert!(alerts_of(&take(&mut speaker.rx)).is_empty());
    }

    #[tokio::test]
    async fn an_object_say_reaches_the_near_viewer_as_the_pin_packet() {
        let lsl = include_bytes!("../../../fixtures/script-default/lsl.txt");
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let prim_at = [12.5_f32, 40.0, 23.0];
        let mut root = ferroan_scene::blank_part();
        root.uuid = source;
        root.name = "Prim".to_owned();
        root.owner_id = owner;
        root.group_position = prim_at;
        root.offset = [3.0, 0.0, 0.0];
        let frame = ferroan_scene::TerrainFrame::with_objects(
            None,
            Arc::new(vec![ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
        )
        .unwrap();
        let near_id = Uuid::from_u128(0x3333);
        let far_id = Uuid::from_u128(0x4444);
        let near_at = [12.5, 50.0, 23.0];
        let far_at = [1.0, 2.0, 3.0];
        let hub = RegionChat::new();
        let mut far = hub.seat(far_id, "Far".to_owned());
        let seated = crate::circuit::SeatedSend::prepare(&hub, near_id, "Near");
        let places = HashMap::from([(near_id, near_at), (far_id, far_at)]);
        let audience = hub.audience();
        let worker = ferroan_scripting::ScriptThread::start().unwrap();
        let script_thread = worker.id();
        let (delivered_tx, delivered_rx) = std::sync::mpsc::channel();
        let (said, ran_on) = worker
            .run_script_with(lsl, true, move |said| {
                let here = std::thread::current().id();
                let message = std::str::from_utf8(&said.message).unwrap_or("");
                let packet =
                    deliver_script_say(&frame, &audience, &places, source, said.channel, message);
                let skipped = deliver_script_say(
                    &frame,
                    &audience,
                    &places,
                    source,
                    said.channel.saturating_add(1),
                    message,
                );
                let _ = delivered_tx.send((here, packet, skipped));
            })
            .unwrap();
        assert_eq!(ran_on, script_thread);
        assert_ne!(ran_on, std::thread::current().id());
        assert_eq!(said.channel, 0);
        assert_eq!(said.message, b"Script running");
        let (delivered_on, packet, skipped) = delivered_rx.recv().unwrap();
        assert_eq!(delivered_on, script_thread);
        let packet = packet.unwrap().unwrap();
        assert_eq!(packet.chat_data.position, Vec3::from_array(prim_at));
        assert_ne!(packet.chat_data.position, Vec3::from_array(near_at));
        assert_eq!(packet.chat_data.source_id, source);
        assert_eq!(packet.chat_data.owner_id, owner);
        assert_eq!(packet.chat_data.source_type, 2);
        assert!(skipped.unwrap().is_none());
        assert!(take(&mut far.rx).is_empty());
        let sent = seated.datagrams().await;
        let expected = include_bytes!("../../../fixtures/object-say/packet.bin");
        assert_eq!(sent, [expected.to_vec()]);
        let raw = &sent[0];
        const {
            assert!(!ChatFromSimulator::ZEROCODED);
        };
        assert_eq!(raw[0] & ferroan_protocol::PacketFlags::ZEROCODED, 0);
        assert!((raw[0] & 0x40) != 0);
        assert!(take(&mut far.rx).is_empty());
    }

    /// One `chat` line of `fixtures/script-oracle/default.txt`: what the
    /// pin's `ChatModule` passed to a viewer's `SendChatMessage`.
    #[derive(Debug, PartialEq)]
    struct RecordedChat {
        chat_type: u8,
        source_type: u8,
        audible: u8,
        from: Uuid,
        owner: Uuid,
        at: [f32; 3],
        name: Vec<u8>,
        message: Vec<u8>,
    }

    #[derive(Default)]
    struct DefaultRecording {
        script: String,
        prim: Option<(String, Uuid, Uuid, [f32; 3])>,
        viewers: Vec<(String, Uuid, [f32; 3])>,
        events: Vec<String>,
        said: Vec<(i32, Vec<u8>)>,
        chat: Vec<(String, RecordedChat)>,
        packets: Vec<(String, Vec<u8>)>,
        queue: Option<usize>,
    }

    fn unhex(text: &str) -> Vec<u8> {
        assert_eq!(text.len() % 2, 0, "odd hex {text}");
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex(&Sha256::digest(bytes))
    }

    fn vec3(words: &[&str]) -> [f32; 3] {
        [
            words[0].parse().unwrap(),
            words[1].parse().unwrap(),
            words[2].parse().unwrap(),
        ]
    }

    fn parse_default_recording(text: &str) -> DefaultRecording {
        let mut out = DefaultRecording::default();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin" | "engine", _] => {}
                ["script", digest] => out.script = (*digest).to_owned(),
                ["prim", name, id, "owner", owner, "at", at @ ..] => {
                    out.prim = Some((
                        (*name).to_owned(),
                        id.parse().unwrap(),
                        owner.parse().unwrap(),
                        vec3(at),
                    ));
                }
                ["viewer", which, id, "at", at @ ..] => {
                    out.viewers
                        .push(((*which).to_owned(), id.parse().unwrap(), vec3(at)));
                }
                ["event", kind, outcome] => out.events.push(format!("{kind} {outcome}")),
                ["said", channel, message] => {
                    out.said.push((channel.parse().unwrap(), unhex(message)));
                }
                [
                    "chat",
                    which,
                    "type",
                    chat_type,
                    "source",
                    source_type,
                    "audible",
                    audible,
                    "from",
                    from,
                    "owner",
                    owner,
                    "at",
                    x,
                    y,
                    z,
                    "name",
                    name,
                    "message",
                    message,
                ] => out.chat.push((
                    (*which).to_owned(),
                    RecordedChat {
                        chat_type: chat_type.parse().unwrap(),
                        source_type: source_type.parse().unwrap(),
                        audible: audible.parse().unwrap(),
                        from: from.parse().unwrap(),
                        owner: owner.parse().unwrap(),
                        at: vec3(&[x, y, z]),
                        name: unhex(name),
                        message: unhex(message),
                    },
                )),
                ["packet", which, datagram] => {
                    out.packets.push(((*which).to_owned(), unhex(datagram)));
                }
                ["queue", count] => out.queue = Some(count.parse().unwrap()),
                _ => panic!("unknown line in default.txt: {line}"),
            }
        }
        out
    }

    /// P4.1d against the Phlox recording (P4.19, `tools/script-oracle`): the
    /// default script runs on a real Phlox engine, the pin's `ChatModule`
    /// hands each viewer its `SendChatMessage` call, and the pin's
    /// `LLClientView.SendChatMessage` turns that call into a datagram. The
    /// prim, its owner and the viewers come from that file. The Rust path runs
    /// the same source and delivers the say. The viewer that heard it must get
    /// the pin's whole delivery, the same number of datagrams in the same
    /// order and each byte for byte, and every other viewer nothing.
    #[tokio::test]
    async fn the_default_script_matches_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/default.txt");
        let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
        let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
        let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
        let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
        let permissions = include_str!("../../../fixtures/script-oracle/permissions.txt");
        let int = include_str!("../../../fixtures/script-oracle/int.txt");
        let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
        let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
        let min_delay = include_str!("../../../fixtures/script-oracle/mindelay.txt");
        let timers = include_str!("../../../fixtures/script-oracle/timers.txt");
        let vec = include_str!("../../../fixtures/script-oracle/vec.txt");
        let json = include_str!("../../../fixtures/script-oracle/json.txt");
        let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let json_list =
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let list_edit = include_str!("../../../fixtures/script-oracle/list-edit.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        assert_eq!(
            sha256_hex(
                format!(
                    "{text}{flood}{strings}{overflow}{reset}{permissions}{int}{int_kill}{parse}{min_delay}{timers}{vec}{json}{json_get}{json_list}{list_edit}"
                )
                .as_bytes()
            ),
            digest.trim()
        );
        let lsl = include_bytes!("../../../fixtures/script-default/lsl.txt");
        let recording = parse_default_recording(text);
        assert_eq!(recording.script, sha256_hex(lsl));
        // `run_script_with` runs state_entry and nothing else; the pin ran the same one event.
        assert_eq!(recording.events, ["STATE_ENTRY ran"]);
        assert_eq!(recording.queue, Some(0));

        let (name, source, owner, prim_at) = recording.prim.clone().unwrap();
        // Every SendChatMessage call the pin made has its datagram beside it,
        // and the recording has one viewer hearing the say once.
        for (which, _, _) in &recording.viewers {
            let calls = recording.chat.iter().filter(|(to, _)| to == which).count();
            let sent = recording
                .packets
                .iter()
                .filter(|(to, _)| to == which)
                .count();
            assert_eq!(calls, sent, "viewer {which}");
        }
        assert_eq!(recording.chat.len(), 1);
        assert_eq!(recording.packets.len(), 1);
        let (heard_by, call) = &recording.chat[0];
        assert_eq!(&recording.packets[0].0, heard_by);
        assert_eq!(
            (call.chat_type, call.source_type, call.audible),
            (SAY, 2, AUDIBLE_FULLY)
        );
        assert_eq!((call.from, call.owner, call.at), (source, owner, prim_at));
        assert_eq!(call.name, name.as_bytes());

        let mut root = ferroan_scene::blank_part();
        root.uuid = source;
        root.name = name;
        root.owner_id = owner;
        root.group_position = prim_at;
        let frame = ferroan_scene::TerrainFrame::with_objects(
            None,
            Arc::new(vec![ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
        )
        .unwrap();
        let hub = RegionChat::new();
        let mut seated = None;
        let mut quiet: Vec<(String, ChatSeat)> = Vec::new();
        for (which, id, _) in &recording.viewers {
            if which == heard_by {
                seated = Some(crate::circuit::SeatedSend::prepare(&hub, *id, which));
            } else {
                quiet.push((which.clone(), hub.seat(*id, which.clone())));
            }
        }
        let seated = seated.unwrap();
        assert_eq!(quiet.len(), 1);
        let places: HashMap<Uuid, [f32; 3]> = recording
            .viewers
            .iter()
            .map(|(_, id, at)| (*id, *at))
            .collect();
        let audience = hub.audience();
        let worker = ferroan_scripting::ScriptThread::start().unwrap();
        let (said, _) = worker
            .run_script_with(lsl, true, move |said| {
                let message = std::str::from_utf8(&said.message).unwrap_or("");
                let packet =
                    deliver_script_say(&frame, &audience, &places, source, said.channel, message);
                assert!(packet.unwrap().is_some());
            })
            .unwrap();
        assert_eq!(recording.said, [(said.channel, said.message.clone())]);
        assert_eq!(call.message, said.message);

        // The whole near-viewer delivery: as many datagrams as the pin sent
        // that viewer, each byte for byte, in order.
        let got: Vec<String> = seated
            .datagrams()
            .await
            .iter()
            .map(|raw| hex(raw))
            .collect();
        let want: Vec<String> = recording
            .packets
            .iter()
            .filter(|(to, _)| to == heard_by)
            .map(|(_, raw)| hex(raw))
            .collect();
        assert_eq!(got, want, "viewer {heard_by}");
        for (which, seat) in &mut quiet {
            assert!(take(&mut seat.rx).is_empty(), "viewer {which}");
        }
    }

    /// The fresh region start delivers its says before any viewer circuit
    /// exists: the empty audience still builds the prim's packet through
    /// the object-say path, carrying the source prim, and queues it
    /// nowhere. A channel other than 0 is not a viewer packet.
    #[tokio::test]
    async fn an_empty_audience_builds_the_start_packet_and_queues_nothing() {
        let source = Uuid::from_u128(0x5555);
        let owner = Uuid::from_u128(0x6666);
        let prim_at = [1.0_f32, 2.0, 3.0];
        let mut root = ferroan_scene::blank_part();
        root.uuid = source;
        root.name = "StartPrim".to_owned();
        root.owner_id = owner;
        root.group_position = prim_at;
        let frame = ferroan_scene::TerrainFrame::with_objects(
            None,
            Arc::new(vec![ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
        )
        .unwrap();
        let packet = deliver_script_say(
            &frame,
            &ChatAudience::empty(),
            &HashMap::new(),
            source,
            0,
            "entered",
        )
        .unwrap()
        .unwrap();
        assert_eq!(packet.chat_data.source_id, source);
        assert_eq!(packet.chat_data.owner_id, owner);
        assert_eq!(packet.chat_data.source_type, 2);
        assert_eq!(packet.chat_data.chat_type, 1);
        assert_eq!(packet.chat_data.position, Vec3::from_array(prim_at));
        // The wire form is NUL-terminated, as `message_field` writes it.
        assert_eq!(packet.chat_data.message, b"entered\0");
        assert!(
            deliver_script_say(
                &frame,
                &ChatAudience::empty(),
                &HashMap::new(),
                source,
                1,
                "entered",
            )
            .unwrap()
            .is_none()
        );
    }
}
