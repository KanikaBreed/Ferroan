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
//!
//! Q365's three script chat calls do not all route through the chat module's
//! broadcast: `llRegionSay` does, while `llRegionSayTo` on channel 0 and
//! `llOwnerSay` are a direct `SendChatMessage` to one resolved avatar and carry
//! no channel gate, no distance and no range cap. `deliver_object_chat`
//! branches on the line's own `viewers` to say which it is.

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

    /// Deliver one typed object chat packet (Q364). The range is the spoken
    /// type's (`TrySendChatMessage`: whisper 10, say 20, shout 100;
    /// `DebugChannel` and every other type carry no cap), and object chat on
    /// `DEBUG_CHANNEL` is the speaking part's owner's alone
    /// (`ChatModule.cs` 289-301). A viewer at exactly the range is still
    /// sent to, as the pin's strict `<` leaves it in. The seat queue is the
    /// same `client.chat-queue` an avatar say uses.
    pub(crate) fn publish_object_chat(
        &self,
        packet: &ChatFromSimulator,
        places: &HashMap<Uuid, [f32; 3]>,
    ) {
        let from = [
            packet.chat_data.position.x,
            packet.chat_data.position.y,
            packet.chat_data.position.z,
        ];
        let owner_only = packet.chat_data.chat_type == DEBUG_CHAT_TYPE;
        let limit = range_limit(packet.chat_data.chat_type);
        for (id, seat) in self.0.iter() {
            if owner_only && *id != packet.chat_data.owner_id {
                continue;
            }
            if let Some(&to) = places.get(id)
                && !limit.is_some_and(|max_sq| distance_squared(from, to) > max_sq)
            {
                seat.send(ViewerBound::Chat(packet.clone()));
            }
        }
    }

    /// One seat's chat packet, addressed to a single avatar (Q365): the pin's
    /// `llRegionSayTo` on channel 0 to a present non-child avatar
    /// (`LSLSystemAPI.cs` 1652-1659) and `llOwnerSay` (1597-1602) each call
    /// `sp.ControllingClient.SendChatMessage` on the presence it resolved, and
    /// that call takes no channel gate, no distance and no range cap — the
    /// viewer's own `TrySendChatMessage` range tests (`ChatModule.cs`
    /// 418-462) belong to the chat module's broadcast and never run here. The
    /// seat queue is the same `client.chat-queue` both routes share.
    pub(crate) fn publish_object_chat_to(&self, packet: &ChatFromSimulator, agent: Uuid) {
        if let Some(seat) = self.0.get(&agent) {
            seat.send(ViewerBound::Chat(packet.clone()));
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

/// Take one object say from the scene and deliver it to the viewers and the
/// region's listens (Q364 extended this from the channel-0 say).
///
/// The frame computes the chat line — the part's pose, name and owner, and
/// the `CapChatBytes` cut of the message — for any channel. The viewer packet
/// is queued for channel 0 and `DEBUG_CHANNEL` alone, and the say reaches the
/// region's listens through `router` on every channel: the listener does not
/// hear its own prim, a speaker exactly at the spoken type's range is not
/// heard, and a viewer at that distance still is (the P4.19c recording
/// carries both). A missing part returns `Ok(None)` and delivers nothing, as
/// the pin's `HostSimChat` returns on a null host.
pub fn deliver_script_say(
    frame: &ferroan_scene::TerrainFrame,
    audience: &ChatAudience,
    places: &HashMap<Uuid, [f32; 3]>,
    router: &mut ferroan_scripting::ListenRouter,
    source: Uuid,
    channel: i32,
    message: &str,
) -> Result<Option<ChatFromSimulator>, ferroan_scene::TerrainError> {
    let Some(chat) = frame.object_chat(source, ferroan_scripting::CHAT_SAY, channel, message)?
    else {
        return Ok(None);
    };
    Ok(deliver_object_chat(audience, places, router, &chat))
}

/// Deliver one computed script chat line (Q364): the viewer packet on channel
/// 0 and `DEBUG_CHANNEL`, and the say to the region's listens on every
/// channel. Returns the viewer packet when the line is viewer-bound, and
/// `None` otherwise — the say still reaches the listens.
///
/// The packet's chat type and owner id carry the `DEBUG_CHANNEL` rewrite to
/// `ChatTypeEnum.DebugChannel` and the owner-only rule; the listen delivery
/// carries the spoken kind, so the manager applies the whisper, say or shout
/// range. Past the wire fields the two forms carry the pin's own asymmetry:
/// the listener hears the part's raw name and the API-cut message — the pin's
/// `HostSimChat` passes `m_host.Name` to `Scene.SimChat` uncapped
/// (`LSLSystemAPI.cs` 670-683) and its listen path bounds no name
/// (`PhloxListenManager.cs` 751-778) — while the viewer packet carries the
/// 255-byte name field and the 1024-byte message field (`Util.cs` 2993; the
/// LIMITS rows `script.chat-name` and `script.chat-bytes`). A name past the
/// field, or a message at the API cut's full length, therefore reaches the
/// two forms differently; the test beside the ranges pins it.
///
/// Q365's three do not all take the chat module's route, and `chat.viewers`
/// says which one they take. `Audience` is Q364's: `llRegionSay` speaks
/// through `Scene.SimChat`, so the chat module answers it and the packet goes
/// to the seats on channel 0 and `DEBUG_CHANNEL` alone, under the range caps
/// and the owner-only rule. `Agent` is a direct `SendChatMessage` to one
/// avatar and never a broadcast — `llRegionSayTo` on channel 0 to a present
/// non-child avatar (`LSLSystemAPI.cs` 1652-1659) and `llOwnerSay`
/// (1597-1602) — so no channel gate, no distance and no cap applies, and the
/// packet's chat type is 9 or 8 as the pin passes it. `Nobody` is the same
/// call with the avatar the pin resolved absent, or a child: `sp?.` answers
/// nothing and the packet goes to no one, while the listens still hear the
/// line.
pub fn deliver_object_chat(
    audience: &ChatAudience,
    places: &HashMap<Uuid, [f32; 3]>,
    router: &mut ferroan_scripting::ListenRouter,
    chat: &ferroan_scene::chat::ScriptChat,
) -> Option<ChatFromSimulator> {
    let packet = match chat.viewers {
        // The chat module's broadcast: channel 0 and DEBUG_CHANNEL alone, under
        // its range caps and its owner-only rule.
        ferroan_scene::chat::ChatViewers::Audience
            if chat.channel == 0 || chat.channel == ferroan_scene::chat::DEBUG_CHANNEL =>
        {
            let packet = ferroan_scene::object_chat_packet(chat);
            audience.publish_object_chat(&packet, places);
            Some(packet)
        }
        // The pin's direct send to one resolved presence: no channel gate, no
        // distance and no cap, because `TrySendChatMessage` never runs.
        ferroan_scene::chat::ChatViewers::Agent(agent) => {
            let packet = ferroan_scene::object_chat_packet(chat);
            audience.publish_object_chat_to(&packet, agent);
            Some(packet)
        }
        // An audience line on any other channel, and a line whose avatar the
        // pin resolved absent or a child: no packet, and the listens below hear
        // the line all the same.
        ferroan_scene::chat::ChatViewers::Audience | ferroan_scene::chat::ChatViewers::Nobody => {
            None
        }
    };
    // The hosts resolver stays closed (D-Q365-the-addressed-chat-host-resolver):
    // the pin's own `DestIdMatches` refuses a listen whose host it cannot
    // resolve (`PhloxListenManager.cs` 553), so an unresolvable host hears
    // nothing, and no production `llListen` registration exists until Q366.
    router.deliver_object_chat(
        chat.kind,
        chat.speaker,
        chat.channel,
        &chat.name,
        &chat.message,
        chat.position,
        chat.destination,
        &|key| places.get(&key).copied(),
        &|_| None,
    );
    packet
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
        let mut router =
            ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits::default());
        let worker = ferroan_scripting::ScriptThread::start().unwrap();
        let script_thread = worker.id();
        let (delivered_tx, delivered_rx) = std::sync::mpsc::channel();
        let (said, ran_on) = worker
            .run_script_with(lsl, true, move |said| {
                let here = std::thread::current().id();
                let message = std::str::from_utf8(&said.message).unwrap_or("");
                let packet = deliver_script_say(
                    &frame,
                    &audience,
                    &places,
                    &mut router,
                    source,
                    said.channel,
                    message,
                );
                let skipped = deliver_script_say(
                    &frame,
                    &audience,
                    &places,
                    &mut router,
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

    /// P4.7's channel-0 delivery into the listener: the default script's say
    /// reaches an in-range listener's queue and the viewer's circuit alike,
    /// the listener hears the same name and API-cut text the packet carries,
    /// and a listener exactly at the 20 m say range hears nothing. The
    /// event carries the four arguments the P4.19c recording's listen lines
    /// carry: channel, speaker name, speaker key and message. The say runs
    /// and the delivery crosses on the script thread (D6).
    #[tokio::test]
    async fn the_channel_zero_say_reaches_the_listener_and_the_viewer() {
        let lsl = include_bytes!("../../../fixtures/script-default/lsl.txt");
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let prim_at = [12.5_f32, 40.0, 23.0];
        let mut root = ferroan_scene::blank_part();
        root.uuid = source;
        root.name = "Prim".to_owned();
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
        // The viewer 5 m away, a listener prim 10 m away and a listener prim
        // exactly at the 20 m say range.
        let near_id = Uuid::from_u128(0x3333);
        let near_at = [12.5, 45.0, 23.0];
        let inside_prim = Uuid::from_u128(0x7771);
        let inside_at = [12.5, 50.0, 23.0];
        let edge_prim = Uuid::from_u128(0x7772);
        let edge_at = [12.5, 60.0, 23.0];
        let hub = RegionChat::new();
        let mut near = hub.seat(near_id, "Near".to_owned());
        let places = HashMap::from([
            (near_id, near_at),
            (inside_prim, inside_at),
            (edge_prim, edge_at),
            (source, prim_at),
        ]);
        let audience = hub.audience();
        // The shipped settings: 64 per script and 1000 per region
        // (RegionServerDefaults.ini 2180 and 2184), the rate default and
        // the 10, 20, 100 ranges.
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let inside_item = Uuid::from_u128(0x8801);
        let edge_item = Uuid::from_u128(0x8802);
        assert!(router.add(inside_item, inside_prim, 0, "", Uuid::nil(), "") > 0);
        assert!(router.add(edge_item, edge_prim, 0, "", Uuid::nil(), "") > 0);
        let worker = ferroan_scripting::ScriptThread::start().unwrap();
        let script_thread = worker.id();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let (_, ran_on) = worker
            .run_script_with(lsl, true, move |said| {
                let message = std::str::from_utf8(&said.message).unwrap_or("");
                let packet = deliver_script_say(
                    &frame,
                    &audience,
                    &places,
                    &mut router,
                    source,
                    said.channel,
                    message,
                );
                let _ = done_tx.send((std::thread::current().id(), packet, router));
            })
            .unwrap();
        assert_eq!(ran_on, script_thread);
        let (delivered_on, packet, mut router) = done_rx.recv().unwrap();
        assert_eq!(
            delivered_on, script_thread,
            "the say did not cross on the script thread"
        );
        let packet = packet.unwrap().unwrap();
        // The viewer heard it: the same packet the circuit queues.
        let near_items = take(&mut near.rx);
        let heard = chat_of(&near_items);
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0], &packet);
        // The in-range listener's queue holds the say as a listen event.
        assert_eq!(router.queue_len(inside_item), 1);
        let event = router
            .take(inside_item)
            .expect("the listener queued nothing");
        assert_eq!(event.item, inside_item);
        assert_eq!(event.channel, 0);
        assert_eq!(event.name, "Prim");
        assert_eq!(event.key, source.to_string());
        assert_eq!(event.message, "Script running");
        assert!(router.take(inside_item).is_none());
        // The listener exactly at the say range heard nothing.
        assert_eq!(router.queue_len(edge_item), 0);
        assert!(router.take(edge_item).is_none());
    }

    /// Q364: the viewer packet is built on channel 0 and `DEBUG_CHANNEL` alone.
    /// A whisper or shout on channel 0 carries the spoken type; a say on a
    /// non-zero, non-debug channel builds no packet and reaches no viewer; and
    /// object chat on `DEBUG_CHANNEL` is the speaking part's owner's alone, at
    /// type 6 (`ChatModule.cs` 189-195, 289-301). The line still reaches the
    /// listens on every channel — tested beside the ranges.
    #[tokio::test]
    async fn typed_chat_reaches_the_viewer_on_zero_and_debug_and_not_other_channels() {
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let near_id = Uuid::from_u128(0x3333);
        let prim_at = [12.5, 40.0, 23.0];
        let at = [12.5, 45.0, 23.0]; // 5 m from the prim, inside every range
        let hub = RegionChat::new();
        let mut owner_seat = hub.seat(owner, "Owner".to_owned());
        let mut near_seat = hub.seat(near_id, "Near".to_owned());
        let here = places(&[(owner, at), (near_id, at), (source, prim_at)]);
        let audience = hub.audience();
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let chat = |kind: u8, channel: i32, message: &str| ferroan_scene::chat::ScriptChat {
            kind,
            channel,
            message: message.to_owned(),
            speaker: source,
            name: "Prim".to_owned(),
            position: prim_at,
            owner,
            viewers: ferroan_scene::chat::ChatViewers::Audience,
            destination: Uuid::nil(),
        };

        // Channel 0 whisper: the whispered type's packet, both viewers hear it.
        let packet = deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(ferroan_scripting::CHAT_WHISPER, 0, "w"),
        )
        .expect("channel 0 builds a viewer packet");
        // The literals are the pin's own (`ChatTypeEnum.cs` 30-42: Whisper 0,
        // DebugChannel 6), not this crate's constants: a wrong mapping in the
        // packet builder must not be able to satisfy the assertion it ships
        // with.
        assert_eq!(packet.chat_data.chat_type, 0);
        assert_eq!(packet.chat_data.owner_id, owner);
        assert_eq!(packet.chat_data.source_id, source);
        assert_eq!(chat_of(&take(&mut owner_seat.rx)).len(), 1);
        assert_eq!(chat_of(&take(&mut near_seat.rx)).len(), 1);

        // A non-zero, non-debug channel: no packet, no viewer.
        assert!(
            deliver_object_chat(
                &audience,
                &here,
                &mut router,
                &chat(ferroan_scripting::CHAT_SAY, 5, "s"),
            )
            .is_none()
        );
        assert!(chat_of(&take(&mut owner_seat.rx)).is_empty());
        assert!(chat_of(&take(&mut near_seat.rx)).is_empty());

        // `DEBUG_CHANNEL`: type 6, the speaking part's owner's alone.
        let debug = deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(
                ferroan_scripting::CHAT_SAY,
                ferroan_scene::chat::DEBUG_CHANNEL,
                "d",
            ),
        )
        .expect("DEBUG_CHANNEL builds a viewer packet");
        // The literal is the pin's own (`ChatTypeEnum.cs` 30-42:
        // DebugChannel 6), not the crate's constant, for the reason above.
        assert_eq!(debug.chat_data.chat_type, 6);
        assert_eq!(debug.chat_data.owner_id, owner);
        assert_eq!(
            chat_of(&take(&mut owner_seat.rx)).len(),
            1,
            "the owner hears the debug chat"
        );
        assert!(
            chat_of(&take(&mut near_seat.rx)).is_empty(),
            "a non-owner does not"
        );
    }

    /// Q365: the pin's two direct sends are not the chat module's broadcast.
    /// `llRegionSayTo` on channel 0 to a present non-child avatar and
    /// `llOwnerSay` each call `sp.ControllingClient.SendChatMessage` on the
    /// presence they resolved (`LSLSystemAPI.cs` 1652-1659, 1597-1602), so the
    /// packet goes to that one seat whatever its distance and whatever the
    /// channel, and to no other; and a line whose avatar the pin resolved
    /// absent, or a child it refuses at 1652, goes to no seat at all. The
    /// listens still hear the line on every channel — `deliver_object_chat`'s
    /// own router call — and the destination matching is pinned in
    /// `ferroan-scripting`'s listens tests beside it.
    #[tokio::test]
    async fn an_addressed_chat_reaches_its_one_seat_and_nobody_reaches_any() {
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let near_id = Uuid::from_u128(0x3333);
        let far_id = Uuid::from_u128(0x3334);
        let prim_at = [12.5, 40.0, 23.0];
        let near_at = [12.5, 45.0, 23.0]; // 5 m from the prim
        let far_at = [212.5, 240.0, 23.0]; // 200 m: past every chat range
        let hub = RegionChat::new();
        let mut owner_seat = hub.seat(owner, "Owner".to_owned());
        let mut near_seat = hub.seat(near_id, "Near".to_owned());
        let mut far_seat = hub.seat(far_id, "Far".to_owned());
        // Every seat has a pose, so a route that fell through to the audience
        // rule would deliver to all three and this test would catch it: types 8
        // and 9 carry no range cap on either side (`ChatModule.cs` 418-462,
        // `default: -1f`), so distance is the only thing an addressed send must
        // ignore, and the map must not be able to supply it.
        let here = places(&[
            (source, prim_at),
            (owner, near_at),
            (near_id, near_at),
            (far_id, far_at),
        ]);
        let audience = hub.audience();
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let chat = |kind: u8,
                    channel: i32,
                    message: &str,
                    viewers: ferroan_scene::chat::ChatViewers,
                    destination: Uuid| ferroan_scene::chat::ScriptChat {
            kind,
            channel,
            message: message.to_owned(),
            speaker: source,
            name: "Prim".to_owned(),
            position: prim_at,
            owner,
            viewers,
            destination,
        };

        // `llOwnerSay`: type 8, to the owner's seat alone. This layer passes the
        // line's own `owner` through to the packet's owner field unchanged; that
        // the frame sets it to the speaking prim and not the part's owner is
        // TB174, and `ll_owner_say_reaches_its_owner_alone_even_as_a_child` in
        // `ferroan-scene` pins it at the source.
        let sent = deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(
                8,
                0,
                "owner",
                ferroan_scene::chat::ChatViewers::Agent(owner),
                Uuid::nil(),
            ),
        )
        .expect("an addressed send builds a viewer packet");
        // The literal is the pin's own (`ChatTypeEnum.cs` 30-42: Owner 8), not
        // this crate's, for the reason the test above records.
        assert_eq!(sent.chat_data.chat_type, 8);
        assert_eq!(
            sent.chat_data.owner_id, owner,
            "the line's owner, unchanged"
        );
        assert_eq!(sent.chat_data.source_id, source);
        assert_eq!(chat_of(&take(&mut owner_seat.rx)).len(), 1);
        assert!(chat_of(&take(&mut near_seat.rx)).is_empty());
        assert!(chat_of(&take(&mut far_seat.rx)).is_empty());

        // `llRegionSayTo` on a private channel: no viewer at all, because the
        // pin's channel-0 test at 1652 is the only send it makes.
        assert!(
            deliver_object_chat(
                &audience,
                &here,
                &mut router,
                &chat(
                    9,
                    7,
                    "prim",
                    ferroan_scene::chat::ChatViewers::Nobody,
                    near_id
                ),
            )
            .is_none()
        );
        assert!(chat_of(&take(&mut owner_seat.rx)).is_empty());
        assert!(chat_of(&take(&mut near_seat.rx)).is_empty());
        assert!(chat_of(&take(&mut far_seat.rx)).is_empty());

        // The same call on channel 0 to an avatar 200 m out: served, where the
        // audience route's say range would have refused it.
        let far = deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(
                9,
                0,
                "far",
                ferroan_scene::chat::ChatViewers::Agent(far_id),
                Uuid::nil(),
            ),
        )
        .expect("an addressed send builds a viewer packet");
        assert_eq!(far.chat_data.chat_type, 9);
        assert_eq!(chat_of(&take(&mut far_seat.rx)), vec![&far]);
        assert!(chat_of(&take(&mut owner_seat.rx)).is_empty());
        assert!(chat_of(&take(&mut near_seat.rx)).is_empty());
    }

    /// Q364's self-review, round fifteen: the debug channel's two delivery
    /// forms disagree on the type by design, and the listen side's half had no
    /// test. The pin rewrites object chat on `DEBUG_CHANNEL` to `DebugChannel`
    /// before the viewers see it (`ChatModule.cs` 212) and tells the listen
    /// manager that rewritten type, which puts it back:
    /// `PhloxListenManager.DeliverChat` 493-498 takes `SpokenType ?? Say` when
    /// the type arriving is `DebugChannel`, and `LSLSystemAPI.HostSimChat` 674
    /// sets `SpokenType` to the type the script spoke before `Scene.SimChat`
    /// runs, clearing it at 681. A debug-channel line is therefore range-limited
    /// for a script by the range the type was **spoken** with, and carries no
    /// range for a viewer. The two forms must not be made to agree: type 6 has
    /// no cap on either side and the pin's own switch never sees it, so handing
    /// the router the packet's type would both drop every debug listen and, had
    /// the router's default arm been a range, let a debug chat reach a listener
    /// at any distance.
    #[tokio::test]
    async fn a_debug_channel_line_is_spoken_range_for_a_listener_and_uncapped_for_its_owner() {
        let source = Uuid::from_u128(0x9311);
        let owner = Uuid::from_u128(0x9322);
        let prim_at = [12.5, 40.0, 23.0];
        let owner_at = [12.5, 240.0, 23.0]; // 200 m out: past every range
        let near_prim = Uuid::from_u128(0x9331); // the debug channel, 5 m
        let edge_prim = Uuid::from_u128(0x9332); // the debug channel, exactly 10 m
        let far_prim = Uuid::from_u128(0x9333); // the debug channel, 200 m
        let hub = RegionChat::new();
        let mut owner_seat = hub.seat(owner, "Owner".to_owned());
        let audience = hub.audience();
        let here = places(&[
            (source, prim_at),
            (owner, owner_at),
            (near_prim, [12.5, 45.0, 23.0]),
            (edge_prim, [12.5, 50.0, 23.0]),
            (far_prim, [12.5, 240.0, 23.0]),
        ]);
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let near_item = Uuid::from_u128(0x9341);
        let edge_item = Uuid::from_u128(0x9342);
        let far_item = Uuid::from_u128(0x9343);
        let channel = ferroan_scene::chat::DEBUG_CHANNEL;
        assert!(router.add(near_item, near_prim, channel, "", Uuid::nil(), "") > 0);
        assert!(router.add(edge_item, edge_prim, channel, "", Uuid::nil(), "") > 0);
        assert!(router.add(far_item, far_prim, channel, "", Uuid::nil(), "") > 0);
        let chat = ferroan_scene::chat::ScriptChat {
            kind: ferroan_scripting::CHAT_WHISPER,
            channel,
            message: "debug whisper".to_owned(),
            speaker: source,
            name: "Prim".to_owned(),
            position: prim_at,
            owner,
            viewers: ferroan_scene::chat::ChatViewers::Audience,
            destination: Uuid::nil(),
        };

        // The viewer side: the owner is served 200 m out, because the packet
        // carries type 6 and type 6 carries no range. The literal is the pin's
        // own (`ChatTypeEnum.cs` 30-42: DebugChannel 6), not this crate's.
        let packet = deliver_object_chat(&audience, &here, &mut router, &chat)
            .expect("DEBUG_CHANNEL builds a viewer packet");
        assert_eq!(packet.chat_data.chat_type, 6);
        assert_eq!(packet.chat_data.owner_id, owner);
        assert_eq!(
            chat_of(&take(&mut owner_seat.rx)).len(),
            1,
            "the owner is served 200 m out"
        );

        // The listen side: the spoken type's range, not the channel's and not
        // the packet's. A router handed type 6 instead of the whisper delivers
        // nothing at all, and one handed no range at all delivers to the far
        // prim too.
        assert_eq!(
            router.queue_len(near_item),
            1,
            "5 m hears the debug whisper"
        );
        assert_eq!(router.queue_len(edge_item), 0, "exactly 10 m does not");
        assert_eq!(
            router.queue_len(far_item),
            0,
            "200 m does not: the router is given the spoken type, not the packet's 6"
        );
    }
    /// Q364: the listens side. The spoken kind fixes the range — whisper 10,
    /// say 20, shout 100 metres — and the exact range is outside it, so a
    /// listener exactly at the range hears nothing while one just inside does.
    /// A non-zero channel reaches the listener registered on it (the row's
    /// "any other channel reaches listens"), and a prim does not hear its own.
    #[tokio::test]
    async fn the_listener_hears_the_spoken_type_at_its_range_on_every_channel() {
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let prim_at = [12.5, 40.0, 23.0];
        // One channel per spoken type, so a wide range cannot reach another
        // case's listener: the whisper and its edge on 0, the say-out on 1, the
        // shout on 2, and the non-zero channel on 5.
        let near_prim = Uuid::from_u128(0x7771); // ch0, 5 m: inside the whisper
        let edge_prim = Uuid::from_u128(0x7772); // ch0, exactly 10 m: the whisper range
        let say_out_prim = Uuid::from_u128(0x7774); // ch1, 25 m: outside the 20 m say
        let shout_prim = Uuid::from_u128(0x7773); // ch2, 50 m: inside the 100 m shout
        let five_prim = Uuid::from_u128(0x7775); // ch5, 5 m: a non-zero channel
        let here = places(&[
            (source, prim_at),
            (near_prim, [12.5, 45.0, 23.0]),
            (edge_prim, [12.5, 50.0, 23.0]),
            (say_out_prim, [12.5, 65.0, 23.0]),
            (shout_prim, [12.5, 90.0, 23.0]),
            (five_prim, [12.5, 45.0, 23.0]),
        ]);
        let audience = ChatAudience::empty();
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let near_item = Uuid::from_u128(0x8801);
        let edge_item = Uuid::from_u128(0x8802);
        let say_out_item = Uuid::from_u128(0x8804);
        let shout_item = Uuid::from_u128(0x8803);
        let five_item = Uuid::from_u128(0x8805);
        assert!(router.add(near_item, near_prim, 0, "", Uuid::nil(), "") > 0);
        assert!(router.add(edge_item, edge_prim, 0, "", Uuid::nil(), "") > 0);
        assert!(router.add(say_out_item, say_out_prim, 1, "", Uuid::nil(), "") > 0);
        assert!(router.add(shout_item, shout_prim, 2, "", Uuid::nil(), "") > 0);
        assert!(router.add(five_item, five_prim, 5, "", Uuid::nil(), "") > 0);
        let chat = |kind: u8, channel: i32, message: &str| ferroan_scene::chat::ScriptChat {
            kind,
            channel,
            message: message.to_owned(),
            speaker: source,
            name: "Prim".to_owned(),
            position: prim_at,
            owner,
            viewers: ferroan_scene::chat::ChatViewers::Audience,
            destination: Uuid::nil(),
        };

        // A whisper at 5 m is heard; one exactly at the 10 m range is not.
        deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(ferroan_scripting::CHAT_WHISPER, 0, "w"),
        );
        assert_eq!(router.queue_len(near_item), 1, "5 m hears the whisper");
        assert_eq!(router.queue_len(edge_item), 0, "exactly 10 m does not");

        // A say at 25 m is outside the 20 m range, on its own channel.
        deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(ferroan_scripting::CHAT_SAY, 1, "sa"),
        );
        assert_eq!(
            router.queue_len(say_out_item),
            0,
            "25 m does not hear the say"
        );

        // A shout at 50 m is heard: the 100 m range.
        deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(ferroan_scripting::CHAT_SHOUT, 2, "sh"),
        );
        assert_eq!(router.queue_len(shout_item), 1, "50 m hears the shout");

        // A non-zero channel reaches the listener registered on it — the row's
        // "any other channel reaches listens".
        deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(ferroan_scripting::CHAT_SAY, 5, "s"),
        );
        assert_eq!(
            router.queue_len(five_item),
            1,
            "channel 5 reaches its listener"
        );

        // The heard whisper carries the four arguments the handler takes.
        let event = router.take(near_item).expect("the listener queued nothing");
        assert_eq!(event.item, near_item);
        assert_eq!(event.channel, 0);
        assert_eq!(event.name, "Prim");
        assert_eq!(event.key, source.to_string());
        assert_eq!(event.message, "w");
    }

    /// Q364: the two delivery forms past the wire fields. The pin's
    /// `HostSimChat` passes `m_host.Name` to `Scene.SimChat` uncapped
    /// (`LSLSystemAPI.cs` 670-683) and its listen path bounds no name
    /// (`PhloxListenManager.cs` 751-778), so the listener hears the part's
    /// raw name; the viewer packet's name field is `osUTF8Getbytes`' 255 bytes
    /// (`Util.cs` 2993), 254 of content plus the terminator. The message
    /// reaches the listener as the API cut — `CapChatBytes`, 1024,
    /// `LSLSystemAPI.cs` 1570 — and the packet's field as `StringToBytes1024`
    /// cuts it, 1023 of content plus the terminator. A wrong form on either
    /// side reddens this test; the say path this row replaced fed the
    /// listener the packet's cut forms on both.
    #[tokio::test]
    async fn a_part_name_past_the_wire_field_reaches_the_listener_uncut_and_the_viewer_cut() {
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let prim_at = [12.5, 40.0, 23.0];
        let near_prim = Uuid::from_u128(0x3333);
        let here = places(&[(source, prim_at), (near_prim, [12.5, 45.0, 23.0])]);
        let audience = ChatAudience::empty();
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let near_item = Uuid::from_u128(0x8801);
        assert!(router.add(near_item, near_prim, 0, "", Uuid::nil(), "") > 0);
        // 300 ASCII bytes: past the 255-byte name field and under the listen
        // delivery's own 3,072-byte bound, which is Ferroan's and not the
        // pin's (`script.listen-text-bytes`).
        let long_name = "N".repeat(300);
        let packet = deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &ferroan_scene::chat::ScriptChat {
                kind: ferroan_scripting::CHAT_WHISPER,
                channel: 0,
                message: "w".to_owned(),
                speaker: source,
                name: long_name.clone(),
                position: prim_at,
                owner,
                viewers: ferroan_scene::chat::ChatViewers::Audience,
                destination: Uuid::nil(),
            },
        )
        .expect("channel 0 builds a viewer packet");
        // The packet carries the field's cut: 254 bytes of content.
        assert_eq!(field_str(&packet.chat_data.from_name), "N".repeat(254));
        // The listener hears the raw name the pin's listen path would copy.
        let event = router.take(near_item).expect("the listener queued nothing");
        assert_eq!(event.name, long_name);
        assert_eq!(event.message, "w");

        // The message at the API cut's full length: the listener hears all
        // 1024 bytes, the packet's field carries 1023 of content.
        let packet = deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &ferroan_scene::chat::ScriptChat {
                kind: ferroan_scripting::CHAT_SAY,
                channel: 0,
                message: "m".repeat(1024),
                speaker: source,
                name: "Prim".to_owned(),
                position: prim_at,
                owner,
                viewers: ferroan_scene::chat::ChatViewers::Audience,
                destination: Uuid::nil(),
            },
        )
        .expect("channel 0 builds a viewer packet");
        assert_eq!(field_str(&packet.chat_data.message), "m".repeat(1023));
        let event = router.take(near_item).expect("the listener queued nothing");
        assert_eq!(event.message, "m".repeat(1024));
    }

    /// Q364: the viewer-side range filter, the `TrySendChatMessage` cap the
    /// spoken type carries (whisper 10 m, shout 100 m). A viewer just inside
    /// the range and a viewer exactly at it are sent to — the pin's strict `<`
    /// leaves the exact range in — and a viewer just outside is not. The say
    /// capture (`default.txt`) only pins the channel-0 say's far viewer; this
    /// pins the whisper and shout caps on the typed object path, where a wrong
    /// or absent cap would otherwise pass.
    #[tokio::test]
    async fn the_viewer_hears_a_typed_chat_up_to_its_range_and_not_beyond() {
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let prim_at = [0.0, 0.0, 0.0];
        // The whisper range (10 m): inside 9, exactly at 10, outside 11.
        let w_in = Uuid::from_u128(0x9001);
        let w_edge = Uuid::from_u128(0x9002);
        let w_out = Uuid::from_u128(0x9003);
        // The shout range (100 m): inside 99, exactly at 100, outside 101.
        let s_in = Uuid::from_u128(0x9004);
        let s_edge = Uuid::from_u128(0x9005);
        let s_out = Uuid::from_u128(0x9006);
        let hub = RegionChat::new();
        let mut w_in_seat = hub.seat(w_in, "w_in".to_owned());
        let mut w_edge_seat = hub.seat(w_edge, "w_edge".to_owned());
        let mut w_out_seat = hub.seat(w_out, "w_out".to_owned());
        let mut s_in_seat = hub.seat(s_in, "s_in".to_owned());
        let mut s_edge_seat = hub.seat(s_edge, "s_edge".to_owned());
        let mut s_out_seat = hub.seat(s_out, "s_out".to_owned());
        let here = places(&[
            (source, prim_at),
            (w_in, [9.0, 0.0, 0.0]),
            (w_edge, [10.0, 0.0, 0.0]),
            (w_out, [11.0, 0.0, 0.0]),
            (s_in, [99.0, 0.0, 0.0]),
            (s_edge, [100.0, 0.0, 0.0]),
            (s_out, [101.0, 0.0, 0.0]),
        ]);
        let audience = hub.audience();
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let chat = |kind: u8, channel: i32, message: &str| ferroan_scene::chat::ScriptChat {
            kind,
            channel,
            message: message.to_owned(),
            speaker: source,
            name: "Prim".to_owned(),
            position: prim_at,
            owner,
            viewers: ferroan_scene::chat::ChatViewers::Audience,
            destination: Uuid::nil(),
        };

        // A whisper on channel 0: the 9 m and the exactly-10 m viewers hear it,
        // the 11 m viewer does not, and the three shout-range viewers are past
        // the whisper range and hear nothing.
        deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(ferroan_scripting::CHAT_WHISPER, 0, "w"),
        )
        .expect("channel 0 builds a viewer packet");
        assert_eq!(chat_of(&take(&mut w_in_seat.rx)).len(), 1, "9 m hears");
        assert_eq!(
            chat_of(&take(&mut w_edge_seat.rx)).len(),
            1,
            "exactly 10 m hears"
        );
        assert!(
            chat_of(&take(&mut w_out_seat.rx)).is_empty(),
            "11 m does not"
        );
        assert!(chat_of(&take(&mut s_in_seat.rx)).is_empty());
        assert!(chat_of(&take(&mut s_edge_seat.rx)).is_empty());
        assert!(chat_of(&take(&mut s_out_seat.rx)).is_empty());

        // A shout on channel 0: its 100 m range reaches the 99 m and the
        // exactly-100 m viewers and the three whisper-range viewers inside it,
        // and stops at the 101 m viewer.
        deliver_object_chat(
            &audience,
            &here,
            &mut router,
            &chat(ferroan_scripting::CHAT_SHOUT, 0, "sh"),
        )
        .expect("channel 0 builds a viewer packet");
        assert_eq!(
            chat_of(&take(&mut w_in_seat.rx)).len(),
            1,
            "9 m is inside the shout"
        );
        assert_eq!(chat_of(&take(&mut w_edge_seat.rx)).len(), 1);
        assert_eq!(
            chat_of(&take(&mut w_out_seat.rx)).len(),
            1,
            "11 m is inside the shout"
        );
        assert_eq!(chat_of(&take(&mut s_in_seat.rx)).len(), 1, "99 m hears");
        assert_eq!(
            chat_of(&take(&mut s_edge_seat.rx)).len(),
            1,
            "exactly 100 m hears"
        );
        assert!(
            chat_of(&take(&mut s_out_seat.rx)).is_empty(),
            "101 m does not"
        );
    }

    /// Q364: the say entry on a non-zero channel — the row's "any other
    /// channel reaches listens" for `llSay`. A say on channel 5 builds no
    /// viewer packet (the channel-0-and-debug rule) and reaches the listener
    /// registered on that channel; the same entry on channel 0 builds the
    /// packet the seated viewer receives. The client tests beside this drive
    /// `deliver_object_chat` with a hand-built line; this drives the entry a
    /// script's say actually crosses, so reverting it to the channel-0-only
    /// say path before it — the shape that built nothing for another channel —
    /// reddens the listener side here.
    #[tokio::test]
    async fn a_non_zero_channel_say_reaches_its_listener_and_no_viewer() {
        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let prim_at = [12.5, 40.0, 23.0];
        let mut root = ferroan_scene::blank_part();
        root.uuid = source;
        root.name = "Prim".to_owned();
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

        // A viewer and a listener prim both 5 m from the prim: inside the
        // 20 m say range, so only the channel gate can silence either.
        let viewer = Uuid::from_u128(0x3333);
        let listener_prim = Uuid::from_u128(0x7771);
        let at = [12.5, 45.0, 23.0];
        let here = places(&[(source, prim_at), (viewer, at), (listener_prim, at)]);
        let hub = RegionChat::new();
        let mut viewer_seat = hub.seat(viewer, "Viewer".to_owned());
        let audience = hub.audience();
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let item = Uuid::from_u128(0x8801);
        assert!(router.add(item, listener_prim, 5, "", Uuid::nil(), "") > 0);

        // Channel 5: no packet, and the listener registered on it hears.
        let packet =
            deliver_script_say(&frame, &audience, &here, &mut router, source, 5, "s").unwrap();
        assert!(
            packet.is_none(),
            "a non-zero, non-debug channel builds no viewer packet"
        );
        assert!(chat_of(&take(&mut viewer_seat.rx)).is_empty());
        let event = router
            .take(item)
            .expect("the listener on channel 5 queued nothing");
        assert_eq!(event.item, item);
        assert_eq!(event.channel, 5);
        assert_eq!(event.name, "Prim");
        assert_eq!(event.key, source.to_string());
        assert_eq!(event.message, "s");

        // Channel 0 through the same entry: the packet the viewer receives,
        // at the say's own type (`ChatTypeEnum.cs` 30-42: Say 1).
        let packet = deliver_script_say(&frame, &audience, &here, &mut router, source, 0, "z")
            .unwrap()
            .expect("channel 0 builds a viewer packet");
        assert_eq!(packet.chat_data.chat_type, 1);
        assert_eq!(packet.chat_data.source_id, source);
        assert_eq!(packet.chat_data.owner_id, owner);
        assert_eq!(chat_of(&take(&mut viewer_seat.rx)).len(), 1);
    }

    /// The shipped settings refuse the 65th registration: 64 listens per
    /// script as `RegionServerDefaults.ini` 2184 sets, and the 65th returns
    /// -1 with the readout, as the recording's fill scripts met it.
    #[test]
    fn the_shipped_settings_refuse_the_65th_registration() {
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        let item = Uuid::from_u128(0x8803);
        let host = Uuid::from_u128(0x8804);
        for channel in 1..=64 {
            assert!(
                router.add(item, host, channel, "", Uuid::nil(), "") > 0,
                "channel {channel} was refused"
            );
        }
        assert_eq!(router.add(item, host, 65, "", Uuid::nil(), ""), -1);
        assert!(
            ferroan_diag::metrics().lines().any(|line| line
                .starts_with(r#"ferroan_limit_hits_total{limit="script.listen-per-script""#)),
            "the refusal left no readout"
        );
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
        // The digest is this set's own (`default.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here.
        let digest = include_str!("../../../fixtures/script-oracle/default.sha256");
        assert_eq!(sha256_hex(text.as_bytes()), digest.trim());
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
        let mut router =
            ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits::default());
        let worker = ferroan_scripting::ScriptThread::start().unwrap();
        let (said, _) = worker
            .run_script_with(lsl, true, move |said| {
                let message = std::str::from_utf8(&said.message).unwrap_or("");
                let packet = deliver_script_say(
                    &frame,
                    &audience,
                    &places,
                    &mut router,
                    source,
                    said.channel,
                    message,
                );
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
        // The listen router holds no registrations, so the channel-0 say
        // reaches no listener and the viewer assertions below are unchanged.
        let mut router =
            ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits::default());
        let packet = deliver_script_say(
            &frame,
            &ChatAudience::empty(),
            &HashMap::new(),
            &mut router,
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
                &mut router,
                source,
                1,
                "entered",
            )
            .unwrap()
            .is_none()
        );
    }

    // ── P4.F3.1's recording (Q364) ───────────────────────────────────────────

    /// One `line` of `fixtures/script-oracle/whisper-say-shout.txt`: a chat as
    /// the pin's `Scene.SimChat` raised it, with the type the script spoke.
    #[derive(Debug)]
    struct WssLine {
        kind: String,
        channel: i32,
        at: [f32; 3],
        name: Vec<u8>,
        from: Uuid,
        owner: Uuid,
        message: Vec<u8>,
    }

    /// One `viewer` line: a `SendChatMessage` call the pin's `ChatModule` made
    /// to one seat, with the arguments as passed.
    #[derive(Debug)]
    struct WssCall {
        chat_type: u8,
        source_type: u8,
        audible: u8,
        from: Uuid,
        owner: Uuid,
        at: [f32; 3],
        name: Vec<u8>,
        message: Vec<u8>,
    }

    /// One `heard` line: a listen event the pin posted to one listener script.
    #[derive(Debug)]
    struct WssHeard {
        listener: String,
        channel: i32,
        name: Vec<u8>,
        key: Vec<u8>,
        message: Vec<u8>,
    }

    /// One `cut` line: a `CapChatBytes` case by the length and digest of each
    /// side, the long inputs not carried as text.
    #[derive(Debug)]
    struct WssCut {
        label: String,
        in_bytes: usize,
        in_sha: String,
        out_bytes: usize,
        out_sha: String,
    }

    #[derive(Debug, Default)]
    struct WssSection {
        name: String,
        speaker: Option<(String, Uuid, [f32; 3])>,
        listeners: Vec<(String, Uuid, [f32; 3])>,
        lines: Vec<WssLine>,
        viewers: Vec<(String, WssCall)>,
        packets: Vec<(String, Vec<u8>)>,
        heard: Vec<WssHeard>,
        cuts: Vec<WssCut>,
    }

    #[derive(Debug, Default)]
    struct WssRecording {
        pin: String,
        engine: String,
        caps: (i32, i32, i32),
        ranges: (i32, i32, i32),
        debug_channel: i32,
        owner: Uuid,
        seats: Vec<(String, Uuid, [f32; 3])>,
        sections: Vec<WssSection>,
        queue: Option<usize>,
    }

    fn parse_wss(text: &str) -> WssRecording {
        let mut out = WssRecording::default();
        let mut section = WssSection::default();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", sha] => out.pin = (*sha).to_owned(),
                ["engine", name] => out.engine = (*name).to_owned(),
                [
                    "caps",
                    "per-script",
                    per_script,
                    "per-region",
                    per_region,
                    "rate",
                    rate,
                ] => {
                    out.caps = (
                        per_script.parse().unwrap(),
                        per_region.parse().unwrap(),
                        rate.parse().unwrap(),
                    )
                }
                ["ranges", "whisper", w, "say", s, "shout", h] => {
                    out.ranges = (w.parse().unwrap(), s.parse().unwrap(), h.parse().unwrap())
                }
                ["debug", channel] => out.debug_channel = channel.parse().unwrap(),
                ["owner", id] => out.owner = id.parse().unwrap(),
                ["seat", name, id, "at", x, y, z] => {
                    out.seats
                        .push(((*name).to_owned(), id.parse().unwrap(), vec3(&[x, y, z])))
                }
                ["section", name] => {
                    if !section.name.is_empty() {
                        out.sections.push(std::mem::take(&mut section));
                    }
                    section.name = (*name).to_owned();
                }
                ["speaker", name, id, "at", x, y, z] => {
                    section.speaker =
                        Some(((*name).to_owned(), id.parse().unwrap(), vec3(&[x, y, z])))
                }
                ["listener", name, id, "at", x, y, z] => section.listeners.push((
                    (*name).to_owned(),
                    id.parse().unwrap(),
                    vec3(&[x, y, z]),
                )),
                [
                    "line",
                    kind,
                    channel,
                    "at",
                    x,
                    y,
                    z,
                    "name",
                    name,
                    "from",
                    from,
                    "owner",
                    owner,
                    "message",
                    message,
                ] => section.lines.push(WssLine {
                    kind: (*kind).to_owned(),
                    channel: channel.parse().unwrap(),
                    at: vec3(&[x, y, z]),
                    name: unhex(name),
                    from: from.parse().unwrap(),
                    owner: owner.parse().unwrap(),
                    message: unhex(message),
                }),
                [
                    "viewer",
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
                ] => section.viewers.push((
                    (*which).to_owned(),
                    WssCall {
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
                    section.packets.push(((*which).to_owned(), unhex(datagram)))
                }
                ["heard", listener, channel, name, key, message] => section.heard.push(WssHeard {
                    listener: (*listener).to_owned(),
                    channel: channel.parse().unwrap(),
                    name: unhex(name),
                    key: unhex(key),
                    message: unhex(message),
                }),
                [
                    "cut",
                    label,
                    "in",
                    in_bytes,
                    in_sha,
                    "out",
                    out_bytes,
                    out_sha,
                ] => section.cuts.push(WssCut {
                    label: (*label).to_owned(),
                    in_bytes: in_bytes.parse().unwrap(),
                    in_sha: (*in_sha).to_owned(),
                    out_bytes: out_bytes.parse().unwrap(),
                    out_sha: (*out_sha).to_owned(),
                }),
                ["queue", count] => out.queue = Some(count.parse().unwrap()),
                _ => panic!("unknown line in whisper-say-shout.txt: {line}"),
            }
        }
        if !section.name.is_empty() {
            out.sections.push(section);
        }
        out
    }

    /// The pin's own chat-type literals (`ChatTypeEnum.cs` 30-42: Whisper 0,
    /// Say 1, Shout 2, DebugChannel 6), not this workspace's constants, for the
    /// reason the typed-chat test above names: a wrong mapping in the packet
    /// builder must not be able to satisfy the assertion it ships with.
    fn wss_pin_type(kind: &str) -> u8 {
        match kind {
            "whisper" => 0,
            "say" => 1,
            "shout" => 2,
            "debug" => 6,
            other => panic!("the recording carries a {other} chat kind"),
        }
    }

    /// Q364 against the Phlox recording: the pin's own engine ran each
    /// section's script, and every chat line, every viewer call, every
    /// datagram, every listen the two listeners were posted and every cut is
    /// in `fixtures/script-oracle/whisper-say-shout.txt`. The Rust side
    /// computes the same lines through the frame's own `object_chat` — the
    /// computation the whisper and shout handlers hand to the sink — delivers
    /// them through `deliver_object_chat`, and compares each field, each
    /// datagram byte for byte and each digest against the file. A wrong range,
    /// a swapped type, a channel that reached a viewer, a dropped event or a
    /// cut that kept one byte too many shows up as a difference here.
    #[tokio::test]
    async fn the_whisper_say_shout_recording_matches_the_phlox_run() {
        let text = include_str!("../../../fixtures/script-oracle/whisper-say-shout.txt");
        let digest = include_str!("../../../fixtures/script-oracle/whisper-say-shout.sha256");
        assert_eq!(
            sha256_hex(text.as_bytes()),
            digest.trim(),
            "the recording is not the digest the oracle wrote beside it"
        );
        let rec = parse_wss(text);
        // The revision and the engine the run used: docs/REFERENCES.md's main
        // row, and the Phlox engine the shipped default script engine is.
        assert_eq!(rec.pin, "7dbaf74dd6d4c520d31875b7e37a31fade29323a");
        assert_eq!(rec.engine, "InWorldz.Phlox");
        // The caps and the ranges read back out of the engine, not taken from
        // the ini, so the compare compares the numbers the run enforced.
        assert_eq!(rec.caps, (64, 1000, 20));
        assert_eq!(rec.ranges, (10, 20, 100));
        // The caps the delivery applies are the recorded ranges, squared. The
        // pin's `TrySendChatMessage` compares a squared distance against a
        // per-type maximum (`ChatModule.cs` 418-459 at Pin10) and `DebugChannel`
        // carries no range at all, which the recording's debug section is the
        // evidence for: its two seats stand past a hundred metres and the owner's
        // is served anyway. Without this tie a wrong square in `range_limit`
        // would show up only as one seat's missing packet, and the seat count is
        // the one thing a collapsed comparison lets through.
        let (whisper, say, shout) = rec.ranges;
        assert_eq!(
            range_limit(wss_pin_type("whisper")),
            Some((whisper * whisper) as f32)
        );
        assert_eq!(range_limit(wss_pin_type("say")), Some((say * say) as f32));
        assert_eq!(
            range_limit(wss_pin_type("shout")),
            Some((shout * shout) as f32)
        );
        assert_eq!(
            range_limit(wss_pin_type("debug")),
            None,
            "the debug channel carries no range"
        );
        assert_eq!(rec.debug_channel, 2147483647);
        assert_eq!(rec.sections.len(), 8, "the recording holds eight sections");
        assert_eq!(rec.queue, Some(0), "the listeners' queues are empty");

        // The frame holds every speaking prim the recording names, under the
        // owner every one of its lines carries — one group per speaker. A group
        // answers a member's pose from its root (`stored_scene.rs`'s `speaker`),
        // so parts sharing one group would all report the first one's position:
        // the five sections that stand at a single point would then pass without
        // proving a pose for any of them, which is what the units section's
        // speaker, standing apart, exposed.
        let mut groups = Vec::new();
        for section in &rec.sections {
            let (name, uuid, at) = section
                .speaker
                .clone()
                .expect("a section names its speaker");
            let mut part = ferroan_scene::blank_part();
            part.uuid = uuid;
            part.name = name;
            part.owner_id = rec.owner;
            part.group_position = at;
            groups.push(ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            });
        }
        let frame =
            ferroan_scene::TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();

        // The places the pin resolved: every seat where it stands, every
        // speaker and every listener at the position the file carries. The
        // region's own resolver answers the seated agents only until Q366
        // (D-Q364-chat-resolver-poses), so the listen compare seats the two
        // listener prims here and the row's tripwire test in
        // `ferroan-region` pins the gap this map would hide.
        let mut places: HashMap<Uuid, [f32; 3]> =
            rec.seats.iter().map(|(_, id, at)| (*id, *at)).collect();
        for section in &rec.sections {
            let (_, uuid, at) = section.speaker.clone().unwrap();
            places.insert(uuid, at);
            for (_, id, at) in &section.listeners {
                places.insert(*id, *at);
            }
        }

        // The two listener scripts, registered on the channel the pin's section
        // spoke, each under its own item.
        let mut listeners: Vec<(String, Uuid, Uuid)> = Vec::new();
        for section in &rec.sections {
            for (name, prim, _) in &section.listeners {
                let item = Uuid::from_u128(0x9900 + listeners.len() as u128);
                listeners.push((name.clone(), *prim, item));
            }
        }
        let listen_channel = rec
            .sections
            .iter()
            .find(|section| section.name == "channel")
            .and_then(|section| section.heard.first())
            .map(|heard| heard.channel)
            .expect("the channel section records what its listeners heard");
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });
        for (name, prim, item) in &listeners {
            assert!(
                router.add(*item, *prim, listen_channel, "", Uuid::nil(), "") > 0,
                "the {name} listen was refused"
            );
        }

        // One section's lines, computed and delivered, compared to the file.
        let mut delivered: Vec<ferroan_scene::chat::ScriptChat> = Vec::new();
        for section in &rec.sections {
            let (_, speaker, _) = section.speaker.clone().unwrap();
            for line in &section.lines {
                let kind = match line.kind.as_str() {
                    "whisper" => ferroan_scripting::CHAT_WHISPER,
                    "say" => ferroan_scripting::CHAT_SAY,
                    "shout" => ferroan_scripting::CHAT_SHOUT,
                    other => panic!("the recording carries a {other} line"),
                };
                let message = String::from_utf8(line.message.clone()).expect("UTF-8 chat");
                let chat = frame
                    .object_chat(speaker, kind, line.channel, &message)
                    .expect("the frame computed the line")
                    .expect("the speaking part is in the frame");
                let tag = format!("the {} section's {} line", section.name, line.kind);
                assert_eq!(
                    chat.kind,
                    wss_pin_type(&line.kind),
                    "{tag}: the spoken type"
                );
                assert_eq!(chat.channel, line.channel, "{tag}: the channel");
                assert_eq!(
                    chat.message.as_bytes(),
                    line.message.as_slice(),
                    "{tag}: the cut text"
                );
                assert_eq!(chat.speaker, line.from, "{tag}: the speaking part");
                assert_eq!(
                    chat.name.as_bytes(),
                    line.name.as_slice(),
                    "{tag}: the speaker's name"
                );
                assert_eq!(chat.position, line.at, "{tag}: the speaking part's pose");
                assert_eq!(
                    chat.owner, line.owner,
                    "{tag}: the owner the debug rule keeps"
                );
                delivered.push(chat);
            }

            // The cut section carries no viewer line and no chat line: its
            // evidence is the six digests, so the inputs are rebuilt here and
            // proved by their own digest before the cut is compared.
            for cut in &section.cuts {
                let input = match cut.label.as_str() {
                    "exact" => "a".repeat(1024),
                    "over" => "b".repeat(1025),
                    "split" => format!("{}é", "c".repeat(1023)),
                    "empty" => String::new(),
                    // The supplementary character's two boundaries, written as
                    // the escape so this source file's encoding cannot change
                    // the text: 256 emoji are exactly the cap's 1024 bytes, and
                    // 1021 bytes of ASCII plus one emoji is 1025, so the pin
                    // drops the four-byte character whole rather than split it.
                    // Both counts are the pin encoder's, so a side that cut the
                    // engine's three-byte form of a unit would land elsewhere.
                    "emoji-exact" => "\u{1F600}".repeat(256),
                    "emoji-split" => format!("{}{}", "a".repeat(1021), "\u{1F600}"),
                    other => panic!("the recording carries a {other} cut"),
                };
                assert_eq!(
                    input.len(),
                    cut.in_bytes,
                    "the {} input's length",
                    cut.label
                );
                assert_eq!(
                    sha256_hex(input.as_bytes()),
                    cut.in_sha,
                    "the {} input is not the text the pin cut",
                    cut.label
                );
                let chat = frame
                    .object_chat(speaker, ferroan_scripting::CHAT_WHISPER, 0, &input)
                    .expect("the frame computed the cut")
                    .expect("the speaking part is in the frame");
                let cut_text = chat.message.as_bytes();
                assert_eq!(
                    cut_text.len(),
                    cut.out_bytes,
                    "the {} cut's length",
                    cut.label
                );
                assert_eq!(
                    sha256_hex(cut_text),
                    cut.out_sha,
                    "the {} cut is not the pin's",
                    cut.label
                );
                if cut.label == "empty" {
                    assert!(cut_text.is_empty(), "the empty message is delivered empty");
                }
            }
        }
        assert_eq!(
            delivered.len(),
            17,
            "the recording carries seventeen chat lines: nine across the range, debug and channel sections and the four each the units and lone sections speak"
        );

        // Pass one: the fields, per section, per seat.
        let hub = RegionChat::new();
        let mut seats: Vec<(String, ChatSeat)> = rec
            .seats
            .iter()
            .map(|(name, id, _)| (name.clone(), hub.seat(*id, name.clone())))
            .collect();
        let audience = hub.audience();
        let mut index = delivered.iter();
        for section in &rec.sections {
            for line in &section.lines {
                let chat = index.next().expect("a computed line per recorded one");
                let packet = deliver_object_chat(&audience, &places, &mut router, chat);
                // The pin's channel gate, read off the recording's own channel:
                // `ChatModule.OnChatFromWorld` returns before it delivers
                // unless the channel is 0 or DEBUG_CHANNEL (189-195).
                let want_packet = line.channel == 0 || line.channel == rec.debug_channel;
                assert_eq!(
                    packet.is_some(),
                    want_packet,
                    "the {} section's {} on channel {}",
                    section.name,
                    line.kind,
                    line.channel
                );
            }
            for (name, seat) in seats.iter_mut() {
                let items = take(&mut seat.rx);
                let got = chat_of(&items);
                let want: Vec<&WssCall> = section
                    .viewers
                    .iter()
                    .filter(|(other, _)| *other == *name)
                    .map(|(_, call)| call)
                    .collect();
                let tag = format!("seat {name} in the {} section", section.name);
                assert_eq!(
                    got.len(),
                    want.len(),
                    "{tag} got {} calls, the pin gave it {}",
                    got.len(),
                    want.len()
                );
                for (packet, call) in got.iter().zip(&want) {
                    assert_eq!(
                        packet.chat_data.chat_type, call.chat_type,
                        "{tag}: the type"
                    );
                    assert_eq!(
                        packet.chat_data.source_type, call.source_type,
                        "{tag}: the source type"
                    );
                    assert_eq!(
                        packet.chat_data.audible, call.audible,
                        "{tag}: the audible level"
                    );
                    assert_eq!(packet.chat_data.source_id, call.from, "{tag}: the source");
                    assert_eq!(packet.chat_data.owner_id, call.owner, "{tag}: the owner");
                    assert_eq!(
                        packet.chat_data.position,
                        Vec3::from_array(call.at),
                        "{tag}: the speaking part's pose"
                    );
                    assert_eq!(
                        wss_field(&packet.chat_data.from_name),
                        call.name.as_slice(),
                        "{tag}: the name field"
                    );
                    assert_eq!(
                        wss_field(&packet.chat_data.message),
                        call.message.as_slice(),
                        "{tag}: the message field"
                    );
                }
            }
            for heard in &section.heard {
                let (_, _, item) = listeners
                    .iter()
                    .find(|(name, _, _)| name == &heard.listener)
                    .unwrap_or_else(|| panic!("no listener named {}", heard.listener));
                let event = router
                    .take(*item)
                    .unwrap_or_else(|| panic!("{} heard nothing", heard.listener));
                assert_eq!(
                    event.channel, heard.channel,
                    "{}: the channel",
                    heard.listener
                );
                assert_eq!(
                    event.name.as_bytes(),
                    heard.name.as_slice(),
                    "{}: the speaker's name",
                    heard.listener
                );
                assert_eq!(
                    Uuid::parse_str(&event.key).expect("the speaker's key"),
                    Uuid::parse_str(std::str::from_utf8(&heard.key).expect("UTF-8 key"))
                        .expect("the recorded key"),
                    "{}: the speaker's key",
                    heard.listener
                );
                assert_eq!(
                    event.message.as_bytes(),
                    heard.message.as_slice(),
                    "{}: the message",
                    heard.listener
                );
            }
        }
        assert!(index.next().is_none(), "every computed line was delivered");
        for (name, _, item) in &listeners {
            assert!(
                router.take(*item).is_none(),
                "{name} heard more than the recording carries"
            );
        }

        // Pass two: the wire bytes. The pin's recording builds every datagram
        // on a fresh circuit, so each one is that circuit's first reliable
        // packet (`ChatCall.Datagram` refuses any other and asserts the
        // sequence is 1). A seat served three chats off one circuit would
        // carry that circuit's second and third sequence numbers where the
        // file carries ones, and the difference would be the circuit's rather
        // than the chat's. Every chat is therefore served to every seat by a
        // circuit of its own, seated with nothing else, and the bytes are
        // compared whole. The channel gate stays `deliver_object_chat`'s, so a
        // chat no viewer may hear still has to arrive at the delivery and come
        // out of it with nothing.
        let mut offset = 0usize;
        for section in &rec.sections {
            let mut chats: Vec<&ferroan_scene::chat::ScriptChat> = Vec::new();
            for _ in 0..section.lines.len() {
                chats.push(&delivered[offset]);
                offset += 1;
            }
            for (name, id, _) in &rec.seats {
                let want: Vec<Vec<u8>> = section
                    .packets
                    .iter()
                    .filter(|(seat, _)| seat == name)
                    .map(|(_, raw)| raw.clone())
                    .collect();
                let mut got: Vec<Vec<u8>> = Vec::new();
                for chat in &chats {
                    let hub = RegionChat::new();
                    let send = crate::circuit::SeatedSend::prepare(&hub, *id, name);
                    let audience = hub.audience();
                    let mut router =
                        ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
                            max_listens_per_script: 64,
                            ..Default::default()
                        });
                    deliver_object_chat(&audience, &places, &mut router, chat);
                    got.extend(send.datagrams().await);
                }
                assert_eq!(
                    got.len(),
                    want.len(),
                    "seat {name} got {} datagrams in the {} section, the pin sent it {}",
                    got.len(),
                    section.name,
                    want.len()
                );
                for (got, want) in got.iter().zip(&want) {
                    assert_eq!(got, want, "seat {name} in the {} section", section.name);
                }
            }
        }
        assert_eq!(offset, delivered.len(), "every computed line was served");
    }

    /// The wire form of a chat text field. The pin's `SendChatMessage` argument
    /// and Ferroan's `name_field`/`message_field` carry the same bytes plus the
    /// NUL terminator the packet writes, so the comparison drops the terminator
    /// and keeps every byte before it.
    fn wss_field(bytes: &[u8]) -> &[u8] {
        bytes.strip_suffix(b"\0").unwrap_or(bytes)
    }

    /// One section of the recording by name, which a section count above has
    /// already proved the file holds.
    fn wss_section<'a>(rec: &'a WssRecording, name: &str) -> &'a WssSection {
        rec.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }

    /// One of the recording's speakers driven through the real region-start
    /// path: the frame holds the part under the recording's own uuid, name,
    /// owner and pose, the chat sink collects what the chat path hands it, and
    /// `source` is the text the pin compiled. The sink's chats and the start's
    /// says come back in the order they were made — the says rode the outbox and
    /// the whisper and shout the sink, the split the pin's own `HostSimChat`
    /// and the drive's says make.
    fn wss_drive(
        name: &str,
        speaker: Uuid,
        at: [f32; 3],
        owner: Uuid,
        source: &str,
    ) -> (
        Vec<ferroan_scene::chat::ScriptChat>,
        Vec<ferroan_scene::HostSay>,
    ) {
        struct Collect(Arc<Mutex<Vec<ferroan_scene::chat::ScriptChat>>>);
        impl ferroan_scene::chat::ScriptChatSink for Collect {
            fn deliver(&self, chat: ferroan_scene::chat::ScriptChat) {
                self.0
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push(chat);
            }
        }

        let part_id = speaker;
        let item_id = Uuid::from_u128(0x5553);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_id;
        part.name = name.to_owned();
        part.owner_id = owner;
        part.group_position = at;
        let mut item = ferroan_scene::blank_item(1);
        item.item_id = item_id;
        item.inv_type = ferroan_scene::INV_TYPE_LSL;
        item.running = true;
        part.items.push(item);
        let frame = ferroan_scene::TerrainFrame::with_objects(
            None,
            Arc::new(vec![ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
        )
        .expect("the frame builds");

        let collected = Arc::new(Mutex::new(Vec::new()));
        frame
            .set_chat_sink(Some(Arc::new(Collect(Arc::clone(&collected)))))
            .expect("the sink installs")
            .blocking_wait()
            .expect("the sink is installed");

        // The layout the shipped ini gives a region, as the scene crate's own
        // whisper and shout tests use: Phlox the default, both engines loaded,
        // and no saved state.
        let outcome = frame
            .start_region_script(
                ferroan_scene::RegionScriptItem {
                    item_id,
                    part_id,
                    asset_id: Uuid::nil(),
                },
                source.as_bytes(),
                true,
                Box::new(|_| {}),
                ferroan_scene::EngineLayout::from_region("InWorldz.Phlox", true, true),
            )
            .expect("the start is taken")
            .blocking_wait()
            .expect("the start answers");

        let says = match outcome {
            ferroan_scene::RegionScriptOutcome::Started { says, .. } => says,
            other => panic!("the item did not start: {other:?}"),
        };
        let mut guard = collected
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        (std::mem::take(&mut *guard), says)
    }

    /// One unit-shaped section driven on Ferroan's engine and compared against
    /// the recording: every `line` under it answered by the chat sink or by the
    /// outbox, in the order the script spoke them, carrying the type, channel,
    /// message bytes, speaker, name and pose the pin's engine recorded. Returns
    /// how many lines it compared, which is the section's own count.
    fn wss_replay_lines(rec: &WssRecording, name: &str, source: &str) -> usize {
        let section = wss_section(rec, name);
        let (part, speaker, at) = section
            .speaker
            .clone()
            .expect("a section names its speaker");
        let (chats, says) = wss_drive(&part, speaker, at, rec.owner, source);
        let mut chats = chats.into_iter();
        let mut says = says.into_iter();
        let mut spoken = 0;
        for line in &section.lines {
            if line.kind == "say" {
                let got = says.next().unwrap_or_else(|| {
                    panic!("the {} line rode no say into the start's outbox", line.kind)
                });
                assert_eq!(got.channel, line.channel, "the say's channel");
                assert_eq!(
                    got.message,
                    line.message.as_slice(),
                    "the say's message bytes: the engine's three-byte form of a UTF-16 unit must not reach the outbox"
                );
            } else {
                let got = chats
                    .next()
                    .unwrap_or_else(|| panic!("the {} line reached no chat sink", line.kind));
                assert_eq!(got.kind, wss_pin_type(&line.kind), "the spoken type");
                assert_eq!(got.channel, line.channel, "the channel");
                assert_eq!(
                    got.message.as_bytes(),
                    line.message.as_slice(),
                    "the {} message bytes: the engine's three-byte form of a UTF-16 unit must not reach the chat path",
                    line.kind
                );
                assert_eq!(
                    got.speaker, line.from,
                    "the {} line's speaking part",
                    line.kind
                );
                assert_eq!(
                    got.name.as_bytes(),
                    line.name.as_slice(),
                    "the speaker's name"
                );
                assert_eq!(got.position, line.at, "the speaking part's pose");
            }
            spoken += 1;
        }
        assert!(
            says.next().is_none(),
            "the engine said more than the recording carries"
        );
        assert!(
            chats.next().is_none(),
            "the engine spoke more than the recording carries"
        );
        spoken
    }

    /// The one wire divergence this row's conversion leaves, pinned from
    /// Ferroan's side so it cannot drift under the decision that records it. A
    /// lone UTF-16 unit reaches the scene call as the engine's three-byte form,
    /// `strict_utf8_text` writes the pin's encoder's three bytes for it and the
    /// lossy read keeps that one character, so the line's message is U+FFFD and
    /// the packet's field carries its bytes and the terminator. The pin's field
    /// for the same message is empty: `LLClientView.SendChatMessage` writes the
    /// two zero bytes and no payload when `Util.StringToBytes1024` returns
    /// nothing for a string holding an unpaired unit (`LLClientView.cs`
    /// 1137-1148 at Pin10), and the mid-string case arrives as `a` and its
    /// terminator, length 2, where Ferroan carries all five content bytes. The
    /// walk behind the pin's field is libopenmetaverse's and not the pin's, and
    /// Ferroan's lossy read has replaced the unit before any field writer sees
    /// it, so `docs/decisions/D-Q364-the-unpaired-unit-packet-field.md` records
    /// both sides and names the row that closes the gap. This test is the
    /// tripwire on Ferroan's side of it: if the field's bytes ever move, the
    /// divergence stops being the one the decision records.
    #[tokio::test]
    async fn the_unpaired_units_message_field_is_pinned_from_ferroans_side() {
        // The engine's three-byte form of one unpaired unit and of the same unit
        // between two ASCII bytes — the set's first and fourth lone cases — and
        // the text the frame's conversion and lossy read leave from each.
        let converted = ferroan_scripting::strict_utf8_text(b"\xED\xA0\xBD");
        let text = String::from_utf8_lossy(&converted).into_owned();
        assert_eq!(text, "\u{FFFD}");
        let mixed =
            String::from_utf8_lossy(&ferroan_scripting::strict_utf8_text(b"a\xED\xA0\xBDb"))
                .into_owned();
        assert_eq!(mixed, "a\u{FFFD}b");

        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let near_id = Uuid::from_u128(0x3333);
        let prim_at = [12.5, 40.0, 23.0];
        let at = [12.5, 45.0, 23.0]; // 5 m out, inside the whisper's ten
        let hub = RegionChat::new();
        let mut near_seat = hub.seat(near_id, "Near".to_owned());
        let here = places(&[(near_id, at), (source, prim_at)]);
        let audience = hub.audience();
        let mut router = ferroan_scripting::ListenRouter::new(ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        });

        for (message, field) in [
            (text, vec![0xEF, 0xBF, 0xBD, 0x00]),
            (mixed, vec![0x61, 0xEF, 0xBF, 0xBD, 0x62, 0x00]),
        ] {
            let chat = ferroan_scene::chat::ScriptChat {
                kind: ferroan_scripting::CHAT_WHISPER,
                channel: 0,
                message: message.clone(),
                speaker: source,
                name: "Prim".to_owned(),
                position: prim_at,
                owner,
                viewers: ferroan_scene::chat::ChatViewers::Audience,
                destination: Uuid::nil(),
            };
            let packet = deliver_object_chat(&audience, &here, &mut router, &chat)
                .expect("channel 0 builds a viewer packet");
            assert_eq!(
                packet.chat_data.message.as_slice(),
                field.as_slice(),
                "the message field for {message:?}, which the pin leaves empty"
            );
            assert_eq!(
                chat_of(&take(&mut near_seat.rx)).len(),
                1,
                "the viewer in range received the line for {message:?}"
            );
        }
    }

    /// Q364's UTF-16 unit cases end to end through Ferroan's own bindings. The
    /// scripts are the ones the pin compiled: the set persists them beside the
    /// recording as `whisper-say-shout-units.lsl`,
    /// `whisper-say-shout-lone.lsl` and `whisper-say-shout-cut.lsl`, so this runs
    /// the pin's text and not a copy of it, and compares what Ferroan's engine
    /// answered against the lines and digests the pin's engine recorded.
    ///
    /// The recording compare above cannot see the conversion this row adds: it
    /// hands the frame the text the pin already wrote, so a side that passed the
    /// engine's three-byte form of a UTF-16 unit through `llWhisper` and
    /// `llShout` would still match it. Here the script runs, the binding
    /// converts, and the sink answers the pin's bytes or does not. Measured by
    /// the mutation battery: with the conversion removed this test answers nine
    /// bytes for a lone half where the pin writes three, the compare beside it
    /// stays green, and the four paired cases still match — the engine hands a
    /// complete pair over as its four UTF-8 bytes, so what the conversion changes
    /// end to end on these eight cases is the unpaired halves. The cap section
    /// counts the bytes the pin's encoder wrote, so a side that cut the engine's
    /// form would drop a different number of characters.
    #[test]
    fn the_unit_scripts_answer_the_pins_bytes_through_the_real_bindings() {
        let text = include_str!("../../../fixtures/script-oracle/whisper-say-shout.txt");
        let digest = include_str!("../../../fixtures/script-oracle/whisper-say-shout.sha256");
        assert_eq!(
            sha256_hex(text.as_bytes()),
            digest.trim(),
            "the recording is not the digest the oracle wrote beside it"
        );
        let rec = parse_wss(text);
        assert_eq!(rec.pin, "7dbaf74dd6d4c520d31875b7e37a31fade29323a");

        // The units section: the pair cases on all three types and the sliced
        // pair control, in the order the script spoke them.
        assert_eq!(
            wss_replay_lines(
                &rec,
                "units",
                include_str!("../../../fixtures/script-oracle/whisper-say-shout-units.lsl")
            ),
            4,
            "the units section speaks the four cases the set declares"
        );
        // The lone section: each unpaired half on its own and the mixed case. No
        // seat hears them, so the recording carries their chat lines and no
        // viewer or packet row — the pin's own packet walk truncates a message
        // at an unpaired unit, recorded in `WssLoneAt`'s comment and in
        // `docs/found/Q364.md` — and this is where their bytes are compared
        // against what Ferroan's engine answers.
        let lone = wss_section(&rec, "lone");
        assert!(
            lone.viewers.is_empty() && lone.packets.is_empty(),
            "the lone section carries a viewer or packet row, and the pin's packet walk truncates an unpaired unit's message"
        );
        assert_eq!(
            wss_replay_lines(
                &rec,
                "lone",
                include_str!("../../../fixtures/script-oracle/whisper-say-shout-lone.lsl")
            ),
            4,
            "the lone section speaks the four cases the set declares"
        );

        // The cap section: the same run over the six texts, compared by the
        // length and digest the file carries. The two supplementary-character
        // cases are the conversion's witness here — the cut counts the bytes the
        // pin's encoder wrote, so 256 emoji stay whole at exactly 1024 and
        // 1021 bytes of ASCII plus one emoji lose the four-byte character whole.
        let cut = wss_section(&rec, "cut");
        let (name, speaker, at) = cut.speaker.clone().expect("a section names its speaker");
        let source = include_str!("../../../fixtures/script-oracle/whisper-say-shout-cut.lsl");
        let (chats, says) = wss_drive(&name, speaker, at, rec.owner, source);
        assert!(says.is_empty(), "the cut section speaks no say");
        assert_eq!(
            chats.len(),
            cut.cuts.len(),
            "one chat per cut case the recording carries"
        );
        for (chat, row) in chats.iter().zip(&cut.cuts) {
            assert_eq!(
                chat.kind,
                wss_pin_type("whisper"),
                "the {} cut case is a whisper",
                row.label
            );
            assert_eq!(
                chat.channel, 0,
                "the {} cut case is on channel 0",
                row.label
            );
            // `String::len` is the byte count, which is what the recording's
            // out_bytes column holds: the pin's encoder wrote those bytes.
            assert_eq!(
                chat.message.len(),
                row.out_bytes,
                "the {} cut's length in bytes",
                row.label
            );
            assert_eq!(
                sha256_hex(chat.message.as_bytes()),
                row.out_sha,
                "the {} cut is not the pin's",
                row.label
            );
        }
    }

    // ── P4.F3.2's recording (Q365) ───────────────────────────────────────────

    /// One `line` of `fixtures/script-oracle/region-say-owner-say.txt`: a chat
    /// as the pin's `Scene.SimChat` raised it, with the type the script spoke.
    /// `llRegionSayTo` and `llOwnerSay` never reach `Scene.SimChat`, so a
    /// section of either carries no `line` row, and that absence is the pin's
    /// evidence and not a gap in the file.
    #[derive(Debug)]
    struct RsoLine {
        kind: String,
        channel: i32,
        at: [f32; 3],
        name: Vec<u8>,
        from: Uuid,
        owner: Uuid,
        message: Vec<u8>,
    }

    /// One `viewer` row: a `SendChatMessage` call the pin made to one seat, with
    /// the arguments as passed (`LLClientView.cs` 1115-1148 at Pin10).
    #[derive(Debug)]
    struct RsoCall {
        chat_type: u8,
        source_type: u8,
        audible: u8,
        from: Uuid,
        owner: Uuid,
        at: [f32; 3],
        name: Vec<u8>,
        message: Vec<u8>,
    }

    /// One `heard` row: a listen event the pin posted to one listener script.
    #[derive(Debug)]
    struct RsoHeard {
        listener: String,
        channel: i32,
        name: Vec<u8>,
        key: Vec<u8>,
        message: Vec<u8>,
    }

    /// One `cut` row: a `CapCharacters` case by the length and digest of each
    /// side. The long inputs are not carried as text; the compare rebuilds the
    /// same literal and proves it with the input digest, as Q364's does.
    #[derive(Debug)]
    struct RsoCut {
        label: String,
        in_bytes: usize,
        in_sha: String,
        out_bytes: usize,
        out_sha: String,
    }

    /// One `listener` row: a prim the run holds one `llListen` in, the channel
    /// it holds it on, its owner and the avatar it is worn by.
    #[derive(Clone, Debug)]
    struct RsoListener {
        name: String,
        prim: Uuid,
        at: [f32; 3],
        owner: Uuid,
        worn: Option<Uuid>,
        channel: i32,
    }

    /// One `seat` row: a viewer the pin seated for the whole run, and the
    /// `IsChildAgent` flag its presence read back after the seat was made.
    #[derive(Debug)]
    struct RsoSeat {
        name: String,
        id: Uuid,
        at: [f32; 3],
        child: bool,
    }

    #[derive(Debug, Default)]
    struct RsoSection {
        name: String,
        speaker: Option<(String, Uuid, [f32; 3], Uuid)>,
        listeners: Vec<RsoListener>,
        lines: Vec<RsoLine>,
        viewers: Vec<(String, RsoCall)>,
        packets: Vec<(String, Vec<u8>)>,
        heard: Vec<RsoHeard>,
        cuts: Vec<RsoCut>,
        quiet: Option<String>,
    }

    #[derive(Debug, Default)]
    struct RsoRecording {
        pin: String,
        engine: String,
        caps: (i32, i32, i32),
        ranges: (i32, i32, i32),
        debug_channel: i32,
        seats: Vec<RsoSeat>,
        sections: Vec<RsoSection>,
        queue: Option<usize>,
    }

    /// One field of a recording row. No `unwrap` on fixture text: every number,
    /// uuid, flag and hex field in the parser below comes back as the named
    /// failure the test reports, so a row that does not carry what its shape
    /// says fails by name and not by a bare panic with no message.
    fn rso_field<T, E: std::fmt::Display>(
        what: &str,
        text: &str,
        parse: impl Fn(&str) -> Result<T, E>,
    ) -> Result<T, String> {
        parse(text).map_err(|error| format!("{what} {text:?}: {error}"))
    }

    fn rso_i32(what: &str, text: &str) -> Result<i32, String> {
        rso_field(what, text, str::parse)
    }

    fn rso_usize(what: &str, text: &str) -> Result<usize, String> {
        rso_field(what, text, str::parse)
    }

    fn rso_uuid(what: &str, text: &str) -> Result<Uuid, String> {
        rso_field(what, text, Uuid::parse_str)
    }

    fn rso_flag(what: &str, text: &str) -> Result<bool, String> {
        match text {
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(format!("{what} {other:?} is neither true nor false")),
        }
    }

    /// The three words of an `at` field. The slice patterns below fix each row's
    /// arity, so this is called with three words whenever a row matched.
    fn rso_vec3(what: &str, words: &[&str]) -> Result<[f32; 3], String> {
        let (Some(x), Some(y), Some(z)) = (words.first(), words.get(1), words.get(2)) else {
            return Err(format!("{what} {words:?} carries no position"));
        };
        Ok([
            rso_field(&format!("{what} x"), x, str::parse)?,
            rso_field(&format!("{what} y"), y, str::parse)?,
            rso_field(&format!("{what} z"), z, str::parse)?,
        ])
    }

    fn rso_hex(what: &str, text: &str) -> Result<Vec<u8>, String> {
        if !text.len().is_multiple_of(2) {
            return Err(format!("{what} {text:?} is an odd number of hex digits"));
        }
        let mut out = Vec::with_capacity(text.len() / 2);
        for at in (0..text.len()).step_by(2) {
            let pair = &text[at..at + 2];
            out.push(
                u8::from_str_radix(pair, 16)
                    .map_err(|error| format!("{what} {text:?} is not hex: {error}"))?,
            );
        }
        Ok(out)
    }

    /// A `worn` field: `-` for a prim that is not an attachment, and the avatar's
    /// uuid otherwise.
    fn rso_worn(text: &str) -> Result<Option<Uuid>, String> {
        if text == "-" {
            return Ok(None);
        }
        rso_uuid("the listener's worn avatar", text).map(Some)
    }

    /// `fixtures/script-oracle/region-say-owner-say.txt`, or the named reason it
    /// did not parse.
    fn parse_rso(text: &str) -> Result<RsoRecording, String> {
        let mut out = RsoRecording::default();
        let mut section = RsoSection::default();
        for (number, row) in text.lines().enumerate() {
            let at = format!("line {}", number + 1);
            let words: Vec<&str> = row.split(' ').collect();
            match words.as_slice() {
                ["pin", sha] => out.pin = (*sha).to_owned(),
                ["engine", name] => out.engine = (*name).to_owned(),
                ["caps", "per-script", a, "per-region", b, "rate", c] => {
                    out.caps = (
                        rso_i32(&format!("{at} caps per-script"), a)?,
                        rso_i32(&format!("{at} caps per-region"), b)?,
                        rso_i32(&format!("{at} caps rate"), c)?,
                    )
                }
                ["ranges", "whisper", w, "say", s, "shout", h] => {
                    out.ranges = (
                        rso_i32(&format!("{at} ranges whisper"), w)?,
                        rso_i32(&format!("{at} ranges say"), s)?,
                        rso_i32(&format!("{at} ranges shout"), h)?,
                    )
                }
                ["debug", channel] => out.debug_channel = rso_i32(&format!("{at} debug"), channel)?,
                ["seat", name, id, "at", x, y, z, "child", flag] => out.seats.push(RsoSeat {
                    name: (*name).to_owned(),
                    id: rso_uuid(&format!("{at} seat"), id)?,
                    at: rso_vec3(&format!("{at} seat"), &[x, y, z])?,
                    child: rso_flag(&format!("{at} seat child"), flag)?,
                }),
                ["section", name] => {
                    if !section.name.is_empty() {
                        out.sections.push(std::mem::take(&mut section));
                    }
                    section.name = (*name).to_owned();
                }
                ["speaker", name, id, "at", x, y, z, "owner", owner] => {
                    section.speaker = Some((
                        (*name).to_owned(),
                        rso_uuid(&format!("{at} speaker"), id)?,
                        rso_vec3(&format!("{at} speaker"), &[x, y, z])?,
                        rso_uuid(&format!("{at} speaker owner"), owner)?,
                    ))
                }
                [
                    "listener",
                    name,
                    id,
                    "at",
                    x,
                    y,
                    z,
                    "owner",
                    owner,
                    "worn",
                    worn,
                    "channel",
                    channel,
                ] => section.listeners.push(RsoListener {
                    name: (*name).to_owned(),
                    prim: rso_uuid(&format!("{at} listener"), id)?,
                    at: rso_vec3(&format!("{at} listener"), &[x, y, z])?,
                    owner: rso_uuid(&format!("{at} listener owner"), owner)?,
                    worn: rso_worn(worn)?,
                    channel: rso_i32(&format!("{at} listener channel"), channel)?,
                }),
                [
                    "line",
                    kind,
                    channel,
                    "at",
                    x,
                    y,
                    z,
                    "name",
                    name,
                    "from",
                    from,
                    "owner",
                    owner,
                    "message",
                    message,
                ] => section.lines.push(RsoLine {
                    kind: (*kind).to_owned(),
                    channel: rso_i32(&format!("{at} line channel"), channel)?,
                    at: rso_vec3(&format!("{at} line"), &[x, y, z])?,
                    name: rso_hex(&format!("{at} line name"), name)?,
                    from: rso_uuid(&format!("{at} line from"), from)?,
                    owner: rso_uuid(&format!("{at} line owner"), owner)?,
                    message: rso_hex(&format!("{at} line message"), message)?,
                }),
                [
                    "viewer",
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
                ] => section.viewers.push((
                    (*which).to_owned(),
                    RsoCall {
                        chat_type: rso_byte(&format!("{at} viewer type"), chat_type)?,
                        source_type: rso_byte(&format!("{at} viewer source"), source_type)?,
                        audible: rso_byte(&format!("{at} viewer audible"), audible)?,
                        from: rso_uuid(&format!("{at} viewer from"), from)?,
                        owner: rso_uuid(&format!("{at} viewer owner"), owner)?,
                        at: rso_vec3(&format!("{at} viewer"), &[x, y, z])?,
                        name: rso_hex(&format!("{at} viewer name"), name)?,
                        message: rso_hex(&format!("{at} viewer message"), message)?,
                    },
                )),
                ["packet", which, datagram] => section.packets.push((
                    (*which).to_owned(),
                    rso_hex(&format!("{at} packet"), datagram)?,
                )),
                ["heard", listener, channel, name, key, message] => section.heard.push(RsoHeard {
                    listener: (*listener).to_owned(),
                    channel: rso_i32(&format!("{at} heard channel"), channel)?,
                    name: rso_hex(&format!("{at} heard name"), name)?,
                    key: rso_hex(&format!("{at} heard key"), key)?,
                    message: rso_hex(&format!("{at} heard message"), message)?,
                }),
                [
                    "cut",
                    label,
                    "in",
                    in_bytes,
                    in_sha,
                    "out",
                    out_bytes,
                    out_sha,
                ] => section.cuts.push(RsoCut {
                    label: (*label).to_owned(),
                    in_bytes: rso_usize(&format!("{at} cut in"), in_bytes)?,
                    in_sha: (*in_sha).to_owned(),
                    out_bytes: rso_usize(&format!("{at} cut out"), out_bytes)?,
                    out_sha: (*out_sha).to_owned(),
                }),
                ["quiet", name] => section.quiet = Some((*name).to_owned()),
                ["queue", count] => out.queue = Some(rso_usize(&format!("{at} queue"), count)?),
                _ => return Err(format!("{at} is a row this parser does not know: {row:?}")),
            }
        }
        if !section.name.is_empty() {
            out.sections.push(section);
        }
        Ok(out)
    }

    /// A byte-valued field of a recording row: the pin's `byte` arguments to
    /// `SendChatMessage`, which a negative or over-wide number is not.
    fn rso_byte(what: &str, text: &str) -> Result<u8, String> {
        let value = rso_i32(what, text)?;
        u8::try_from(value).map_err(|_| format!("{what} {text:?} is not a byte"))
    }

    /// The pin's own chat-type literals (`ChatTypeEnum.cs` 30-42 at Pin10:
    /// Whisper 0, Say 1, Shout 2, DebugChannel 6, Region 7, Owner 8, Direct 9),
    /// not this workspace's constants, for the reason Q364's `wss_pin_type`
    /// names: a wrong mapping in the packet builder must not be able to satisfy
    /// the assertion it ships with.
    fn rso_pin_type(kind: &str) -> u8 {
        match kind {
            "whisper" => 0,
            "say" => 1,
            "shout" => 2,
            "debug" => 6,
            "region" => 7,
            "owner" => 8,
            "direct" => 9,
            other => panic!("the recording carries a {other} chat kind"),
        }
    }

    /// One section's script: the text the pin compiled, persisted beside the
    /// recording by the set, so this runs the source and not a copy of it.
    fn rso_source(name: &str) -> &'static str {
        match name {
            "region0" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-region0.lsl")
            }
            "regionchannel" => {
                include_str!(
                    "../../../fixtures/script-oracle/region-say-owner-say-regionchannel.lsl"
                )
            }
            "regiondebug" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-regiondebug.lsl")
            }
            "regioncut" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-regioncut.lsl")
            }
            "saytodebug" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-saytodebug.lsl")
            }
            "saytonull" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-saytonull.lsl")
            }
            "saytobad" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-saytobad.lsl")
            }
            "saytoavatar" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-saytoavatar.lsl")
            }
            "saytochild" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-saytochild.lsl")
            }
            "saytoprim" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-saytoprim.lsl")
            }
            "saytoattachment" => {
                include_str!(
                    "../../../fixtures/script-oracle/region-say-owner-say-saytoattachment.lsl"
                )
            }
            "ownerpresent" => {
                include_str!(
                    "../../../fixtures/script-oracle/region-say-owner-say-ownerpresent.lsl"
                )
            }
            "ownerabsent" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-ownerabsent.lsl")
            }
            "ownergroup" => {
                include_str!("../../../fixtures/script-oracle/region-say-owner-say-ownergroup.lsl")
            }
            other => panic!("the recording holds no {other} section's script"),
        }
    }

    /// One section's speaker item. The recording carries no item id — the pin's
    /// harness makes one per rez and the file does not name it — so the compare
    /// gives every section its own, distinct from every seat's uuid, from every
    /// listener's and from every other section's.
    fn rso_item(index: usize) -> Uuid {
        Uuid::from_u128(0x5151_0000_0000_0000_0000_0000_0000_0000 + index as u128)
    }

    /// One listener's script item, from its own prim's uuid, so a listener's
    /// registration is its own and two listeners never share a queue.
    fn rso_listen_item(prim: Uuid) -> Uuid {
        Uuid::from_u128(
            u128::from_le_bytes(*prim.as_bytes()) ^ 0x7151_0000_0000_0000_0000_0000_0000_0000,
        )
    }

    /// The pose a seat is posted with: the recording's own position, the identity
    /// rotation and no velocity, as the scene crate's own Q365 rig posts one.
    fn rso_pose(at: [f32; 3]) -> ferroan_scene::Presence {
        ferroan_scene::Presence {
            position: at,
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        }
    }

    /// Let the frame thread serve what was queued before it. `set_child` is an
    /// inbound slot with no answer (`frame.rs` 6805-6807), so the wait is on the
    /// frame counter moving past the posts, as the scene crate's own Q365 rig
    /// waits; a flag still in flight would read as a root and the two sections
    /// that turn on the flag would answer the pin's opposite.
    fn rso_drain(frame: &ferroan_scene::TerrainFrame, ticks: u64) {
        let read = || {
            frame
                .frames()
                .expect("the frame counter reads")
                .blocking_wait()
                .expect("the frame answers")
        };
        let start = read();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while read() < start.saturating_add(ticks) {
            assert!(
                std::time::Instant::now() < deadline,
                "the frame did not tick in sixty seconds"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// The frame the whole recording runs on: one group per section's speaker
    /// under the uuid, name, owner and pose the file carries, and every seat
    /// posted as a presence at its own pose and with the child flag the file
    /// read back. One frame for all fourteen sections, as the pin's one run
    /// holds all fourteen prims and all four seats at once — which is also what
    /// makes a section's silence evidence rather than an empty rig.
    struct RsoRig {
        frame: ferroan_scene::TerrainFrame,
        collected: Arc<Mutex<Vec<ferroan_scene::chat::ScriptChat>>>,
    }

    impl RsoRig {
        fn new(rec: &RsoRecording) -> Result<Self, String> {
            struct Collect(Arc<Mutex<Vec<ferroan_scene::chat::ScriptChat>>>);
            impl ferroan_scene::chat::ScriptChatSink for Collect {
                fn deliver(&self, chat: ferroan_scene::chat::ScriptChat) {
                    self.0
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .push(chat);
                }
            }

            let mut groups = Vec::new();
            for (index, section) in rec.sections.iter().enumerate() {
                let (name, uuid, at, owner) = section
                    .speaker
                    .clone()
                    .ok_or_else(|| format!("the {} section names no speaker", section.name))?;
                let mut part = ferroan_scene::blank_part();
                part.uuid = uuid;
                part.name = name;
                part.owner_id = owner;
                part.group_position = at;
                let mut item = ferroan_scene::blank_item(1);
                item.item_id = rso_item(index);
                item.inv_type = ferroan_scene::INV_TYPE_LSL;
                item.running = true;
                part.items.push(item);
                groups.push(ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                });
            }
            let frame = ferroan_scene::TerrainFrame::with_objects(None, Arc::new(groups), None)
                .map_err(|error| format!("the frame builds: {error}"))?;

            let collected = Arc::new(Mutex::new(Vec::new()));
            frame
                .set_chat_sink(Some(Arc::new(Collect(Arc::clone(&collected)))))
                .map_err(|error| format!("the sink installs: {error}"))?
                .blocking_wait()
                .map_err(|error| format!("the sink is installed: {error}"))?;

            // Every seat, posted and drained before the first script runs, so a
            // scene call reads the child flags the recording states and not an
            // inbound one still in flight.
            for seat in &rec.seats {
                frame
                    .post_login(seat.id, rso_pose(seat.at), Uuid::nil())
                    .map_err(|error| format!("the seat posts: {error}"))?
                    .blocking_wait()
                    .map_err(|error| format!("the seat is posted: {error}"))?;
            }
            for seat in rec.seats.iter().filter(|seat| seat.child) {
                frame
                    .set_child(seat.id, true)
                    .map_err(|error| format!("the child flag posts: {error}"))?;
            }
            rso_drain(&frame, 2);
            Ok(Self { frame, collected })
        }

        /// One section's script run on the frame, and the two things it answers
        /// with: every line the chat sink took and every say the start's outbox
        /// carries, in the order they were made. The sink is drained before the
        /// start, so what comes back is this section's and not the last one's.
        fn run(
            &mut self,
            rec: &RsoRecording,
            index: usize,
            source: &str,
        ) -> Result<
            (
                Vec<ferroan_scene::chat::ScriptChat>,
                Vec<ferroan_scripting::HostSay>,
            ),
            String,
        > {
            self.collected
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clear();
            let section = rec
                .sections
                .get(index)
                .ok_or_else(|| format!("the recording holds no section {index}"))?;
            let (_, uuid, _, _) = section
                .speaker
                .clone()
                .ok_or_else(|| format!("the {} section names no speaker", section.name))?;
            let outcome = self
                .frame
                .start_region_script(
                    ferroan_scene::RegionScriptItem {
                        item_id: rso_item(index),
                        part_id: uuid,
                        asset_id: Uuid::nil(),
                    },
                    source.as_bytes(),
                    true,
                    Box::new(|_| {}),
                    ferroan_scene::EngineLayout::from_region("InWorldz.Phlox", true, true),
                )
                .map_err(|error| format!("the start is taken: {error}"))?
                .blocking_wait()
                .map_err(|error| format!("the start answers: {error}"))?;
            let says = match outcome {
                ferroan_scene::RegionScriptOutcome::Started { says, .. } => says,
                other => {
                    return Err(format!(
                        "the {} item did not start: {other:?}",
                        section.name
                    ));
                }
            };
            let mut guard = self
                .collected
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            Ok((std::mem::take(&mut *guard), says))
        }
    }

    /// Q365 against the Phlox recording: the pin's own engine ran each of the
    /// fourteen sections' scripts, and every chat line, every viewer call, every
    /// listen the run's listeners were posted and every `CapCharacters` cut is in
    /// `fixtures/script-oracle/region-say-owner-say.txt`. The Rust side runs the
    /// same fourteen texts — the ones the set persisted beside the recording —
    /// through its own bindings on a frame holding the recording's own parts,
    /// seats and child flags, delivers what they answer through the two paths
    /// `ferroan-region` installs (`deliver_script_say` for a start's says,
    /// `deliver_object_chat` for a sink's lines), and compares every field and
    /// every silence against the file.
    ///
    /// What the test is for is the three-way split the pin's calls make.
    /// `llRegionSay` speaks through `Scene.SimChat`, so its lines carry the chat
    /// module's audience rule and the file's channel gate and owner-only rule are
    /// its. `llRegionSayTo` on channel 0 and `llOwnerSay` never reach
    /// `Scene.SimChat`: each resolves one presence and calls `SendChatMessage` on
    /// it, with no channel gate, no distance and no cap, and the packet's source
    /// id and owner id are both the speaking prim (TB174). And the
    /// child-agent asymmetry between the two — `LSLSystemAPI.cs` 1653's
    /// `!sp.IsChildAgent` against 1596-1597's absence of one — is what
    /// `saytochild` and `ownerpresent` measure together: one avatar, served by
    /// one call and refused by the other, while the listens still hear the
    /// addressed line either way.
    ///
    /// One family of rows is compared by count and not by byte, and is named
    /// here so it is not mistaken for covered: the `packet` rows' wire bytes.
    /// Q364's second pass already holds this same packet builder byte for byte
    /// against the pin's `LLClientView.SendChatMessage`, and a second
    /// circuit-per-chat walk here would re-prove that builder rather than the
    /// three deliveries. What is compared is every field a datagram carries —
    /// type, source, owner, position, name and message — plus the per-seat
    /// parity between a section's `viewer` and `packet` rows, so neither family
    /// can be missing behind the other.
    ///
    /// The `heard` rows go through a router this test hands the recording's own
    /// hosts, because production's is closed until Q366 registers a listener:
    /// `deliver_object_chat` passes `&|_| None`, which
    /// [D-Q365-the-addressed-chat-host-resolver](../../../../../docs/decisions/D-Q365-the-addressed-chat-host-resolver.md)
    /// records as the pin's own unresolvable-host `continue`
    /// (`PhloxListenManager.cs` 553). The production router is driven beside it
    /// and asserted to have heard nothing in the four addressed sections, so
    /// that decision is witnessed here and not only cited.
    #[test]
    fn the_region_say_owner_say_recording_matches_the_phlox_run() {
        let text = include_str!("../../../fixtures/script-oracle/region-say-owner-say.txt");
        let digest = include_str!("../../../fixtures/script-oracle/region-say-owner-say.sha256");
        assert_eq!(
            sha256_hex(text.as_bytes()),
            digest.trim(),
            "the recording is not the digest the oracle wrote beside it"
        );
        let rec = match parse_rso(text) {
            Ok(rec) => rec,
            Err(problem) => panic!("the recording does not parse: {problem}"),
        };
        // docs/REFERENCES.md's main row, and the Phlox engine the shipped
        // default script engine is.
        assert_eq!(rec.pin, "7dbaf74dd6d4c520d31875b7e37a31fade29323a");
        assert_eq!(rec.engine, "InWorldz.Phlox");
        // The caps and the ranges read back out of the engine, not taken from
        // the ini, so a reach a section's listens show is a number this file
        // carries rather than a claim.
        assert_eq!(rec.caps, (64, 1000, 20));
        assert_eq!(rec.ranges, (10, 20, 100));
        assert_eq!(rec.debug_channel, 2147483647);
        assert_eq!(rec.queue, Some(0), "every listener's queue is empty");

        let names: Vec<&str> = rec.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "region0",
                "regionchannel",
                "regiondebug",
                "regioncut",
                "saytodebug",
                "saytonull",
                "saytobad",
                "saytoavatar",
                "saytochild",
                "saytoprim",
                "saytoattachment",
                "ownerpresent",
                "ownerabsent",
                "ownergroup",
            ],
            "the fourteen sections, in the order the set ran them"
        );
        for section in &rec.sections {
            assert!(
                section.speaker.is_some(),
                "the {} section names no speaker",
                section.name
            );
            if let Some(quiet) = &section.quiet {
                assert_eq!(
                    quiet, &section.name,
                    "the {} section's quiet row names another section",
                    section.name
                );
            }
        }

        // The seats, and the child flag each one reads back. Exactly one seat is
        // a child, and it is the seat the two sections that turn on the flag
        // address: `saytochild` sends to it and gets nothing on the viewer while
        // the attachment it wears hears the line, and `ownerpresent`'s speaker is
        // owned by it and IS served. A rig that seated every agent a root would
        // answer both the same way and the pair would prove nothing.
        let children: Vec<&RsoSeat> = rec.seats.iter().filter(|seat| seat.child).collect();
        assert_eq!(
            children.len(),
            1,
            "the recording marks {} seats as children",
            children.len()
        );
        let child_seat = children[0];
        let seat_of = |id: Uuid| rec.seats.iter().find(|seat| seat.id == id);
        let seat_named = |name: &str| rec.seats.iter().find(|seat| seat.name == name);

        let mut rig = match RsoRig::new(&rec) {
            Ok(rig) => rig,
            Err(problem) => panic!("the rig does not build: {problem}"),
        };

        let hub = RegionChat::new();
        let mut seats: Vec<(String, ChatSeat)> = rec
            .seats
            .iter()
            .map(|seat| (seat.name.clone(), hub.seat(seat.id, seat.name.clone())))
            .collect();
        let audience = hub.audience();

        // Every place the pin resolved: every seat where it stands, every
        // speaker and every listener at the position the file carries.
        let mut places: HashMap<Uuid, [f32; 3]> =
            rec.seats.iter().map(|seat| (seat.id, seat.at)).collect();
        for section in &rec.sections {
            if let Some((_, uuid, at, _)) = &section.speaker {
                places.insert(*uuid, *at);
            }
            for listener in &section.listeners {
                places.insert(listener.prim, listener.at);
            }
        }

        // The listeners the run holds, in the order the sections declared them.
        // A listener, once declared, is held for the rest of the run exactly as
        // the pin holds it, so a section's audience is every listener declared by
        // then and no later one.
        let mut alive: Vec<RsoListener> = Vec::new();
        let mut hosts: HashMap<Uuid, ferroan_scripting::ListenHost> = HashMap::new();
        let limits = ferroan_scripting::ListenLimits {
            max_listens_per_script: 64,
            ..Default::default()
        };
        // Handed the recording's hosts, so the `heard` rows are comparable.
        let mut router = ferroan_scripting::ListenRouter::new(limits);
        // Fed only through `deliver_object_chat` and `deliver_script_say`, whose
        // hosts resolver is closed, so what it hears is D-Q365's decision.
        let mut production = ferroan_scripting::ListenRouter::new(limits);

        let mut lines_seen = 0usize;
        let mut cuts_seen = 0usize;
        let mut heard_seen = 0usize;
        let mut viewers_seen = 0usize;

        for (index, section) in rec.sections.iter().enumerate() {
            let tag = section.name.clone();
            for listener in &section.listeners {
                let item = rso_listen_item(listener.prim);
                assert!(
                    !alive.iter().any(|held| held.prim == listener.prim),
                    "the {} listener is declared in two sections",
                    listener.name
                );
                assert!(
                    router.add(item, listener.prim, listener.channel, "", Uuid::nil(), "") > 0,
                    "the {} listener's listen was refused",
                    listener.name
                );
                assert!(
                    production.add(item, listener.prim, listener.channel, "", Uuid::nil(), "") > 0,
                    "the {} listener's listen was refused on the production router",
                    listener.name
                );
                hosts.insert(
                    listener.prim,
                    ferroan_scripting::ListenHost::Part {
                        attachment: listener.worn.is_some(),
                        owner: listener.owner,
                    },
                );
                alive.push(listener.clone());
            }

            // `production` is one router for all fourteen sections and its only
            // drain is the addressed-section silence check below, so an
            // unaddressed line an earlier section delivered — a region chat,
            // which asks neither resolver — would sit in a listener's queue and
            // redden a later section's check. Drain it before this section runs,
            // so what the check finds is what this section delivered.
            for held in &alive {
                while production.take(rso_listen_item(held.prim)).is_some() {}
            }

            let (chats, says) = match rig.run(&rec, index, rso_source(&section.name)) {
                Ok(answered) => answered,
                Err(problem) => panic!("the {tag} section did not run: {problem}"),
            };
            let Some((_, speaker, _, owner)) = &section.speaker else {
                panic!("the {tag} section names no speaker");
            };
            let speaker = *speaker;
            let owner = *owner;

            // ── What the script answered ─────────────────────────────────────
            // A `say` line is the type `ShoutError` speaks, and on Ferroan a
            // refusal rides the start's outbox rather than the chat sink, exactly
            // as `llSay` does in Q364's recording. Every other kind the file
            // carries here is a `Scene.SimChat` line and comes from the sink.
            let mut computed: Vec<ferroan_scene::chat::ScriptChat> = Vec::new();
            let mut say_used = 0usize;
            let mut chat_used = 0usize;
            if section.cuts.is_empty() {
                for line in &section.lines {
                    let kind = format!("the {tag} section's {} line", line.kind);
                    if line.kind == "say" {
                        let Some(got) = says.get(say_used) else {
                            panic!("{kind} rode no say into the start's outbox");
                        };
                        say_used += 1;
                        assert_eq!(
                            line.channel, rec.debug_channel,
                            "{kind}: the pin's ShoutError speaks on DEBUG_CHANNEL"
                        );
                        assert_eq!(got.channel, line.channel, "{kind}: the channel");
                        assert_eq!(
                            got.message, line.message,
                            "{kind}: the message bytes, `Script error: <text>` cut by CapChatBytes"
                        );
                        assert!(
                            line.message.starts_with(b"Script error: "),
                            "{kind}: the message is not a Script error line"
                        );
                        if tag == "region0" {
                            assert_eq!(
                                &got.message, b"Script error: llRegionSay: cannot use channel 0",
                                "the channel-0 refusal is not the pin's text at LSLSystemAPI.cs 1611"
                            );
                        }
                        if tag == "saytodebug" {
                            assert_eq!(
                                &got.message,
                                b"Script error: Cannot use llRegionSayTo() on DEBUG_CHANNEL.",
                                "the DEBUG_CHANNEL refusal is not the pin's text at LSLSystemAPI.cs 1646"
                            );
                        }
                    } else {
                        let Some(chat) = chats.get(chat_used) else {
                            panic!("{kind} reached no chat sink");
                        };
                        chat_used += 1;
                        assert_eq!(
                            chat.kind,
                            rso_pin_type(&line.kind),
                            "{kind}: the spoken type"
                        );
                        assert_eq!(chat.channel, line.channel, "{kind}: the channel");
                        assert_eq!(
                            chat.message.as_bytes(),
                            line.message.as_slice(),
                            "{kind}: the cut text"
                        );
                        assert_eq!(chat.speaker, line.from, "{kind}: the speaking part");
                        assert_eq!(
                            chat.name.as_bytes(),
                            line.name.as_slice(),
                            "{kind}: the name"
                        );
                        assert_eq!(chat.position, line.at, "{kind}: the speaking part's pose");
                        assert_eq!(
                            chat.owner, line.owner,
                            "{kind}: the owner the chat module's debug rule keeps"
                        );
                        // A `Scene.SimChat` line is the chat module's audience
                        // rule and is never addressed.
                        assert_eq!(
                            chat.viewers,
                            ferroan_scene::chat::ChatViewers::Audience,
                            "{kind}: llRegionSay speaks through Scene.SimChat"
                        );
                        assert_eq!(chat.destination, Uuid::nil(), "{kind}: unaddressed");
                        computed.push(chat.clone());
                    }
                    lines_seen += 1;
                }
            } else {
                assert!(
                    section.lines.is_empty(),
                    "the {tag} section carries chat lines and cut rows together"
                );
                for cut in &section.cuts {
                    let Some(chat) = chats.get(chat_used) else {
                        panic!("the {} cut case reached no chat sink", cut.label);
                    };
                    chat_used += 1;
                    // The input the pin cut, rebuilt here and proved by its own
                    // digest before the cut is compared.
                    let input: Vec<u8> = match cut.label.as_str() {
                        "exact" => b"a".repeat(1024),
                        "over" => b"a".repeat(1025),
                        // 1022 ASCII and one supplementary character: 1024 UTF-16
                        // code units and 1026 UTF-8 bytes. `CapCharacters` keeps
                        // all of it; `CapChatBytes`, the cut every other chat call
                        // in the file takes, would keep 1022 ASCII.
                        "emoji-fit" => format!("{}{}", "a".repeat(1022), "\u{1F600}").into_bytes(),
                        // 1023 ASCII and the same pair: the cut lands on the
                        // pair's high half and the pin backs one code unit off,
                        // dropping the pair whole.
                        "emoji-split" => {
                            format!("{}{}", "a".repeat(1023), "\u{1F600}").into_bytes()
                        }
                        // A lone high half between two ASCII characters. The
                        // pin's string holds one UTF-16 unit and its encoder
                        // writes U+FFFD's three bytes, so the input is five and
                        // not the engine's three-byte form's seven.
                        "lone-half" => vec![0x61, 0xEF, 0xBF, 0xBD, 0x62],
                        other => panic!("the recording carries a {other} cut"),
                    };
                    assert_eq!(
                        input.len(),
                        cut.in_bytes,
                        "the {} input's length",
                        cut.label
                    );
                    assert_eq!(
                        sha256_hex(&input),
                        cut.in_sha,
                        "the {} input is not the text the pin cut",
                        cut.label
                    );
                    assert_eq!(
                        chat.kind,
                        rso_pin_type("region"),
                        "the {} cut case is a region line",
                        cut.label
                    );
                    assert_eq!(
                        chat.channel, 8,
                        "the {} cut case is on the section's own channel",
                        cut.label
                    );
                    assert_eq!(
                        chat.message.len(),
                        cut.out_bytes,
                        "the {} cut's length in bytes",
                        cut.label
                    );
                    assert_eq!(
                        sha256_hex(chat.message.as_bytes()),
                        cut.out_sha,
                        "the {} cut is not the pin's",
                        cut.label
                    );
                    computed.push(chat.clone());
                    cuts_seen += 1;
                }
            }
            assert_eq!(
                say_used,
                says.len(),
                "the {tag} section's engine said more than the recording carries"
            );
            // The sections whose call never reaches `Scene.SimChat` carry no
            // `line` row at all, so the loop above counted none of them and
            // their sink lines are expected here instead. The pin's
            // `llRegionSayTo` (`LSLSystemAPI.cs` 1640-1676) and `llOwnerSay`
            // (1594-1605) call `SendChatMessage` and
            // `ListenManager.DeliverChat` directly and never raise a chat line,
            // while Ferroan's one `ScriptChat` serves both routes — the viewer
            // packet when its `viewers` says so, and the listen delivery always.
            // A section the pin refuses before it speaks carries no chat on
            // either side, which is why `saytonull` and `saytobad` expect none.
            let expected: usize = match tag.as_str() {
                "saytonull" | "saytobad" => 0,
                "saytoavatar" | "saytochild" | "saytoprim" | "saytoattachment" => 1,
                "ownerpresent" | "ownerabsent" | "ownergroup" => 1,
                _ => chat_used,
            };
            assert_eq!(
                chats.len(),
                expected,
                "the {tag} section's sink lines are not the {expected} the pin's call implies"
            );
            // These sections' sink lines join `computed` here, so the delivery
            // and the file's own `viewer`, `packet` and `heard` rows below
            // compare them; what each one's type, channel, `viewers` and
            // `destination` must be is asserted in the section's own block, read
            // off the file and not off this test.
            computed.extend_from_slice(&chats[chat_used..]);

            // ── The delivery ─────────────────────────────────────────────────
            // Every computed line through the path the region installs for it:
            // `deliver_object_chat` for a sink's line, which also builds the
            // viewer packet, and the same line through the router handed the
            // recording's hosts for the `heard` rows.
            for chat in &computed {
                deliver_object_chat(&audience, &places, &mut production, chat);
                router.deliver_object_chat(
                    chat.kind,
                    chat.speaker,
                    chat.channel,
                    &chat.name,
                    &chat.message,
                    chat.position,
                    chat.destination,
                    &|key: Uuid| places.get(&key).copied(),
                    &|key: Uuid| hosts.get(&key).copied(),
                );
            }
            // The refusals: the region's own say path, on the say the start's
            // outbox carried and not on a text this test wrote.
            for say in &says {
                let message = String::from_utf8_lossy(&say.message).into_owned();
                match deliver_script_say(
                    &rig.frame,
                    &audience,
                    &places,
                    &mut production,
                    speaker,
                    say.channel,
                    &message,
                ) {
                    Ok(_) => {}
                    Err(error) => panic!("the {tag} refusal did not deliver: {error}"),
                }
            }

            // ── Each seat's inbox against the file's viewer rows ─────────────
            for (name, seat) in seats.iter_mut() {
                let drained = take(&mut seat.rx);
                let got = chat_of(&drained);
                let want: Vec<&RsoCall> = section
                    .viewers
                    .iter()
                    .filter(|(other, _)| *other == *name)
                    .map(|(_, call)| call)
                    .collect();
                let seat_tag = format!("seat {name} in the {tag} section");
                assert_eq!(
                    got.len(),
                    want.len(),
                    "{seat_tag} got {} calls, the pin gave it {}",
                    got.len(),
                    want.len()
                );
                for (packet, call) in got.iter().zip(&want) {
                    assert_eq!(
                        packet.chat_data.chat_type, call.chat_type,
                        "{seat_tag}: the type"
                    );
                    assert_eq!(
                        packet.chat_data.source_type, call.source_type,
                        "{seat_tag}: the source type"
                    );
                    assert_eq!(
                        packet.chat_data.audible, call.audible,
                        "{seat_tag}: the audible level"
                    );
                    assert_eq!(
                        packet.chat_data.source_id, call.from,
                        "{seat_tag}: the source id"
                    );
                    assert_eq!(
                        packet.chat_data.owner_id, call.owner,
                        "{seat_tag}: the owner id, which TB174 records as the speaking prim on both direct sends and as the part's owner on the chat module's"
                    );
                    assert_eq!(
                        packet.chat_data.position,
                        Vec3::from_array(call.at),
                        "{seat_tag}: the speaking part's pose"
                    );
                    assert_eq!(
                        wss_field(&packet.chat_data.from_name),
                        call.name.as_slice(),
                        "{seat_tag}: the name field"
                    );
                    assert_eq!(
                        wss_field(&packet.chat_data.message),
                        call.message.as_slice(),
                        "{seat_tag}: the message field"
                    );
                }
                viewers_seen += got.len();
            }

            // A section's `packet` rows are its `viewer` rows' datagrams, one
            // each and in the same seat order, so neither family can be missing
            // behind the other.
            for (name, _) in seats.iter() {
                let viewers = section
                    .viewers
                    .iter()
                    .filter(|(other, _)| other == name)
                    .count();
                let packets = section
                    .packets
                    .iter()
                    .filter(|(other, _)| other == name)
                    .count();
                assert_eq!(
                    packets, viewers,
                    "seat {name} in the {tag} section carries {packets} packet rows and {viewers} viewer rows"
                );
            }

            // ── The listens ──────────────────────────────────────────────────
            for listener in &alive {
                let item = rso_listen_item(listener.prim);
                let want: Vec<&RsoHeard> = section
                    .heard
                    .iter()
                    .filter(|heard| heard.listener == listener.name)
                    .collect();
                let mut got: Vec<ferroan_scripting::ListenEvent> = Vec::new();
                while let Some(event) = router.take(item) {
                    got.push(event);
                }
                let name_tag = format!("the {} listener in the {tag} section", listener.name);
                assert_eq!(
                    got.len(),
                    want.len(),
                    "{name_tag} heard {} listens, the {} section records {}",
                    got.len(),
                    tag,
                    want.len()
                );
                for (event, heard) in got.iter().zip(&want) {
                    assert_eq!(event.channel, heard.channel, "{name_tag}: the channel");
                    assert_eq!(
                        event.name.as_bytes(),
                        heard.name.as_slice(),
                        "{name_tag}: the speaker's name"
                    );
                    assert_eq!(
                        event.key.as_bytes(),
                        heard.key.as_slice(),
                        "{name_tag}: the speaker's key"
                    );
                    assert_eq!(
                        event.message.as_bytes(),
                        heard.message.as_slice(),
                        "{name_tag}: the message"
                    );
                    heard_seen += 1;
                }
            }
            // The four addressed sections, on the production router whose hosts
            // resolver D-Q365 closes: an addressed line reaches no listen there,
            // which is the pin's own unresolvable-host `continue` at 553.
            if matches!(
                tag.as_str(),
                "saytoavatar" | "saytochild" | "saytoprim" | "saytoattachment"
            ) {
                for listener in &alive {
                    assert!(
                        production.take(rso_listen_item(listener.prim)).is_none(),
                        "the {} listener heard an addressed listen through the production router, whose hosts resolver D-Q365 closes",
                        listener.name
                    );
                }
            }

            // ── The quiet sections, asserted rather than skipped ─────────────
            if let Some(quiet) = &section.quiet {
                assert_eq!(quiet, &tag, "the quiet row names another section");
                assert!(
                    section.lines.is_empty(),
                    "the {tag} section carries a chat line"
                );
                assert!(
                    section.cuts.is_empty(),
                    "the {tag} section carries a cut row"
                );
                assert!(
                    section.viewers.is_empty(),
                    "the {tag} section carries a viewer row"
                );
                assert!(
                    section.packets.is_empty(),
                    "the {tag} section carries a packet row"
                );
                assert!(
                    section.heard.is_empty(),
                    "the {tag} section carries a heard row"
                );
                // Quiet measures what left the region, not what was computed:
                // the frame hands `llOwnerSay`'s line to the sink even when no
                // presence carries the owner, with `Nobody` for its viewers, and
                // the listen route refuses an owner's type at the pin's own
                // `default: return`. So a computed line is allowed here only if
                // it can reach no seat and no listen — and the `want`/`got`
                // comparison above is what proves the router delivered nothing.
                for chat in &computed {
                    assert_eq!(
                        chat.viewers,
                        ferroan_scene::chat::ChatViewers::Nobody,
                        "the {tag} section computed a line that reaches a seat"
                    );
                    assert_eq!(
                        chat.destination,
                        Uuid::nil(),
                        "the {tag} section computed an addressed line"
                    );
                }
                assert!(says.is_empty(), "the {tag} section answered a say");
            }

            // ── The addressed sections' own line ─────────────────────────────
            // `llRegionSayTo` and `llOwnerSay` raise no chat line through
            // `Scene.SimChat`, so their sections carry no `line` row and their
            // only answer is the sink's. What each one's `viewers` and
            // `destination` say is read against the file's own rows, so the
            // expectation is not this test's.
            match tag.as_str() {
                "saytoavatar" | "saytochild" | "saytoprim" | "saytoattachment" | "ownerpresent"
                | "ownerabsent" | "ownergroup" => {
                    let owner_call =
                        matches!(tag.as_str(), "ownerpresent" | "ownerabsent" | "ownergroup");
                    let kind = if owner_call { "owner" } else { "direct" };
                    let Some(chat) = computed.first() else {
                        panic!("the {tag} section answered no chat line");
                    };
                    assert_eq!(
                        chat.kind,
                        rso_pin_type(kind),
                        "the {tag} section's line is not the {} type the pin sends",
                        kind
                    );
                    assert!(
                        section.lines.is_empty(),
                        "the {tag} section carries a chat line, and the pin never calls Scene.SimChat for this call"
                    );
                }
                _ => {}
            }
            match tag.as_str() {
                "saytoavatar" => {
                    let Some(chat) = computed.first() else {
                        panic!("saytoavatar answered no chat line");
                    };
                    let ferroan_scene::chat::ChatViewers::Agent(agent) = chat.viewers else {
                        panic!(
                            "saytoavatar's line is {:?}, and the pin sends a channel-0 Direct chat to a present non-child avatar's client",
                            chat.viewers
                        );
                    };
                    let seat = match seat_of(agent) {
                        Some(seat) => seat,
                        None => panic!("saytoavatar's destination {agent} is not a recorded seat"),
                    };
                    assert!(
                        !seat.child,
                        "saytoavatar's destination {} reads a child, and the pin refuses one at 1653",
                        seat.name
                    );
                    let Some((name, call)) = section.viewers.first() else {
                        panic!("saytoavatar records no viewer row");
                    };
                    // The row's seat token is the recipient. Its `from` and
                    // `owner` fields are the packet's source and owner ids,
                    // which for a direct send are both the speaking prim and
                    // not the recipient (TB174).
                    assert_eq!(
                        seat_named(name).map(|seat| seat.id),
                        Some(agent),
                        "saytoavatar sent to a seat other than the one its viewer row names"
                    );
                    assert_eq!(
                        call.from, chat.speaker,
                        "saytoavatar's packet source is not the speaking prim"
                    );
                    assert_eq!(
                        call.owner, chat.speaker,
                        "saytoavatar's packet owner is not the speaking prim (TB174)"
                    );
                    assert_eq!(
                        seat_named(name).map(|seat| seat.child),
                        Some(false),
                        "saytoavatar's viewer seat {} does not read a root agent",
                        name
                    );
                    assert!(
                        section.heard.is_empty(),
                        "a channel-0 listen heard a chat addressed to an avatar and not to its prim or its attachment"
                    );
                    assert_eq!(
                        chat.destination, agent,
                        "saytoavatar's destination is not the avatar its viewer row names"
                    );
                }
                "saytochild" => {
                    let Some(chat) = computed.first() else {
                        panic!("saytochild answered no chat line");
                    };
                    assert_eq!(
                        chat.viewers,
                        ferroan_scene::chat::ChatViewers::Nobody,
                        "saytochild's line is not the pin's Nobody, and 1653's !sp.IsChildAgent is what this section measures"
                    );
                    let seat = match seat_of(chat.destination) {
                        Some(seat) => seat,
                        None => panic!(
                            "saytochild's destination {} is not a recorded seat, so the section cannot tell a child from an absent avatar",
                            chat.destination
                        ),
                    };
                    assert!(
                        seat.child,
                        "saytochild's destination {} does not read a child",
                        seat.name
                    );
                    assert_eq!(
                        seat.id, child_seat.id,
                        "saytochild does not address the recording's child seat"
                    );
                    assert!(
                        section.viewers.is_empty(),
                        "saytochild carries a viewer row, and the pin's 1653 test refuses a child"
                    );
                    // The addressed line still reaches the listens, and the one
                    // that hears it is the attachment the child wears — the
                    // second arm of DestIdMatches (594-595), read off the file's
                    // own listener row.
                    let Some(heard) = section.heard.first() else {
                        panic!(
                            "saytochild records no heard row, and the pin's DeliverChat runs on every call that parsed its key"
                        );
                    };
                    let listener = match alive.iter().find(|held| held.name == heard.listener) {
                        Some(listener) => listener,
                        None => {
                            panic!("saytochild's heard row names no listener the run holds")
                        }
                    };
                    assert_eq!(
                        listener.worn,
                        Some(child_seat.id),
                        "saytochild's hearing listener is not the attachment the child seat wears"
                    );
                    assert_eq!(
                        listener.owner, chat.destination,
                        "the attachment's owner is not the destination DestIdMatches' second arm compares"
                    );
                    assert_eq!(
                        chat.message.as_bytes(),
                        heard.message.as_slice(),
                        "the line the attachment heard is not the line the pin addressed"
                    );
                }
                "saytoprim" => {
                    let Some(chat) = computed.first() else {
                        panic!("saytoprim answered no chat line");
                    };
                    assert_eq!(
                        chat.viewers,
                        ferroan_scene::chat::ChatViewers::Nobody,
                        "saytoprim is not on channel 0, so the pin sends no viewer packet"
                    );
                    assert!(section.viewers.is_empty(), "saytoprim carries a viewer row");
                    assert_eq!(
                        section.heard.len(),
                        1,
                        "saytoprim records {} heard rows, and only the destination prim's listen hears an addressed chat",
                        section.heard.len()
                    );
                    let heard = &section.heard[0];
                    let listener = match alive.iter().find(|held| held.name == heard.listener) {
                        Some(listener) => listener,
                        None => panic!("saytoprim's heard row names no listener the run holds"),
                    };
                    assert!(
                        listener.worn.is_none(),
                        "saytoprim's destination is a prim and not an attachment"
                    );
                    assert_eq!(
                        chat.destination, listener.prim,
                        "saytoprim's destination is not the prim that heard it"
                    );
                }
                "saytoattachment" => {
                    let Some(chat) = computed.first() else {
                        panic!("saytoattachment answered no chat line");
                    };
                    assert_eq!(
                        chat.viewers,
                        ferroan_scene::chat::ChatViewers::Nobody,
                        "saytoattachment is not on channel 0, so the pin sends no viewer packet"
                    );
                    assert!(
                        section.viewers.is_empty(),
                        "saytoattachment carries a viewer row"
                    );
                    assert_eq!(
                        section.heard.len(),
                        1,
                        "saytoattachment records {} heard rows, and only the destination's attachment hears an addressed chat",
                        section.heard.len()
                    );
                    let heard = &section.heard[0];
                    let listener = match alive.iter().find(|held| held.name == heard.listener) {
                        Some(listener) => listener,
                        None => {
                            panic!("saytoattachment's heard row names no listener the run holds")
                        }
                    };
                    assert!(
                        listener.worn.is_some(),
                        "saytoattachment's hearing listener is not an attachment"
                    );
                    assert_eq!(
                        listener.worn,
                        Some(chat.destination),
                        "saytoattachment's attachment is not worn by the destination"
                    );
                    assert_eq!(
                        listener.owner, chat.destination,
                        "the attachment's OwnerID is not the destination, and DestIdMatches' second arm compares it"
                    );
                }
                "ownerpresent" => {
                    let Some(chat) = computed.first() else {
                        panic!("ownerpresent answered no chat line");
                    };
                    let ferroan_scene::chat::ChatViewers::Agent(agent) = chat.viewers else {
                        panic!(
                            "ownerpresent's line is {:?}, and the pin's presence test has no IsChildAgent arm so it serves the owner's presence whatever the flag reads",
                            chat.viewers
                        );
                    };
                    assert_eq!(
                        agent, owner,
                        "ownerpresent's line is not addressed to the owner"
                    );
                    let seat = match seat_of(owner) {
                        Some(seat) => seat,
                        None => panic!("ownerpresent's owner {owner} is not a recorded seat"),
                    };
                    assert!(
                        seat.child,
                        "ownerpresent's owner {} does not read a child, and the pin's missing IsChildAgent arm is what this section measures",
                        seat.name
                    );
                    assert_eq!(
                        seat.id, child_seat.id,
                        "ownerpresent does not address the recording's child seat"
                    );
                    assert_eq!(
                        chat.destination,
                        Uuid::nil(),
                        "ownerpresent is not addressed"
                    );
                    let Some((name, call)) = section.viewers.first() else {
                        panic!("ownerpresent records no viewer row");
                    };
                    assert_eq!(
                        seat_named(name).map(|seat| seat.id == child_seat.id),
                        Some(true),
                        "ownerpresent's viewer seat {} is not the child seat the pin served",
                        name
                    );
                    assert_eq!(
                        call.chat_type,
                        rso_pin_type("owner"),
                        "ownerpresent's viewer type is not Owner"
                    );
                    assert_eq!(
                        call.from, speaker,
                        "ownerpresent's packet source id is not the speaking prim"
                    );
                    assert_eq!(
                        call.owner, speaker,
                        "ownerpresent's packet owner id is not the speaking prim, which TB174 records at LSLSystemAPI.cs 1600-1602"
                    );
                    assert_eq!(
                        chat.owner, speaker,
                        "ownerpresent's line does not carry the prim as its owner"
                    );
                    assert!(
                        section.heard.is_empty(),
                        "a listen heard an owner say, and the chat never reaches Scene.SimChat so DeliverChat never runs"
                    );
                }
                "ownerabsent" | "ownergroup" => {
                    let Some(chat) = computed.first() else {
                        panic!("{tag} answered no chat line");
                    };
                    assert_eq!(
                        chat.viewers,
                        ferroan_scene::chat::ChatViewers::Nobody,
                        "{tag}'s owner has no presence, so the pin's `sp?.` sends nothing"
                    );
                    assert!(
                        seat_of(owner).is_none(),
                        "{tag}'s owner {owner} is a recorded seat, and the section measures an owner no presence carries"
                    );
                    assert_eq!(
                        chat.kind,
                        rso_pin_type("owner"),
                        "{tag}'s line is not the Owner type"
                    );
                    assert!(
                        section.viewers.is_empty() && section.heard.is_empty(),
                        "{tag} carries a viewer or a heard row"
                    );
                }
                "saytonull" | "saytobad" => {
                    assert!(
                        computed.is_empty() && says.is_empty(),
                        "{tag} answered something, and the pin returns at 1649 with nothing sent and no sleep taken"
                    );
                    assert!(
                        section.quiet.is_some(),
                        "{tag} is a refusal that delivers nothing and carries no quiet row"
                    );
                }
                _ => {}
            }
        }

        // The two absent owners are different ids: one is an id no presence
        // carries and the other a group's, and the file names both.
        let owner_of = |name: &str| {
            rec.sections
                .iter()
                .find(|section| section.name == name)
                .and_then(|section| section.speaker.as_ref())
                .map(|(_, _, _, owner)| *owner)
                .unwrap_or_else(|| panic!("the recording holds no {name} section's speaker owner"))
        };
        assert_ne!(
            owner_of("ownerabsent"),
            owner_of("ownergroup"),
            "the two absent-owner sections share one owner id, and the row names both cases"
        );
        assert!(
            seat_of(owner_of("ownerabsent")).is_none() && seat_of(owner_of("ownergroup")).is_none(),
            "an absent-owner section names an owner a seat carries"
        );

        // The parity totals: what the pin recorded is what Ferroan answered, row
        // for row, so a section that silently delivered nothing or a row that
        // was never consumed shows up here and not only in the per-section
        // counts above. The five cut cases and the shape of each section are
        // asserted where the section is walked.
        let recorded_lines: usize = rec.sections.iter().map(|s| s.lines.len()).sum();
        let recorded_cuts: usize = rec.sections.iter().map(|s| s.cuts.len()).sum();
        let recorded_heard: usize = rec.sections.iter().map(|s| s.heard.len()).sum();
        let recorded_viewers: usize = rec.sections.iter().map(|s| s.viewers.len()).sum();
        assert_eq!(lines_seen, recorded_lines, "the recording's chat lines");
        assert_eq!(cuts_seen, recorded_cuts, "the recording's cut cases");
        assert_eq!(heard_seen, recorded_heard, "the recording's heard rows");
        assert_eq!(
            viewers_seen, recorded_viewers,
            "the viewer calls Ferroan delivered are not the ones the pin recorded"
        );
        let cut_section = match rec.sections.iter().find(|s| s.name == "regioncut") {
            Some(section) => section,
            None => panic!("the recording holds no regioncut section"),
        };
        assert_eq!(
            cut_section.cuts.len(),
            5,
            "the cut section carries {} cases, and the set declares five",
            cut_section.cuts.len()
        );
        assert!(
            cut_section.lines.is_empty(),
            "the cut section carries a chat line"
        );
        // The speaker stands 200 m out on a channel no viewer answers, so the
        // section carries no viewer call and no packet. Its delivery is the one
        // listener the section declares on that channel: the pin's chat module
        // returns before it delivers on a channel that is neither 0 nor
        // DEBUG_CHANNEL (`ChatModule.cs` 192 at Pin10), and its
        // `PostListenEvent` copies the message with no byte cap
        // (`PhloxListenManager.cs` 751-789), so what the listener heard is the
        // cut text and the two row families are one evidence.
        assert!(
            cut_section.viewers.is_empty() && cut_section.packets.is_empty(),
            "the cut section's speaker stands 200 m out on a channel no viewer answers"
        );
        let cut_listeners: Vec<&RsoListener> = cut_section
            .listeners
            .iter()
            .filter(|listener| listener.channel == 8)
            .collect();
        assert_eq!(
            cut_listeners.len(),
            1,
            "the cut section declares {} listeners on channel 8, and its delivery evidence needs exactly one",
            cut_listeners.len()
        );
        let cut_listener = cut_listeners[0].name.clone();
        let heard: Vec<&RsoHeard> = cut_section
            .heard
            .iter()
            .filter(|row| row.listener == cut_listener)
            .collect();
        assert_eq!(
            heard.len(),
            cut_section.cuts.len(),
            "the {} listener heard {} of the section's {} cut lines",
            cut_listener,
            heard.len(),
            cut_section.cuts.len()
        );
        assert_eq!(
            cut_section.heard.len(),
            heard.len(),
            "a heard row in the cut section belongs to a listener that is not the section's own"
        );
        for (row, cut) in heard.iter().zip(&cut_section.cuts) {
            assert_eq!(
                row.channel, 8,
                "the {} line the listener heard is on another channel",
                cut.label
            );
            assert_eq!(
                row.message.len(),
                cut.out_bytes,
                "the {} line the listener heard is not the length the cut left",
                cut.label
            );
            assert_eq!(
                sha256_hex(&row.message),
                cut.out_sha,
                "the {} line the listener heard is not the text the cut left",
                cut.label
            );
        }
        // The discriminator the delivered-text bound turns on. One of the five
        // lines the pin posted is wider than the object-chat cut, so a bound at
        // 1,024 bytes drops that line and keeps the other four, and this
        // section's parity count is what reddens.
        let widest = heard
            .iter()
            .map(|row| row.message.len())
            .max()
            .unwrap_or_default();
        assert_eq!(
            widest, 1026,
            "the cut section's widest delivered line is {widest} bytes, and the emoji-fit case is 1024 code units and 1026 UTF-8 bytes"
        );
        assert!(
            widest > ferroan_scripting::LISTEN_FILTER_BYTES,
            "the cut section's widest delivered line is {widest} bytes, inside the object-chat cut, and no line in it tells a delivered-text bound at that cut from the pin's"
        );
        assert!(
            seats
                .iter_mut()
                .all(|(_, seat)| chat_of(&take(&mut seat.rx)).is_empty()),
            "a seat holds a chat no section delivered"
        );
    }
}
