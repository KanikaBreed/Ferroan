// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite PhloxExecutionScheduler.cs 1–29. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// From HalcyonGrid/phlox (Source/Halcyon.Phlox/VM/RuntimeState.cs, commit e805a56).
// Licence: Apache License 2.0, see ThirdPartyLicenses/Phlox.txt and licenses/Phlox.txt.
// Modified 2026 by Legion Builds. This file was changed: it keeps the admission
// rules and adds a FIFO take and a retention cap. It is not the VM.
//
// Ported to Rust for Ferroan from
//   Source/InWorldz.Phlox/VM/RuntimeState.cs
//   Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One script's event queue.
//!
//! Each queued event carries the detect array it posts: Phlox's `PostedEvent`
//! holds its `DetectVariables[]` beside the kind (`PostedEvent.cs` 22), the
//! posting attaches the records when it posts the event (`PhloxEngine.cs`
//! 1790) and the getters read them from the running event (`LSLSystemAPI.cs`
//! 5198), so in Ferroan too the array rides the queued event and survives the
//! push and the pop (P4.5). A touch carries its one record; a link message
//! the empty array.
//!
//! Phlox drops an ordinary event once the queue holds
//! [`EVENT_QUEUE_DEPTH`] events, and drops another script's answer once it
//! holds [`OTHER_ANSWER_LIMIT`]. `on_rez`, `state_entry`, `state_exit` and
//! `timer` stay queued past the depth. The scheduler's pre-check is what
//! drops the other-script answer at half the depth; `QueueEvent` alone would
//! still take it until the depth. `pop` takes the oldest event, which is how
//! that queue runs. Pin9 `QueueEvent` (`RuntimeState.cs` 481) does not cap
//! those four kinds. This queue still accepts them past 64, and it refuses
//! every further post once [`EVENT_RETAIN`] events are waiting, so a producer
//! that never takes cannot grow the vector. `llMinEventDelay` is a later row.
//!
//! P4.6 (Q240) gives the queue its first production user: a held region
//! session's [`PostedQueue`] rides these admission rules for the events the
//! session delivers — a fired timer's `TIMER` and a listen event with its four
//! arguments — and [`EventQueue::remove_timer`] ports the pin's
//! `RemovePendingTimerEvent` (`RuntimeState.cs` 574-590 at Pin10
//! 7dbaf74dd6), the removal every `llSetTimerEvent` request and every timer
//! arm makes first.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::detect::{DetectVars, RestoredDetectRecord};
use crate::state_doc::ParamValue;

use ferroan_diag::{
    Kind, SCRIPT_EVENT_QUEUE, SCRIPT_EVENT_RETAIN, SCRIPT_OTHER_ANSWER, drop_bound,
};

/// Events one script will still queue. Phlox `MAX_EVENT_QUEUE_DEPTH`.
pub const EVENT_QUEUE_DEPTH: usize = 64;

/// Another script's answer is queued only while the depth is under this.
/// Phlox `OTHER_ANSWER_LIMIT`, half the depth.
pub const OTHER_ANSWER_LIMIT: usize = EVENT_QUEUE_DEPTH / 2;

/// Events the queue will hold, including the four kinds that pass the depth.
///
/// Pin9 has no such cap. This is the resource bound.
pub const EVENT_RETAIN: usize = 256;

/// The kind of one posted event: what the admission rules act on. The event
/// itself is a [`PostedEvent`], the kind beside the detect array it carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posted {
    /// Anything that is not an overflow event or another script's answer.
    Ordinary,
    /// `on_rez`. Stays queued past the depth.
    OnRez,
    /// `state_entry`. Stays queued past the depth.
    StateEntry,
    /// `state_exit`. Stays queued past the depth.
    StateExit,
    /// `timer`. Stays queued past the depth.
    Timer,
    /// A dataserver answer that belongs to another script.
    OtherAnswer,
}

impl Posted {
    fn overflows(self) -> bool {
        matches!(
            self,
            Self::OnRez | Self::StateEntry | Self::StateExit | Self::Timer
        )
    }

    fn other_answer(self) -> bool {
        matches!(self, Self::OtherAnswer)
    }
}

/// One queued event: the kind the admission rules act on and the detect array
/// the event carries. Phlox's `PostedEvent` holds its `DetectVariables[]`
/// beside the kind (`PostedEvent.cs` 22): the posting attaches the records
/// when it posts the event (`PhloxEngine.cs` 1790) and the getters read them
/// from the running event (`LSLSystemAPI.cs` 5198), so in Ferroan the array
/// travels with the queued event and survives the push and the pop. A touch
/// carries its one record; a link message the empty array (P4.5).
#[derive(Clone, Debug, PartialEq)]
pub struct PostedEvent {
    kind: Posted,
    detect: DetectVars,
}

impl PostedEvent {
    /// An event of `kind` carrying no detect records: the empty array a link
    /// message posts (`ConvertDetectParams` of null, `PhloxEngine.cs` 2479).
    pub fn new(kind: Posted) -> Self {
        Self {
            kind,
            detect: DetectVars::empty(),
        }
    }

    /// An event of `kind` carrying `detect`, the records the event posts.
    pub fn with_detect(kind: Posted, detect: DetectVars) -> Self {
        Self { kind, detect }
    }

    /// The event's kind.
    pub fn kind(&self) -> Posted {
        self.kind
    }

    /// The detect array the event carries.
    pub fn detect(&self) -> &DetectVars {
        &self.detect
    }
}

/// The events still waiting for one script, in arrival order.
#[derive(Debug, Default)]
pub struct EventQueue {
    items: VecDeque<PostedEvent>,
}

impl EventQueue {
    /// An empty queue.
    pub fn new() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }

    /// How many events are waiting.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// No event is waiting.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Take the oldest event. The next ordinary post can use that room.
    pub fn pop(&mut self) -> Option<PostedEvent> {
        self.items.pop_front()
    }

    /// Queue `event`. False when Phlox would drop it, or when the queue
    /// already holds [`EVENT_RETAIN`] events.
    pub fn push(&mut self, event: PostedEvent) -> bool {
        let depth = u64::try_from(self.items.len()).unwrap_or(u64::MAX);
        let retain = u64::try_from(EVENT_RETAIN).unwrap_or(u64::MAX);
        if depth >= retain {
            drop_bound(
                SCRIPT_EVENT_RETAIN,
                Kind::Hard,
                retain,
                depth.saturating_add(1),
                "script event",
            );
            return false;
        }
        if event.kind().other_answer()
            && depth >= u64::try_from(OTHER_ANSWER_LIMIT).unwrap_or(u64::MAX)
        {
            drop_bound(
                SCRIPT_OTHER_ANSWER,
                Kind::Hard,
                u64::try_from(OTHER_ANSWER_LIMIT).unwrap_or(u64::MAX),
                depth.saturating_add(1),
                "script event",
            );
            return false;
        }
        if depth >= u64::try_from(EVENT_QUEUE_DEPTH).unwrap_or(u64::MAX)
            && !event.kind().overflows()
        {
            drop_bound(
                SCRIPT_EVENT_QUEUE,
                Kind::Hard,
                u64::try_from(EVENT_QUEUE_DEPTH).unwrap_or(u64::MAX),
                depth.saturating_add(1),
                "script event",
            );
            return false;
        }
        self.items.push_back(event);
        true
    }

    /// Remove the oldest queued `timer` event, if one waits. Pin9
    /// `RemovePendingTimerEvent` (`RuntimeState.cs` 574-590): the queue find
    /// removes the first event whose type is `TIMER`, and nothing is reported
    /// when no timer waits. `SetTimer` calls it on every request and
    /// `TrackTimer` calls it on every arm, so a fired timer that still waits
    /// in the queue is dropped when a later request re-arms or stops
    /// (`PhloxExecutionScheduler.cs` 1248, 3449). The return is the removed
    /// event's position from the front, for a queue that keeps a payload
    /// beside each kind.
    pub fn remove_timer(&mut self) -> Option<usize> {
        let at = self
            .items
            .iter()
            .position(|event| event.kind() == Posted::Timer)?;
        self.items.remove(at);
        Some(at)
    }
}

/// The four arguments one posted listen event carries: the channel, the
/// speaker's name, the speaker's key and the message, as the region's chat
/// delivery posts them to every matching script (`PostListenEvent`'s four
/// arguments, the LSL `listen()` handler's parameters).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenPost {
    /// The chat channel the line arrived on.
    pub channel: i32,
    /// The speaker's name, at most [`POST_NAME_BYTES`] bytes.
    pub name: Vec<u8>,
    /// The speaker's key, 16 bytes.
    pub key: [u8; 16],
    /// The message, at most [`POST_MESSAGE_BYTES`] bytes.
    pub message: Vec<u8>,
}

/// The cap on a posted listen event's name bytes. This is Ferroan's own bound
/// on outside input, not a port: the pin bounds nothing on the listen path.
/// `PhloxListenManager.DeliverChat` takes the speaker's name as a string
/// (`PhloxListenManager.cs` 485) and `PostListenEvent` puts it in the event as
/// `name ?? string.Empty` (751-769, the argument at 765), and that file carries
/// no byte cap of any kind. The number is the pin's chat name field, which is
/// the viewer's wire form of a name and not this event's argument:
/// `LLClientView.SendChatMessage` (`LLClientView.cs` 1115) writes it with
/// `osUTF8Getbytes` into a 255-byte destination (1125), and the call spends one
/// byte of that on the terminator (`Util.cs` 2993, in the overload declared at
/// 2991), so the field's own content is 254. Reusing 255 keeps one bound under
/// the one id that reports both this route and that field (`script.chat-name`,
/// the wire field at `crates/ferroan-scene/src/frame.rs` `OBJECT_SAY_NAME`,
/// whose own `name_field` already cuts to `max_with_nul - 1`); a name the pin's
/// listen path would pass whole is refused past 255 bytes here.
pub const POST_NAME_BYTES: usize = 255;

/// The cap on a posted listen event's message bytes. As with the name, this is
/// Ferroan's own bound and not the pin's: `PostListenEvent` passes the message
/// as `message ?? string.Empty` (`PhloxListenManager.cs` 767), and `CapChatBytes`
/// is an outbound cap — `llSay` cuts the script's own message with it
/// (`LSLSystemAPI.cs` 1541, the constant at 1563 and the cut at 1570) — not a
/// cap on what a script hears. 1,024 is that number reused as an outside-input
/// bound, the same value `script.chat-bytes` reports.
pub const POST_MESSAGE_BYTES: usize = 1024;

/// The five values one posted `remote_data` event carries beside the script
/// item it belongs to: the event's type, the channel, the message id and the
/// data, as the module's pump posts them to the one script they are for
/// (`XmlRequest.CheckXMLRPCRequests`,
/// `Source/Phlox.ScriptEngine/AsyncCommand/Plugins/XmlRequest.cs` 55-112 at
/// Pin10 `7dbaf74dd6`), and as the open's own body posts them (`LSLSystemAPI.cs`
/// 15484-15510). The `sender` argument the pin passes is `String.Empty` on all
/// three kinds (the open's `string.Empty` at 15497, `XmlRequest.cs` 81 and 103),
/// so the delivery pushes the empty string and the payload does not carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDataPost {
    /// The event's type: 1 the channel opened (`LSLSystemAPI.cs` 15497's
    /// `1`), 2 an inbound request (`XmlRequest.cs` 78), 3 an outbound send's
    /// answer (`XmlRequest.cs` 100).
    pub kind: i32,
    /// The channel's text: the opened channel for kinds 1 and 2, and the
    /// `llSendRemoteData` channel argument as the script passed it for kind 3
    /// (`srdInfo.Channel`, `XmlRequest.cs` 101 — the raw text, which is the
    /// method name when it is not a UUID, `XMLRPCModule.cs` 706-711). At most
    /// [`POST_KEY_BYTES`] bytes.
    pub channel: Vec<u8>,
    /// The message id's text: the zero key for the open, the request's random
    /// message id for the inbound (`RPCRequestInfo`'s `UUID.Random()`,
    /// `XMLRPCModule.cs` 537), and the send's request id for the answer. At
    /// most [`POST_KEY_BYTES`] bytes.
    pub message_id: Vec<u8>,
    /// The data's integer: the inbound request's `IntValue`, the answer's
    /// reply integer or the fault code, and 0 for the open.
    pub idata: i32,
    /// The data's text: the inbound request's `StringValue`, the answer's
    /// reply string or the failure's message, and the empty text for the open.
    /// At most [`POST_DATA_BYTES`] bytes.
    pub sdata: Vec<u8>,
}

/// The cap on a posted `remote_data` event's channel and message-id bytes.
/// Ferroan's own bound, not the pin's: the pin's pump passes both as strings
/// with no cap (`XmlRequest.cs` 79-80 and 101-102, every bare `XmlRequest.cs`
/// citation in this file naming the Phlox pump the header above cites). A
/// kind-1 or kind-2 channel and both message ids are UUID text on every path
/// that posts them, and 64 is the cap the scene-call keys already ride under
/// (`script.scene-key-bytes`, `crates/ferroan-scripting/src/scene.rs`). A
/// kind-3 channel is the one slot that need not be a UUID: it is the script's
/// own `llSendRemoteData` channel argument, the raw text the module puts on
/// the wire as the method name when it is not a UUID (`XMLRPCModule.cs`
/// 706-711), and the pin carries it at any length — the body takes it as a
/// `string` and passes it on whole (`LSLSystemAPI.cs` 15511-15534, the call at
/// 15525), `SendRemoteData` stores it in the request with no length test
/// (`XMLRPCModule.cs` 383-400, the field at 637 and its assignment at 678),
/// and the pump posts it back (`XmlRequest.cs` 101). Ferroan bounds the slot
/// at this same 64 twice instead: the scene-call key reader refuses the
/// argument past it and stops the script (`FERROAN_SCENE_KEY_BYTES`,
/// `executor.cpp`, reported under `script.scene-key-bytes`), and this cap
/// refuses the answer past it. A channel text over 64 bytes therefore runs at
/// the pin and is refused here. That is a divergence, not a cap no pinned path
/// reaches, and `docs/found/Q443.md` records it with its evidence.
pub const POST_KEY_BYTES: usize = 64;

/// The cap on a posted `remote_data` event's data bytes. Ferroan's own bound,
/// not the pin's: the module bounds the inbound request's members at 8,192
/// bytes when it parses them (`xmlrpc.value-bytes`,
/// `crates/ferroan-region/src/xmlrpc.rs`) and bounds an answer's members the
/// same way, but the send's failure text is the transport's own exception
/// message with no cap at the pin (`SendRequest`'s catch, `XMLRPCModule.cs`
/// 783-788, stores `we.Message` whole). 8,192 is that same number reused, so
/// every text the module itself bounds rides through and only an unbounded
/// transport failure text is refused, reported under
/// `script.remote-data-post-bytes` before the copy.
pub const POST_DATA_BYTES: usize = 8192;

/// The three values one posted `control` event carries (Q475): the agent's
/// key and the two flag words the pin's `SendControlsToScripts` posts to
/// each registered script (`ScenePresence.cs` 6679-6740 at Pin10) —
/// `localHeld`, the controls the agent holds within the mask `llTakeControls`
/// asked for, and `localChange`, the held word XOR the last commands word
/// over the two masks the script holds. The handler reads them as
/// `control(key id, integer level, integer edge)` (`builtins.txt` 1629, the
/// pin's own declaration `SupportedEventList.cs` 124-131).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlPost {
    /// The agent's key: the 16 bytes the engine interns as a key — the
    /// hyphenated text's bytes in order, the way `parse_uuid_str` assembles
    /// them (`llsl.cpp` 810-905); a frame-side producer takes
    /// `Uuid::as_bytes()`, the same order.
    pub agent: [u8; 16],
    /// `localHeld`: the held controls within the mask the script asked for.
    pub held: i32,
    /// `localChange`: the edges since the last posting.
    pub changed: i32,
}

/// The nine object events a touch or a collision post carries (Q272, P4.20).
/// Phlox raises them from three doors: the region's grab path posts
/// `touch_start`, `touch` (a grab update, which the scheduler may fold) and
/// `touch_end` (`PhloxEngine.cs` 1115-1156 at Pin10 `7dbaf74dd6`, the posts
/// at 1126, 1144 and 1155); the scene's collision triggers post the three
/// collision kinds with the filtered collider count (1229-1247); and the
/// land triggers post the three land kinds with the ground position and the
/// empty detect array (1292-1310). The engine's event table declares the
/// nine handlers (`builtins.txt` 1615-1623 at the pinned slua), and the
/// engine's own event numbers — the `LSLEvent` indices in
/// `LSLBuiltins.h`'s `LUAU_LSL_EVENTS`, `touch_start` third — are what the
/// head crosses the boundary with ([`ObjectEvent::index`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectEvent {
    /// `touch_start`: the region's grab path's first post (1125).
    TouchStart,
    /// `touch`: the `touch()` repeat's post, or a grab update the scheduler
    /// did not fold (1144, the scheduler's fire at
    /// `PhloxExecutionScheduler.cs` 1609-1620).
    Touch,
    /// `touch_end`: the region's degrab post (1155).
    TouchEnd,
    /// `collision_start` (1233).
    CollisionStart,
    /// `collision` (1240).
    Collision,
    /// `collision_end` (1247).
    CollisionEnd,
    /// `land_collision_start` (1295).
    LandCollisionStart,
    /// `land_collision` (1302).
    LandCollision,
    /// `land_collision_end` (1309).
    LandCollisionEnd,
}

impl ObjectEvent {
    /// The engine's event index: the `LSLEvent` number the head carries
    /// (3 `touch_start` through 11 `land_collision_end`,
    /// `LSLBuiltins.h`'s `LUAU_LSL_EVENTS` in file order from 1). The C
    /// boundary refuses an index outside the nine. Constant so the handler
    /// mask's touch bit can name the same index (Q272).
    pub const fn index(self) -> i32 {
        match self {
            Self::TouchStart => 3,
            Self::Touch => 4,
            Self::TouchEnd => 5,
            Self::CollisionStart => 6,
            Self::Collision => 7,
            Self::CollisionEnd => 8,
            Self::LandCollisionStart => 9,
            Self::LandCollision => 10,
            Self::LandCollisionEnd => 11,
        }
    }

    /// The event's name as the recording's trace spells it: the Phlox event
    /// type the tap's `Done.Type` prints (`SupportedEventList.Events`'
    /// names, which the harness's `EventTap.Log` writes).
    pub fn name(self) -> &'static str {
        match self {
            Self::TouchStart => "TOUCH_START",
            Self::Touch => "TOUCH",
            Self::TouchEnd => "TOUCH_END",
            Self::CollisionStart => "COLLISION_START",
            Self::Collision => "COLLISION",
            Self::CollisionEnd => "COLLISION_END",
            Self::LandCollisionStart => "LAND_COLLISION_START",
            Self::LandCollision => "LAND_COLLISION",
            Self::LandCollisionEnd => "LAND_COLLISION_END",
        }
    }

    /// True for the three land kinds: the vector argument and the empty
    /// detect array (`PhloxEngine.cs` 1292-1310 post `detobj.posVector` with
    /// `s_emptyDetectParams`).
    pub fn is_land(self) -> bool {
        matches!(
            self,
            Self::LandCollisionStart | Self::LandCollision | Self::LandCollisionEnd
        )
    }

    /// True for the three touch kinds: the state machine the pin's scheduler
    /// keeps beside the queue (`CheckAndResetTouchWait`,
    /// `PhloxExecutionScheduler.cs` 1634-1668) acts on them.
    pub fn is_touch(self) -> bool {
        matches!(self, Self::TouchStart | Self::Touch | Self::TouchEnd)
    }
}

/// One posted object event and the data it carries (Q272): the event, the
/// ground position the three land kinds post, and the detect records the
/// event rides — one for a touch, the collider records for a collision, the
/// empty array for a land event (`PhloxEngine.cs` 1214's
/// `s_emptyDetectParams`, the land posts at 1292-1310).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectPost {
    /// The event the pin's subscription raises.
    pub event: ObjectEvent,
    /// True for a grab update posted as a `touch`: the scheduler decides at
    /// dispatch whether it is data on the repeat already waiting or an event
    /// of its own (`PostGrabUpdate`, `PhloxExecutionScheduler.cs` 762-770;
    /// `FoldGrabUpdate`, 1691-1699).
    pub grab_update: bool,
    /// The ground position the land kinds post as their only argument
    /// (`detobj.posVector`, `PhloxEngine.cs` 1292-1310). Zero for the other
    /// six, which post the count.
    pub pos: [f32; 3],
    /// The detect records the event carries: `DetectVariables[]` on Phlox's
    /// `PostedEvent` (`PostedEvent.cs` 22), filled by `ConvertDetectParams`
    /// (`PhloxEngine.cs` 2477-2510) from what the grab path or the physics
    /// dispatch saw.
    pub detect: DetectVars,
}

impl ObjectPost {
    /// The integer argument the engine posts with the event: the detect
    /// record count. The pin posts the touch kinds with their one record's
    /// count (`PostTouchEvent`'s `new object[] { 1 }`,
    /// `PhloxEngine.cs` 1189-1190; `GrabUpdateParams`' the same, 1193-1196)
    /// and the collision kinds with the filtered collider count
    /// (`new object[] { det.Length }`, the posts at 1233, 1240 and 1247).
    /// The land kinds post the position and no count; zero is that
    /// argument's stand-in, which the drive never pushes for them.
    pub fn count(&self) -> i32 {
        if self.event.is_land() {
            0
        } else {
            // The record count is at [`POST_DETECT_RECORDS`], refused past
            // it before the copy, so the cast cannot overflow.
            i32::try_from(self.detect.len()).unwrap_or(i32::MAX)
        }
    }
}

/// The detect records one touch or collision post may carry (Q272).
/// Ferroan's own bound, not the pin's: `FilteredColliders` builds one record
/// per collider with no cap (`PhloxEngine.cs` 1257-1276), and the touch posts
/// carry one. The number is the crate's per-event count convention — the
/// listen cap, the lane's event cap and the permission log's all ride 64 —
/// and it sits above every count the recording and the pin's own dispatch
/// produce for one prim. A post past it is refused before the copy and
/// reported under `script.object-post-detect`.
pub const POST_DETECT_RECORDS: usize = 64;

/// The cap on the texts one detect record carries (Q272), as Ferroan's own
/// bounds: the key, owner and group at [`POST_KEY_BYTES`] — UUID text on
/// every path that fills them (`ConvertDetectParams` stores `Key.ToString()`,
/// `Owner.ToString()` and `Group.ToString()`, `PhloxEngine.cs` 2486-2490) —
/// and the name at [`POST_NAME_BYTES`], the pin's chat name field the agent
/// name and the prim name already ride under. A longer field refuses the
/// whole post before the copy, under `script.object-post-detect`.
pub const POST_DETECT_KEY_BYTES: usize = POST_KEY_BYTES;
pub const POST_DETECT_NAME_BYTES: usize = POST_NAME_BYTES;

/// The two values one posted `dataserver` event carries: the query key and
/// the answer's text, as the region's notecard fan-out posts them to every
/// script of the prim once a fetch answer lands (`PostDataserverToPrim`,
/// `PhloxEngine.cs` 2137-2163 at Pin10): the key the reader's call drew, and
/// the answer's text — the line, the count, the segment or the EOF marker
/// the notecard readers answer (`LSLSystemAPI.cs` 498-527, 5775-5845).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataserverPost {
    /// Whether the answer belongs to another script of the prim. The pin
    /// marks the post once, as it posts it: `answersOtherScript:
    /// item.ItemID != asker` (`PhloxEngine.cs` 2160), and the asker's own
    /// copy never carries the mark. The mark is what the scheduler's
    /// pre-check acts on — a marked event drops once the queue holds
    /// [`OTHER_ANSWER_LIMIT`] (`PhloxExecutionScheduler.cs` 1787, 1822) —
    /// and [`SessionPost::posted`] turns it into [`Posted::OtherAnswer`].
    pub other_script: bool,
    /// The query key, 16 bytes: the key the asking reader's call drew.
    pub key: [u8; 16],
    /// The answer's text, at most [`POST_DATASERVER_BYTES`] bytes.
    pub data: Vec<u8>,
}

/// The cap on a posted `dataserver` event's answer text. Ferroan's own
/// bound, not the pin's: the fan-out posts the text whole
/// (`PhloxEngine.cs` 2155-2163), and the text's own bound is the notecard
/// the answer came from — a line answer cut to the region's
/// `NotecardLineReadCharsMax` (65,535 at the most,
/// `crates/ferroan-scene/src/notecard.rs`), a count, an EOF marker.
/// 1 MiB is above sixteen times the largest line answer, so every line,
/// count and EOF answer rides through, and only a segment of a card whose
/// single line runs past the bound is refused where the pin would carry it
/// whole; the refusal reports `script.dataserver-post-bytes` before the
/// copy.
pub const POST_DATASERVER_BYTES: usize = 1024 * 1024;

/// The four values one posted `link_message` event carries: the sender's link
/// number, `num`, `str` and `id`, in the order the pin's call builds them
/// (`LSLSystemAPI.cs` 3081-3082 at Pin10 `7dbaf74dd6` — `m_host.LinkNum`,
/// `num`, `str ?? string.Empty`, `id ?? UUID.Zero.ToString()`) and the order
/// the handler's own parameters are in (`SupportedEventList.cs` 181-186:
/// `{Integer, Integer, String, Key}`, the engine's declaration the same,
/// `builtins.txt` 1640 at SLua `a02d459a`). The event's detect array is the
/// empty one the call builds (`new DetectParams[0]`, 3083): a `PostedEvent`
/// posted without records carries `DetectVars::empty`
/// (`PhloxEngine.ConvertDetectParams`, 2477-2479), so the payload carries no
/// array of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkMessagePost {
    /// The sender prim's link number, the pin's `m_host.LinkNum` — not the
    /// link number the call targeted. Phlox sends it as it is; YEngine sends
    /// 0 for a single-prim object (`LSL_Api.cs` 5815-5817), a divergence the
    /// pin's Phlox reference does not have and this row does not reproduce.
    pub sender_link: i32,
    /// The call's `num`.
    pub num: i32,
    /// The call's `str`, empty when the pin's caller passed none. At most
    /// [`POST_LINK_TEXT_BYTES`] bytes. Shared, not owned: the frame's fan-out
    /// offers one message to every LSL item of the targeted prim, and a `Vec`
    /// here would copy the whole text once per item. The cap is enforced in
    /// front of that fan-out — `TerrainFrame::post_link_message` refuses an
    /// oversized `str` before it walks the prim's items, so one post reads as
    /// one refusal — and again inside `ScriptThread::post_link_message`, on
    /// every post that reaches the thread from elsewhere. Cloning this field
    /// is a reference count, so the walk's cost stays in the items and the
    /// bound fixes what one fan-out can hold.
    pub text: Arc<[u8]>,
    /// The call's `id`, the zero key when the pin's caller passed none.
    pub key: [u8; 16],
}

/// The cap on a posted `link_message` event's `str` bytes. Ferroan's own
/// bound, not the pin's: `llMessageLinked` builds its `EventParams` from the
/// caller's string and bounds no text (`LSLSystemAPI.cs` 3076-3089), so the
/// only ceiling the pin has is the engine's script memory limit. 1,048,576 is
/// the script-chunk buffer bound (`script.chunk-bytes`, `executor.rs`'s
/// `CHUNK_BYTES`), the number the other script-supplied-text bounds reuse
/// (`script.json-bytes`, `script.scene-list-bytes`), and it is the bound a
/// string built at runtime already answers to on every other boundary. A post
/// past it is refused before the command queues and reported under
/// `script.link-message-bytes`. The key is fixed at 16 bytes and needs no cap.
pub const POST_LINK_TEXT_BYTES: usize = 1_048_576;

/// One event posted to a held session's queue: a fired timer's `TIMER`, a
/// listen event with its four arguments, a `remote_data` event with the
/// module's five (Q443), a touch or collision event with its detect records
/// (Q272), a `dataserver` event with the query key and the answer's text
/// (Q375), a `changed` event with a part's mask, a `control` event with the
/// agent's key and flags (Q432d), a `link_message` event with the pin's four
/// (Q243), an `email` event with the mail's five (Q273a), or an `object_rez`
/// event with the rezzed root's key (Q450c).
#[derive(Clone, Debug, PartialEq)]
pub enum SessionPost {
    /// The `timer` a fired timer wake posts (`PhloxExecutionScheduler.cs`
    /// 1591-1596), with no arguments.
    Timer,
    /// A listen event, with the arguments its `listen()` handler reads.
    Listen(ListenPost),
    /// A `remote_data` event, with the values its `remote_data()` handler
    /// reads (Q443): the module's pump posts the drained requests and answers,
    /// and the open's own body posts the opened channel.
    RemoteData(RemoteDataPost),
    /// A touch or collision event, with the detect records it rides
    /// (Q272): the grab path's posts, the collision triggers' posts and the
    /// `touch()` repeat a fired touch wake posts.
    Object(ObjectPost),
    /// A `dataserver` event, with the values its `dataserver()` handler
    /// reads (Q375): the region's notecard fan-out posts the fetch answer to
    /// every script of the prim, the asker's copy ordinary and the others'
    /// marked, as the pin's `PostDataserverToPrim` posts them
    /// (`PhloxEngine.cs` 2137-2163).
    Dataserver(DataserverPost),
    /// A `link_message` event, with the four values its `link_message()`
    /// handler reads and the empty detect array the pin's call builds (Q243):
    /// the region posts one to every script of the targeted prim, as
    /// `PostObjectEvent` posts one to the prim's lane and `DrainPrimLane` to
    /// every LSL item in it (`PhloxEngine.cs` 1968-2059).
    LinkMessage(LinkMessagePost),
    /// A `changed` event, with the part's changed mask (Q507's channel): the
    /// pin fires `TriggerScriptChangedEvent(Changed.X)` from a part's setters
    /// (`SceneObjectPart.cs` 1273 for the scale, the flag word `Changed`
    /// carries), and the frame posts the mask to every LSL script of the
    /// part, as the pin's `DrainPrimLane` posts to every `LSLText` item. A
    /// script whose state has no `changed()` drops it at delivery, as the
    /// pin's `FindEventHandler` does.
    Changed(i32),
    /// A `control` event, with the agent's key and the two flag words
    /// (Q475's channel): the pin posts the viewer's control input to the
    /// scripts holding the controls permission (`SendControlsToScripts`,
    /// `ScenePresence.cs` 6679-6740).
    Control(ControlPost),
    /// An `email` event, with the five values its `email()` handler reads
    /// (Q273a): the mail one `GetNextEmail` took off the prim's queue, posted
    /// to every script of that prim (`LSLSystemAPI.cs` 15461-15470). The
    /// detect array is the empty one the pin passes
    /// (`new DetectParams[0]`, 15470), which [`PostedEvent::new`] carries.
    Email(crate::service::ServiceMail),
    /// An `object_rez` event, with the rezzed object's root key its
    /// `object_rez(key id)` handler reads (Q450c): the pin's `PostObjectRez`
    /// posts one per rezzed group to the calling prim
    /// (`LSLSystemAPI.cs` 6418-6423 at Pin10 `7dbaf74dd6`, the post at 6420),
    /// and the engine's lane walks that prim's task inventory so every script
    /// of it takes the same event (`PhloxEngine.DrainPrimLane`, 2036-2044). The
    /// key is the 16 bytes the engine interns as a key, in the order
    /// [`ControlPost`] states for the agent's key and a frame-side producer
    /// takes from `Uuid::as_bytes()`; the detect array is the empty one the call builds
    /// (`new DetectParams[0]`, 6420), which [`PostedEvent::new`] carries.
    ObjectRez([u8; 16]),
}

impl SessionPost {
    /// The admission kind Phlox queues this event under: `timer` is an
    /// overflow kind, a listen event, a `remote_data` event, an object event,
    /// the asker's own `dataserver` copy, a `changed` event, a `control` event,
    /// a `link_message`, an `email` and an `object_rez` event ordinary ones —
    /// the pin keeps past the depth limit only `ON_REZ`, `STATE_ENTRY`,
    /// `STATE_EXIT` and `TIMER` (`OverflowsQueueLimit`,
    /// `PhloxExecutionScheduler.cs` 1995-1997, whose four names carry no
    /// `OBJECT_REZ`) — and a `dataserver` copy marked as another script's
    /// answer the other-answer kind the half-depth pre-check drops
    /// (`PhloxExecutionScheduler.cs` 1787, 1822).
    fn posted(&self) -> Posted {
        match self {
            Self::Timer => Posted::Timer,
            Self::Listen(_)
            | Self::RemoteData(_)
            | Self::Object(_)
            | Self::Changed(_)
            | Self::Control(_)
            | Self::LinkMessage(_)
            | Self::Email(_)
            | Self::ObjectRez(_) => Posted::Ordinary,
            Self::Dataserver(post) => {
                if post.other_script {
                    Posted::OtherAnswer
                } else {
                    Posted::Ordinary
                }
            }
        }
    }
}

/// The payload beside a [`PostedQueue`] kind, in the queue's parallel deque.
/// A timer's slot holds none.
#[derive(Clone, Debug, PartialEq)]
enum PostPayload {
    /// A listen event's four arguments.
    Listen(ListenPost),
    /// A `remote_data` event's five values (Q443).
    Remote(RemoteDataPost),
    /// A touch or collision event with its detect records (Q272).
    Object(ObjectPost),
    /// A `dataserver` event's two values (Q375).
    Dataserver(DataserverPost),
    /// A `link_message` event's four values (Q243).
    Link(LinkMessagePost),
    /// A `changed` event's mask (Q507).
    Changed(i32),
    /// A `control` event's key and flags (Q475).
    Control(ControlPost),
    /// An `email` event's five values (Q273a).
    Email(crate::service::ServiceMail),
    /// An `object_rez` event's rezzed root key (Q450c).
    ObjectRez([u8; 16]),
}

/// The front of a [`PostedQueue`], by reference: what one drive is handed to
/// deliver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PostRef<'a> {
    /// A fired timer's `TIMER`, with no arguments.
    Timer,
    /// A listen event, with its four arguments.
    Listen(&'a ListenPost),
    /// A `remote_data` event, with its five values (Q443).
    RemoteData(&'a RemoteDataPost),
    /// A touch or collision event, with its detect records (Q272).
    Object(&'a ObjectPost),
    /// A `dataserver` event, with its two values (Q375).
    Dataserver(&'a DataserverPost),
    /// A `link_message` event, with its four values (Q243).
    LinkMessage(&'a LinkMessagePost),
    /// A `changed` event, with its mask (Q507).
    Changed(&'a i32),
    /// A `control` event, with its key and flags (Q475).
    Control(&'a ControlPost),
    /// An `email` event, with its five values (Q273a).
    Email(&'a crate::service::ServiceMail),
    /// An `object_rez` event, with the rezzed root's key (Q450c).
    ObjectRez(&'a [u8; 16]),
}

/// One held session's posted-event queue: the kinds ride [`EventQueue`], the
/// one owner of the pin's `RuntimeState.EventQueue` admission rules
/// ([`EVENT_QUEUE_DEPTH`], [`EVENT_RETAIN`], the `script.event-queue` and
/// `script.event-retain` readouts), and a posted event's arguments ride a
/// parallel deque kept in lockstep, so every operation moves both or neither:
/// a `Timer` kind's slot holds no payload, a `Listen` kind's holds the
/// listen's arguments, a `RemoteData` kind's holds the event's values, an
/// `Object` kind's holds the event's detect records (Q272), a `Dataserver`
/// kind's holds the query key and the answer's text (Q375), a `Changed`
/// kind's its mask, a `Control` kind's its key and flags (Q432d), an
/// `Email` kind's the mail's five (Q273a) and an `ObjectRez` kind's the
/// rezzed root's key (Q450c).
///
/// This is the queue a fired timer's `TIMER` waits in while its script sleeps
/// and a listen event waits in while its script is busy (P4.6), the queue a
/// `remote_data` event waits in the same way (Q443), the queue a touch or
/// collision event waits in while its script sleeps or runs (Q272), the queue
/// a `dataserver` answer waits in while its script sleeps on the reader's own
/// pause (Q375), the queue a `changed` or `control` event waits in (Q432d),
/// and the queue an `email` event waits in (Q273a). Delivery takes the front,
/// as that queue runs.
#[derive(Debug, Default)]
pub struct PostedQueue {
    kinds: EventQueue,
    payloads: VecDeque<Option<PostPayload>>,
}

impl PostedQueue {
    /// An empty queue.
    pub fn new() -> Self {
        Self {
            kinds: EventQueue::new(),
            payloads: VecDeque::new(),
        }
    }

    /// How many events are waiting.
    pub fn len(&self) -> usize {
        self.payloads.len()
    }

    /// No event is waiting.
    pub fn is_empty(&self) -> bool {
        self.payloads.is_empty()
    }

    /// The front event, without taking it.
    pub fn front(&self) -> Option<PostRef<'_>> {
        match self.payloads.front() {
            Some(None) => Some(PostRef::Timer),
            Some(Some(PostPayload::Listen(listen))) => Some(PostRef::Listen(listen)),
            Some(Some(PostPayload::Remote(remote))) => Some(PostRef::RemoteData(remote)),
            Some(Some(PostPayload::Object(object))) => Some(PostRef::Object(object)),
            Some(Some(PostPayload::Dataserver(ds))) => Some(PostRef::Dataserver(ds)),
            Some(Some(PostPayload::Link(link))) => Some(PostRef::LinkMessage(link)),
            Some(Some(PostPayload::Changed(change))) => Some(PostRef::Changed(change)),
            Some(Some(PostPayload::Control(control))) => Some(PostRef::Control(control)),
            Some(Some(PostPayload::Email(mail))) => Some(PostRef::Email(mail)),
            Some(Some(PostPayload::ObjectRez(root))) => Some(PostRef::ObjectRez(root)),
            None => None,
        }
    }

    /// The front event itself, without taking it: the kind the admission rules
    /// acted on and the detect array it carries (Q243).
    ///
    /// P4.19e's recording names the empty detect array as one of its
    /// observations, and a link message's `detect … 0` line is read back here:
    /// every session post is queued as `PostedEvent::new`, which carries
    /// [`crate::detect::DetectVars::empty`], the array `ConvertDetectParams`
    /// answers for the `new DetectParams[0]` the pin's `llMessageLinked`
    /// builds (`PhloxEngine.cs` 2477-2479, `LSLSystemAPI.cs` 3083). Ferroan's
    /// array is not optional, so the recording's other case — a post that
    /// carried no array at all, which the tool writes `null` — cannot arise on
    /// this side; an empty one is the whole of what a link message carries.
    pub fn front_event(&self) -> Option<&PostedEvent> {
        self.kinds.items.front()
    }

    /// Queue `event`. False when the admission rules drop it, which
    /// [`EventQueue::push`] reports through its own limit id.
    pub fn push(&mut self, event: SessionPost) -> bool {
        if !self.kinds.push(PostedEvent::new(event.posted())) {
            return false;
        }
        let payload = match event {
            SessionPost::Timer => None,
            SessionPost::Listen(listen) => Some(PostPayload::Listen(listen)),
            SessionPost::RemoteData(remote) => Some(PostPayload::Remote(remote)),
            SessionPost::Object(object) => Some(PostPayload::Object(object)),
            SessionPost::Dataserver(ds) => Some(PostPayload::Dataserver(ds)),
            SessionPost::LinkMessage(link) => Some(PostPayload::Link(link)),
            SessionPost::Changed(change) => Some(PostPayload::Changed(change)),
            SessionPost::Control(control) => Some(PostPayload::Control(control)),
            SessionPost::Email(mail) => Some(PostPayload::Email(mail)),
            SessionPost::ObjectRez(root) => Some(PostPayload::ObjectRez(root)),
        };
        self.payloads.push_back(payload);
        true
    }

    /// Take the oldest event, with its arguments. The kind and the payload
    /// move together, so one pop takes both.
    pub fn pop(&mut self) -> Option<SessionPost> {
        self.kinds.pop()?;
        match self.payloads.pop_front()? {
            None => Some(SessionPost::Timer),
            Some(PostPayload::Listen(listen)) => Some(SessionPost::Listen(listen)),
            Some(PostPayload::Remote(remote)) => Some(SessionPost::RemoteData(remote)),
            Some(PostPayload::Object(object)) => Some(SessionPost::Object(object)),
            Some(PostPayload::Dataserver(ds)) => Some(SessionPost::Dataserver(ds)),
            Some(PostPayload::Link(link)) => Some(SessionPost::LinkMessage(link)),
            Some(PostPayload::Changed(change)) => Some(SessionPost::Changed(change)),
            Some(PostPayload::Control(control)) => Some(SessionPost::Control(control)),
            Some(PostPayload::Email(mail)) => Some(SessionPost::Email(mail)),
            Some(PostPayload::ObjectRez(root)) => Some(SessionPost::ObjectRez(root)),
        }
    }

    /// True when a `touch()` event waits in the queue (Q272): what the pin's
    /// `ResetTouchInterval` checks before it arms the next repeat, so a busy
    /// script gets the next repeat when it takes the waiting one and not as
    /// a backlog (`PhloxExecutionScheduler.cs` 1671-1684, the
    /// `IsEventQueued(TOUCH)` guard at 1675). A grab update the
    /// scheduler did not fold waits as this same event kind.
    pub fn queued_touch(&self) -> bool {
        self.payloads
            .iter()
            .any(|payload| matches!(payload, Some(PostPayload::Object(object)) if object.event == ObjectEvent::Touch))
    }

    /// Whether a `control` event already waits (Q475): the pin does not queue
    /// a control whose change word is zero — the viewer repeating held keys,
    /// nothing new — while a control waits (`IsNullChangeControl` +
    /// `ControlQueued`, `PhloxExecutionScheduler.cs` 1860-1865 and
    /// 2000-2008, Halcyon's client-spam rule).
    pub fn has_control(&self) -> bool {
        self.payloads
            .iter()
            .any(|payload| matches!(payload, Some(PostPayload::Control(_))))
    }

    /// Remove the oldest queued timer event, if one waits (pin9
    /// `RemovePendingTimerEvent`). False when no timer waits.
    pub fn remove_timer(&mut self) -> bool {
        match self.kinds.remove_timer() {
            Some(at) => {
                self.payloads.remove(at);
                true
            }
            None => false,
        }
    }

    /// The waiting kinds' names, front first, for the recorded queue phrase:
    /// `TIMER` for a fired timer's event, `LISTEN` for a listen event,
    /// `REMOTE_DATA` for a remote-data event (Q443), the event's own name for a
    /// touch or collision event (Q272), `DATASERVER` for a dataserver event
    /// (Q375, the pin's enum member at 32 in `SupportedEventList.cs`'s
    /// `DATASERVER`), `CHANGED` for a changed event, `CONTROL` for a control
    /// event (Q432d), `LINK_MESSAGE` for a link message (Q243), `EMAIL` for
    /// an email event (Q273a) and `OBJECT_REZ` for an `object_rez` event
    /// (Q450c, the pin's own enum member `SupportedEventList.Events.OBJECT_REZ`
    /// at 47, whose value is 24), as the harness's `QueueText` spells the event
    /// types.
    pub fn kind_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.payloads.iter().map(|payload| match payload {
            None => "TIMER",
            Some(PostPayload::Listen(_)) => "LISTEN",
            Some(PostPayload::Remote(_)) => "REMOTE_DATA",
            Some(PostPayload::Object(object)) => object.event.name(),
            Some(PostPayload::Dataserver(_)) => "DATASERVER",
            Some(PostPayload::Link(_)) => "LINK_MESSAGE",
            Some(PostPayload::Changed(_)) => "CHANGED",
            Some(PostPayload::Control(_)) => "CONTROL",
            Some(PostPayload::Email(_)) => "EMAIL",
            Some(PostPayload::ObjectRez(_)) => "OBJECT_REZ",
        })
    }
}

/// One event of a restored `<Queue>` element (P4.13b, Q248): what the pin's
/// `processXstate` Queue case appends to the item's event queue — one
/// `EventParams` per `<event>` element (`XMRInstCtor.cs` 1045-1048 at Pin10
/// 7dbaf74dd6d4c520d31875b7e37a31fade29323a), the event's name, its typed
/// parameters and its detect records, each in the document's order.
///
/// The name rides as the document writes it: the reader never maps it to an
/// event code (`m_eventCodeMap` is the run loop's lookup, not the reader's),
/// and an event the state has no handler for is queued the same as one it
/// has — the filter is the delivery's, and the recording's `timer` is the
/// case that tells a reader that filtered the queue apart
/// (`tools/script-oracle/Sets/RestoredQueue.cs` 73-83). A delivery row maps
/// the name through the engine's own event table when it runs the queue;
/// nothing here does yet.
#[derive(Clone, Debug, PartialEq)]
pub struct RestoredEvent {
    /// The `event` attribute, verbatim (`XMRInstCtor.cs` 966): a missing one
    /// is the null dereference the reader's bare catch turns into the whole
    /// document's `Xstate fail decode` (1087-1090), so a [`RestoredEvent`]
    /// always carries the attribute's text.
    pub name: String,
    /// The `<Params>` items, in the document's order (972-978): each read by
    /// the same `ReadXTypedValue` walk the `<Variables>` entries take
    /// (1188-1229), including the null a type outside the allow-list answers
    /// — the pin adds that null to the parameter list like any other answer.
    pub params: Vec<RestoredParam>,
    /// The `<Detected>` records, in the document's order (979-1043). An
    /// empty `<Detected/>` element and no `<Detected>` element at all both
    /// leave this empty: the row's "an empty detect array stays empty", and
    /// the recording's two zero-detect events are those two shapes.
    pub detect: Vec<RestoredDetectRecord>,
}

/// One `<Params>` item of a restored queue event (P4.13b, Q248): the value
/// `ReadXTypedValue` answered and the `type` attribute the answer came from.
///
/// The pin's queue holds the parsed object alone; the attribute text rides
/// here because the P4.19j recording's `qparam` lines carry it — the tool
/// reads the type back off the instance's queue and asserts it against the
/// document's attribute (`RestoredQueue.cs`'s `qparam` writer) — so the plan
/// stage of the match compares the pair without re-reading the document.
#[derive(Clone, Debug, PartialEq)]
pub struct RestoredParam {
    /// The item's `type` attribute, as written (`XMRInstCtor.cs` 1189-1195):
    /// a missing one is the null dereference that fails the whole document.
    pub type_attr: String,
    /// The value the walk answered: the six `LSL_Types` members, the
    /// `OpenMetaverse.UUID` parse, the boxed CLR primitives and the null an
    /// unallow-listed type answers, in [`ParamValue`]'s vocabulary — the same
    /// value space the internal-format reader's `ExtractXMLObjectValue`
    /// fills (`state_doc.rs`), which the pin's two readers share
    /// (`XMRInstCtor.cs` 1188-1229 and 1332-1364).
    pub value: ParamValue,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{DetectRecord, DetectVars};
    use crate::lane::LaneArg;
    use crate::thread::{RegionNote, RegionSink, ScriptThread};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn the_queue_matches_the_pin_extract() {
        let text = include_str!("../../../fixtures/script-events/queue.txt");
        let digest = include_str!("../../../fixtures/script-events/queue.sha256");
        assert_eq!(sha256(text.as_bytes()), digest.trim());
        let parsed = parse(text);
        assert_eq!(parsed.depth, EVENT_QUEUE_DEPTH);
        assert_eq!(parsed.other, OTHER_ANSWER_LIMIT);
        assert_eq!(
            parsed.overflow,
            vec!["ON_REZ", "STATE_ENTRY", "STATE_EXIT", "TIMER"]
        );
        assert!(text.contains("EventQueue.Count < MAX_EVENT_QUEUE_SIZE || AllowOverflow"));
        assert!(text.contains("queueDepth >= MAX_EVENT_QUEUE_DEPTH && !OverflowsQueueLimit"));

        // Source-derived from those two pin conditions, not from a second model.
        let mut queue = EventQueue::new();
        for _ in 0..parsed.depth {
            assert!(queue.push(PostedEvent::new(Posted::Ordinary)));
        }
        assert!(!queue.push(PostedEvent::new(Posted::Ordinary)));
        for event in [
            Posted::OnRez,
            Posted::StateEntry,
            Posted::StateExit,
            Posted::Timer,
        ] {
            assert!(queue.push(PostedEvent::new(event)));
        }
        assert!(!queue.push(PostedEvent::new(Posted::Ordinary)));
        assert_eq!(queue.len(), parsed.depth + 4);

        let mut other = EventQueue::new();
        for _ in 0..parsed.other {
            assert!(other.push(PostedEvent::new(Posted::OtherAnswer)));
        }
        assert!(!other.push(PostedEvent::new(Posted::OtherAnswer)));
        assert_eq!(other.len(), parsed.other);
    }

    #[test]
    fn a_take_admits_the_next_ordinary_event() {
        let mut queue = EventQueue::new();
        for _ in 0..EVENT_QUEUE_DEPTH {
            assert!(queue.push(PostedEvent::new(Posted::Ordinary)));
        }
        assert!(!queue.push(PostedEvent::new(Posted::Ordinary)));
        assert_eq!(queue.pop(), Some(PostedEvent::new(Posted::Ordinary)));
        assert!(queue.push(PostedEvent::new(Posted::Ordinary)));
        assert_eq!(queue.len(), EVENT_QUEUE_DEPTH);
    }

    #[test]
    fn exceptional_posts_stop_at_the_retention_cap() {
        let mut queue = EventQueue::new();
        for _ in 0..EVENT_QUEUE_DEPTH {
            assert!(queue.push(PostedEvent::new(Posted::Ordinary)));
        }
        assert!(queue.push(PostedEvent::new(Posted::Timer)));
        while queue.len() < EVENT_RETAIN {
            assert!(queue.push(PostedEvent::new(Posted::OnRez)));
        }
        assert_eq!(queue.len(), EVENT_RETAIN);
        assert!(!queue.push(PostedEvent::new(Posted::Timer)));
        assert!(!queue.push(PostedEvent::new(Posted::StateEntry)));
        assert!(queue.pop().is_some());
        assert!(queue.push(PostedEvent::new(Posted::Timer)));
    }

    /// P4.5 (Q239): the detect array rides the queued event, as
    /// `PostedEvent.DetectVars` does in Phlox, and comes out with the event
    /// it was posted with, in arrival order: each event keeps its own array,
    /// and an event posted without one carries the empty array.
    #[test]
    fn the_queue_carries_each_events_detect_array() {
        let record = |link: i32| DetectRecord {
            link_number: link,
            ..DetectRecord::default()
        };
        let mut queue = EventQueue::new();
        assert!(queue.push(PostedEvent::with_detect(
            Posted::Ordinary,
            DetectVars::one(record(7)),
        )));
        assert!(queue.push(PostedEvent::with_detect(
            Posted::Ordinary,
            DetectVars::one(record(9)),
        )));
        assert!(queue.push(PostedEvent::new(Posted::Ordinary)));

        let first = queue.pop().expect("the first event is queued");
        assert_eq!(first.kind(), Posted::Ordinary);
        assert_eq!(first.detect().get(0).map(|r| r.link_number), Some(7));
        let second = queue.pop().expect("the second event is queued");
        assert_eq!(second.kind(), Posted::Ordinary);
        assert_eq!(second.detect().get(0).map(|r| r.link_number), Some(9));
        let third = queue.pop().expect("the third event is queued");
        assert!(third.detect().is_empty());
        assert!(queue.pop().is_none());
    }

    /// P4.2's flood against the Phlox recording (P4.19, `tools/script-oracle`).
    /// A real Phlox engine took 70 posts while its script slept in
    /// `state_entry`: touch_start mixed with timer and on_rez. Each post is
    /// replayed here in the same order; each must be kept or dropped as Phlox
    /// did, and the queue left behind must be the one Phlox left.
    #[test]
    fn the_flood_matches_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/flood.txt");
        // The digest is this set's own (`flood.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here.
        let digest = include_str!("../../../fixtures/script-oracle/flood.sha256");
        let script = include_str!("../../../fixtures/script-oracle/flood.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());
        let kind = |name: &str| match name {
            "TOUCH_START" => Posted::Ordinary,
            "TIMER" => Posted::Timer,
            "ON_REZ" => Posted::OnRez,
            other => panic!("the flood posts no {other}"),
        };
        let mut queue = EventQueue::new();
        let mut posts = Vec::new();
        let mut kept = Vec::new();
        let mut counts = (None, None, None);
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin" | "engine", _] => {}
                ["script", hash] => assert_eq!(*hash, sha256(script.as_bytes())),
                ["busy", state] => assert_eq!(*state, "Sleeping"),
                ["post", index, name, outcome] => {
                    let index: usize = index.parse().unwrap();
                    assert_eq!(index, posts.len() + 1);
                    let accepted = queue.push(PostedEvent::new(kind(name)));
                    assert_eq!(
                        accepted,
                        *outcome == "queued",
                        "post {index} {name}: Phlox {outcome}"
                    );
                    posts.push(kind(name));
                }
                ["posted", n] => counts.0 = Some(n.parse::<usize>().unwrap()),
                ["dropped", n] => counts.1 = Some(n.parse::<usize>().unwrap()),
                ["queued", n] => counts.2 = Some(n.parse::<usize>().unwrap()),
                ["queue", index, name] => {
                    let index: usize = index.parse().unwrap();
                    assert_eq!(posts[index - 1], kind(name));
                    kept.push(kind(name));
                }
                _ => panic!("unknown line in flood.txt: {line}"),
            }
        }
        assert_eq!(posts.len(), 70);
        assert_eq!(counts.0, Some(posts.len()));
        assert_eq!(counts.2, Some(kept.len()));
        assert_eq!(counts.1, Some(posts.len() - kept.len()));
        assert!(kept.len() > EVENT_QUEUE_DEPTH, "the flood passes the depth");
        let mut left = Vec::new();
        while let Some(event) = queue.pop() {
            left.push(event.kind());
        }
        assert_eq!(left, kept);
    }

    /// Replays one section's queued posts into the Rust event queue. Every `queue`
    /// line is a post the recording says Phlox queued and the Rust queue must accept,
    /// in that order; the `queued` count must be the number of those posts; and the
    /// queue the Rust path is left with must hold the same posts. This is the one
    /// class of observation this recording makes that `tests/reset_run.rs` does not
    /// re-derive: the admission itself, at the queue's own bound, rather than the
    /// scheduler's behavior on the posts.
    fn replay_queued_posts(section: &str, lines: &[String]) {
        let mut queue = EventQueue::new();
        let mut posts = 0;
        let mut recorded_count = None;
        for line in lines {
            if let Some(rest) = line.strip_prefix("queued ") {
                recorded_count = Some(rest.parse::<usize>().expect("a count"));
            } else if let Some(rest) = line
                .strip_prefix("queue ")
                .filter(|rest| !rest.starts_with("after "))
            {
                let (number, kind) = rest.split_once(' ').expect("a number and a kind");
                assert_eq!(number.parse::<usize>().expect("a number"), posts + 1);
                assert_eq!(kind, "TOUCH_START");
                assert!(
                    queue.push(PostedEvent::new(Posted::Ordinary)),
                    "{section}: Phlox queued touch {}, the Rust queue refused it",
                    posts + 1
                );
                posts += 1;
            }
        }
        assert_eq!(
            recorded_count,
            Some(posts),
            "{section}: the run counted {posts} queued posts, its line says {recorded_count:?}"
        );
        let mut left = Vec::new();
        while let Some(event) = queue.pop() {
            left.push(event.kind());
        }
        assert_eq!(
            left,
            vec![Posted::Ordinary; posts],
            "{section}: the Rust queue left a different queue"
        );
    }

    /// P4.19g's reset and state change recording (`tools/script-oracle`,
    /// P4.19g): the fixture's integrity and the one class of observation this
    /// file makes from it — `EventQueue`'s admission of the posts that queued
    /// behind a sleep, at the queue's own bound.
    ///
    /// The behaviors the recording holds — the clear that drops the waiting
    /// touches, `state_exit` before `state_entry`, the says, the listens gone,
    /// the timer carried into the state that has `timer()` and dropped from the
    /// one that has none, the global that does not survive a reset, and the
    /// throttle's 5 s sleep — are Q245 (P4.11)'s, and its pass rule is
    /// `tests/reset_run.rs`: that run drives the same scripts on the bound
    /// engine under the same stimuli and clock steps and compares every recorded
    /// line with the live state and the notes the drives handed over. This test
    /// keeps the fixture checks (the digest, the four script hashes, the section
    /// names) and the admission replay, which `reset_run.rs` does not re-derive.
    #[test]
    fn the_reset_recording_fixture_and_admission() {
        let text = include_str!("../../../fixtures/script-oracle/reset.txt");
        // The digest is this set's own (`reset.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here.
        let digest = include_str!("../../../fixtures/script-oracle/reset.sha256");
        let lsl = include_str!("../../../fixtures/script-oracle/reset.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());

        // The recording: pin and engine lines, the four script hashes, then the
        // sections. Every line inside a section is kept, tagged with its section,
        // for the coverage check at the end.
        let mut engine = String::new();
        let mut scripts: Vec<(String, String)> = Vec::new();
        let mut sections: Vec<String> = Vec::new();
        let mut recorded: Vec<String> = Vec::new();
        let mut section = String::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("script ") {
                let (name, sha) = rest.split_once(' ').expect("script line has a hash");
                scripts.push((name.to_owned(), sha.to_owned()));
            } else if let Some(name) = line.strip_prefix("section ") {
                sections.push(name.to_owned());
                section = name.to_owned();
            } else if let Some(rest) = line.strip_prefix("engine ") {
                engine = rest.to_owned();
            } else if !section.is_empty() {
                recorded.push(format!("{section}|{line}"));
            }
        }
        assert_eq!(engine, "InWorldz.Phlox");
        assert_eq!(
            sections.iter().map(String::as_str).collect::<Vec<_>>(),
            ["state-change", "timer", "globals-reset", "reset-storm"]
        );

        // The four scripts behind the reset.lsl markers are the four the recording hashes.
        let mut parts: Vec<(String, String)> = Vec::new();
        let mut name = String::new();
        let mut body = String::new();
        for line in lsl.lines() {
            if let Some(rest) = line.strip_prefix("// == ") {
                if !name.is_empty() {
                    parts.push((std::mem::take(&mut name), std::mem::take(&mut body)));
                }
                name = rest
                    .strip_suffix(" ==")
                    .expect("a marker ends with the name")
                    .to_owned();
                continue;
            }
            if !name.is_empty() {
                body.push_str(line);
                body.push('\n');
            }
        }
        parts.push((name, body));
        assert_eq!(parts.len(), scripts.len());
        for ((lsl_name, lsl_body), (name, sha)) in parts.iter().zip(&scripts) {
            assert_eq!(lsl_name, name);
            assert_eq!(sha256(lsl_body.as_bytes()), *sha, "script {name}");
        }

        // What the Rust execution path produces: the admission of the posts that
        // queued behind a sleep. In the state change three touches queue behind the
        // 30 s sleep; in the reset two touches queue behind the 1 s sleep. The Rust
        // queue takes the same posts, in the same order, and is left with them.
        let section_lines = |name: &str| -> Vec<String> {
            recorded
                .iter()
                .filter(|line| line.starts_with(&format!("{name}|")))
                .map(|line| line[name.len() + 1..].to_owned())
                .collect()
        };
        replay_queued_posts("state-change", &section_lines("state-change"));
        replay_queued_posts("globals-reset", &section_lines("globals-reset"));
    }

    /// P4.21's service-call lane against the Phlox recording (`tools/script-oracle`,
    /// P4.19n). The scripts the recording names are the ones in `service.lsl`, byte
    /// for byte, and the recording's mode is the code default `auto`. The Rust lane
    /// runs each section here and its observations are compared against the recorded
    /// lines: the parked call and its lane state, the single delivery when the worker
    /// and the deadline both finish, the `FailureValue` when the deadline wins and the
    /// dropped late answer, and the async lane's cap of 6 in flight.
    ///
    /// One recorded line is **not** matched, and stays pending: `parked|call
    /// iwGetAgentData`. The pin's parked call is `iwGetAgentData`, which the engine
    /// cannot compile — `builtins.txt` does not declare it, so the compiler refuses the
    /// source (the S1.2 compiler patch that would declare it is future work). The
    /// stand-in is `llReadKeyValue`, which the pin defers on the same service lane
    /// (`SyscallShim.cs`) and which `builtins.txt` does declare; the stand-in scripts
    /// are the recorded ones with that one call swapped, and the async scripts run
    /// verbatim. The line records the pin's function name, which the stand-in does not
    /// reproduce, so it is classified pending with that reason rather than claimed.
    ///
    /// The coverage check fails when a recorded line is neither matched by the Rust
    /// path nor pending, or when a pending line is no longer recorded, so nothing
    /// unclassified is left and a changed recording cannot slip through unreviewed.
    #[test]
    fn the_service_call_lane_matches_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/service.txt");
        // The digest is this set's own (`service.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here; the
        // directory walk in tests/script_oracle_digests.rs covers the file's
        // existence and this assertion its content.
        let digest = include_str!("../../../fixtures/script-oracle/service.sha256");
        let lsl = include_str!("../../../fixtures/script-oracle/service.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());

        // The recording: pin, engine, mode, threads, timeout lines, the script hashes, then
        // the sections. Every line inside a section is kept, tagged with its section, for
        // the coverage check at the end.
        let mut engine = String::new();
        let mut mode = String::new();
        let mut threads = String::new();
        let mut timeout = String::new();
        let mut scripts: Vec<(String, String)> = Vec::new();
        let mut sections: Vec<String> = Vec::new();
        let mut recorded: Vec<String> = Vec::new();
        let mut section = String::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("script ") {
                let (name, sha) = rest.split_once(' ').expect("script line has a hash");
                scripts.push((name.to_owned(), sha.to_owned()));
            } else if let Some(name) = line.strip_prefix("section ") {
                sections.push(name.to_owned());
                section = name.to_owned();
            } else if let Some(rest) = line.strip_prefix("engine ") {
                engine = rest.to_owned();
            } else if let Some(rest) = line.strip_prefix("mode ") {
                mode = rest.to_owned();
            } else if let Some(rest) = line.strip_prefix("threads ") {
                threads = rest.to_owned();
            } else if let Some(rest) = line.strip_prefix("timeout ") {
                timeout = rest.to_owned();
            } else if !section.is_empty() {
                recorded.push(format!("{section}|{line}"));
            }
        }
        assert_eq!(engine, "InWorldz.Phlox");
        assert_eq!(mode, "auto", "the row's mode is the code default auto");
        // The lane's code defaults as the engine reported them at Pin10: PhloxExecutionScheduler's
        // ServiceCallThreads 4 and ServiceCallTimeoutMs 35000. A pin that moved either default
        // regenerates the recording with a different line, and this fails.
        assert_eq!(threads, "4", "the recording's ServiceCallThreads default");
        assert_eq!(
            timeout, "35000",
            "the recording's ServiceCallTimeoutMs default"
        );
        assert_eq!(
            sections.iter().map(String::as_str).collect::<Vec<_>>(),
            ["parked", "worker-first", "deadline-first", "async-cap"]
        );

        // The scripts behind the service.lsl markers are the ones the recording hashes.
        let mut parts: Vec<(String, String)> = Vec::new();
        let mut name = String::new();
        let mut body = String::new();
        for line in lsl.lines() {
            if let Some(rest) = line.strip_prefix("// == ") {
                if !name.is_empty() {
                    parts.push((std::mem::take(&mut name), std::mem::take(&mut body)));
                }
                name = rest
                    .strip_suffix(" ==")
                    .expect("a marker ends with the name")
                    .to_owned();
                continue;
            }
            if !name.is_empty() {
                body.push_str(line);
                body.push('\n');
            }
        }
        parts.push((name, body));
        assert_eq!(parts.len(), scripts.len());
        for ((lsl_name, lsl_body), (name, sha)) in parts.iter().zip(&scripts) {
            assert_eq!(lsl_name, name);
            assert_eq!(sha256(lsl_body.as_bytes()), *sha, "script {name}");
        }

        // The section lines, by section, for the replays to match against.
        let section_lines = |name: &str| -> Vec<String> {
            recorded
                .iter()
                .filter(|line| line.starts_with(&format!("{name}|")))
                .map(|line| line[name.len() + 1..].to_owned())
                .collect()
        };

        // What the Rust lane produces, by running each section and comparing the
        // observations against the recorded lines. The async scripts are the recorded
        // ones, byte for byte. The two sections whose recorded call the engine cannot
        // compile take the recorded body and substitute the stand-in's call —
        // `iwGetAgentData` for `llReadKeyValue`, the reason the one pending line stays
        // pending — so what they replay is tied to `service.lsl` the way the async
        // section's is, by the hash check above rather than by a literal written
        // beside it.
        let recorded_body = |name: &str| -> &str {
            parts
                .iter()
                .find(|(part, _)| part == name)
                .map(|(_, body)| body.as_str())
                .unwrap_or_else(|| panic!("the recording carries a {name} body"))
        };
        let mut matched: Vec<String> = Vec::new();
        replay_parked_and_delivery(
            &section_lines("parked"),
            &section_lines("worker-first"),
            recorded_body("parked"),
            &mut matched,
        );
        replay_deadline_first(
            &section_lines("deadline-first"),
            recorded_body("deadline-first"),
            &mut matched,
        );
        let async_scripts: Vec<&str> = parts
            .iter()
            .filter(|(name, _)| name.starts_with("async-"))
            .map(|(_, body)| body.as_str())
            .collect();
        assert_eq!(
            async_scripts.len(),
            8,
            "the recording's eight async scripts"
        );
        replay_async_cap(&section_lines("async-cap"), &async_scripts, &mut matched);

        // What stays pending Q273, by its recorded line: the pin's parked call names
        // `iwGetAgentData`, which the engine cannot compile, so the stand-in's call is
        // `llReadKeyValue` and this line is not reproduced. Every other line is matched.
        let pending: &[&str] = SERVICE_CALL_LANE_PENDING;

        // Coverage: every recorded observation is matched by the Rust lane or pending
        // Q273, once each, and nothing else is claimed.
        let mut want: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in pending {
            *want.entry(*line).or_default() += 1;
        }
        for line in &matched {
            *want.entry(line.as_str()).or_default() += 1;
        }
        let mut got: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in &recorded {
            *got.entry(line.as_str()).or_default() += 1;
        }
        assert_eq!(
            got, want,
            "a recorded observation is neither matched by the Rust lane nor pending Q273, \
             or a pending line is no longer recorded"
        );
        // The matched lines are exactly the recording's, once each: a replay that
        // matched a line twice or invented one fails here.
        assert_eq!(matched.len(), recorded.len() - pending.len());
    }

    /// The recorded line that stays pending Q273: the pin's parked call names
    /// `iwGetAgentData`, which the engine cannot compile (`builtins.txt` does not
    /// declare it, so the compiler refuses the source), so the stand-in's call is
    /// `llReadKeyValue`. The line records the pin's function name, which the
    /// stand-in does not reproduce, so it is classified pending with that reason
    /// rather than claimed. Every other recorded line is matched by the Rust lane.
    const SERVICE_CALL_LANE_PENDING: &[&str] = &["parked|call iwGetAgentData"];

    /// The gate the match test holds the service bodies at, as the oracle
    /// harness's `Gate` does: `run` counts the entries and blocks until
    /// `open`, so the saturated lane state is observed rather than raced.
    struct LaneGate {
        entered: std::sync::atomic::AtomicUsize,
        inside: std::sync::atomic::AtomicUsize,
        open: std::sync::atomic::AtomicBool,
    }

    impl LaneGate {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                entered: std::sync::atomic::AtomicUsize::new(0),
                inside: std::sync::atomic::AtomicUsize::new(0),
                open: std::sync::atomic::AtomicBool::new(false),
            })
        }

        /// The body's gate: count the entry, block until opened, count the exit.
        fn run(&self) {
            use std::sync::atomic::Ordering;
            self.entered.fetch_add(1, Ordering::SeqCst);
            self.inside.fetch_add(1, Ordering::SeqCst);
            while !self.open.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.inside.fetch_sub(1, Ordering::SeqCst);
        }

        fn enter_count(&self) -> usize {
            self.entered.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn inside_count(&self) -> usize {
            self.inside.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn open(&self) {
            self.open.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Opens every gate it holds on drop. A replay declares its guard *after*
    /// the script thread, so on a failure that unwinds while a gate is still
    /// closed the guard drops first and opens the gates; the thread's stop then
    /// joins workers that are no longer blocked, and the test fails cleanly
    /// instead of hanging on a join. On the passing path the gates are already
    /// open when the replay stops the thread, so the guard's drop is a no-op.
    struct GateGuard(Vec<Arc<LaneGate>>);

    impl Drop for GateGuard {
        fn drop(&mut self) {
            for gate in &self.0 {
                gate.open();
            }
        }
    }

    /// One session's sink over a notes vector shared with the other sessions of
    /// one section: every say's text and every fault, so [`assert_no_faults`]
    /// observes both. A sink that recorded only the says would let a section
    /// whose session faulted pass that guard, which is what the async section's
    /// own sink did before it was folded into this one.
    fn note_sink(notes: Arc<Mutex<Vec<String>>>) -> RegionSink {
        Box::new(move |note| {
            let mut notes = notes.lock().expect("lane notes");
            match note {
                RegionNote::Says(says) => {
                    for say in says {
                        notes.push(String::from_utf8_lossy(&say.message).into_owned());
                    }
                }
                RegionNote::Fault(message) => notes.push(format!("FAULT:{message}")),
                // The ran trace is not this test's subject and the region's
                // own delivery ignores it (P4.6); a kill closes the session,
                // so it reports as the fault it is and `assert_no_faults`
                // catches it.
                RegionNote::Ran(_) => {}
                RegionNote::Killed { message } => notes.push(format!("FAULT:{message}")),
            }
        })
    }

    /// A sink and its own notes vector, for the match test.
    fn lane_note_sink() -> (RegionSink, Arc<Mutex<Vec<String>>>) {
        let notes = Arc::new(Mutex::new(Vec::new()));
        let sink = note_sink(Arc::clone(&notes));
        (sink, notes)
    }

    /// One region-start test asset id, apart from every test item id, as
    /// `thread.rs`'s test module builds it. The engine does not read it.
    fn asset(id: u128) -> uuid::Uuid {
        uuid::Uuid::from_u128(0x9000_0000_0000_0000_0000_0000_0000_0000 + id)
    }

    /// The routing a lane test hands the script thread: no stored choice, on
    /// a region with the shipped ini's layout (Phlox the default, both
    /// engines loaded, no saved state), as `thread.rs`'s test module builds
    /// it. The sources carry no `//YEngine:` header, so a compile failure
    /// stays an ordinary error.
    fn test_routing() -> crate::routing::StartRouting {
        crate::routing::StartRouting {
            object: uuid::Uuid::nil(),
            flags: 0,
            layout: crate::routing::EngineLayout::from_region("InWorldz.Phlox", true, true),
        }
    }

    /// Wait until `pred` holds, or fail after the note wait.
    fn lane_poll(what: &str, mut pred: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !pred() {
            assert!(Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The first space-separated token and the rest, for the recorded lines.
    fn split_key_value(line: &str) -> (&str, &str) {
        line.split_once(' ').unwrap_or((line, ""))
    }

    /// The held record of `item`, which the match test keeps it held.
    fn held_state(thread: &ScriptThread, item: uuid::Uuid) -> crate::executor::RegionStart {
        thread
            .region_state(item)
            .expect("the region state reads")
            .expect("the session is held")
    }

    /// The script's runstate as the recording names it: parked in a lane call is
    /// `Syscall`, otherwise `Waiting`.
    fn runstate(state: &crate::executor::RegionStart) -> &'static str {
        if state.lane_parked {
            "Syscall"
        } else {
            "Waiting"
        }
    }

    /// No session faulted: every note was a say.
    fn assert_no_faults(notes: &Mutex<Vec<String>>) {
        for note in notes.lock().expect("lane notes").iter() {
            assert!(!note.starts_with("FAULT:"), "the session faulted: {note}");
        }
    }

    /// A faulted session reaches that guard through the real path: the lane
    /// faults the session, [`note_sink`] records it and [`assert_no_faults`]
    /// fails on it. Every section of the match test ends with that guard, and a
    /// sink recording only the says — what the async section's own sink did
    /// before it was folded into [`note_sink`] — would let a section pass it
    /// with a session faulted, so the guard is only as good as this pairing.
    #[test]
    fn a_faulting_session_reaches_the_match_guard() {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{LaneAnswer, LaneFault, LaneKind, LaneRegistration};
        let mut thread = ScriptThread::start().expect("the script thread starts");
        thread
            .lane_register(
                "llRequestUsername",
                LaneRegistration {
                    kind: LaneKind::Async,
                    failure: LaneAnswer::Void,
                    body: Arc::new(|_args| {
                        Err(LaneFault {
                            message: "the body is broken".to_owned(),
                        })
                    }),
                },
            )
            .expect("the body registers");
        let (sink, notes) = lane_note_sink();
        thread
            .region_start(
                uuid::Uuid::from_u128(500),
                asset(500),
                b"default {\
                   state_entry() {\
                       llRequestUsername(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                   }\
               }",
                CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
                None,
            )
            .expect("the start opens");
        lane_poll("the fault to reach the sink", || {
            notes
                .lock()
                .expect("lane notes")
                .iter()
                .any(|note| note.starts_with("FAULT:"))
        });
        let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_no_faults(&notes);
        }))
        .is_err();
        assert!(
            guarded,
            "the match guard must fail on a faulted session, not pass it"
        );
        thread.stop().expect("the thread stops");
    }

    /// The body's first argument as its text: the agent key the call carries.
    fn arg_text(args: &[LaneArg]) -> Vec<u8> {
        args.first()
            .map(|arg| match arg {
                LaneArg::String(bytes) | LaneArg::Key(bytes) => bytes.clone(),
                LaneArg::Int(value) => value.to_le_bytes().to_vec(),
            })
            .unwrap_or_default()
    }

    /// The async lane's name for an agent key, as the recording's `ds i Lane Useri`
    /// lines name them. The eight keys are the last four bytes of `service.lsl`.
    fn async_name(key: &[u8]) -> Option<&'static str> {
        let suffix = key.len().checked_sub(4)?;
        Some(match &key[suffix..] {
            b"c270" => "Lane User0",
            b"d270" => "Lane User1",
            b"e270" => "Lane User2",
            b"f270" => "Lane User3",
            b"a271" => "Lane User4",
            b"b271" => "Lane User5",
            b"c271" => "Lane User6",
            b"d271" => "Lane User7",
            _ => return None,
        })
    }

    /// The stand-in for a recorded body. The recording's parked call is
    /// `iwGetAgentData`, which the engine cannot compile — `builtins.txt` does not
    /// declare it — so the replayed script calls `llReadKeyValue`, which the pin
    /// defers on the same service lane and `builtins.txt` does declare, and which
    /// is why the one pending line stays pending. The stand-in takes the key alone
    /// where the recording's call takes a key and a data name, so the substitution
    /// drops the second argument.
    ///
    /// Derived from the recorded body rather than written out beside it, so the two
    /// cannot drift apart: the body comes from `service.lsl` under the hash check
    /// the recording carries, and a recording that no longer makes the call leaves
    /// the substitution nothing to do and the assertion below fails.
    fn stand_in(recorded: &str) -> String {
        const CALL: &str = "iwGetAgentData(";
        const STAND_IN: &str = "llReadKeyValue(";
        let mut out = String::with_capacity(recorded.len());
        let mut rest = recorded;
        let mut swapped = 0usize;
        while let Some(at) = rest.find(CALL) {
            out.push_str(&rest[..at]);
            out.push_str(STAND_IN);
            let args = &rest[at + CALL.len()..];
            match args.find(')') {
                Some(close) => {
                    // The key is the first argument; the stand-in takes none after
                    // it, so everything from the comma on is dropped.
                    let head = &args[..close];
                    let key = head.split_once(',').map_or(head, |(key, _)| key);
                    out.push_str(key);
                    out.push(')');
                    rest = &args[close + 1..];
                    swapped += 1;
                }
                // An unterminated call: carry the rest through unchanged and let
                // the assertions below fail on it.
                None => {
                    out.push_str(args);
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        assert!(
            swapped > 0,
            "the recorded body carries no iwGetAgentData call to stand in for"
        );
        assert!(
            !out.contains("iwGetAgentData"),
            "the stand-in still names the call the engine cannot compile"
        );
        out
    }

    /// The parked and worker-first sections on one script thread: the call is held
    /// at the gate, the script parks in `Syscall`, the gate opens before the
    /// deadline and the worker answers once, then the clock moves past the
    /// deadline and the sweep finds the call finished and delivers nothing again.
    fn replay_parked_and_delivery(
        parked_lines: &[String],
        worker_lines: &[String],
        recorded: &str,
        matched: &mut Vec<String>,
    ) {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{LaneAnswer, LaneClock, LaneKind, LaneOutcome, LaneRegistration};
        use std::sync::atomic::{AtomicU64, Ordering};

        let cell = Arc::new(AtomicU64::new(0));
        let mut thread = ScriptThread::start_with_lane_clock(LaneClock::Injected {
            cell: Arc::clone(&cell),
        })
        .expect("the script thread starts");
        let gate = LaneGate::new();
        let _gate_guard = GateGuard(vec![Arc::clone(&gate)]);
        let body_gate = Arc::clone(&gate);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_args| {
                        body_gate.run();
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(b"First User".to_vec()),
                            delay_ms: 0,
                            event: None,
                            email: None,
                        })
                    }),
                },
            )
            .expect("the body registers");
        let (sink, notes) = lane_note_sink();
        let item = uuid::Uuid::from_u128(300);
        let script = stand_in(recorded);
        let start = thread
            .region_start(
                item,
                asset(item.as_u128()),
                script.as_bytes(),
                CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
                None,
            )
            .expect("the parked start opens");
        assert!(start.lane_parked, "the parked call did not park the script");
        lane_poll("the parked call to reach the gate", || {
            gate.enter_count() > 0
        });

        // The parked section: the script is parked in Syscall, the lane holds one
        // call with its deadline still ahead, one service thread runs it, and the
        // gate holds it. The pin's call line names iwGetAgentData and stays pending.
        for line in parked_lines {
            let (key, value) = split_key_value(line);
            match key {
                "call" => {}
                "runstate" => {
                    assert_eq!(
                        value,
                        runstate(&held_state(&thread, item)),
                        "parked runstate"
                    );
                    matched.push(format!("parked|{line}"));
                }
                "outstanding" => {
                    let stats = thread.lane_stats().expect("the stats read");
                    assert_eq!(value, stats.outstanding.to_string(), "parked outstanding");
                    matched.push(format!("parked|{line}"));
                }
                "deadline-delta" => {
                    let stats = thread.lane_stats().expect("the stats read");
                    let delta = stats.earliest_deadline_delta.unwrap_or(u64::MAX);
                    assert_eq!(value, delta.to_string(), "parked deadline-delta");
                    matched.push(format!("parked|{line}"));
                }
                "service-threads" => {
                    let stats = thread.lane_stats().expect("the stats read");
                    assert_eq!(
                        value,
                        stats.service_threads.to_string(),
                        "parked service-threads"
                    );
                    matched.push(format!("parked|{line}"));
                }
                "entered" => {
                    assert_eq!(value, gate.enter_count().to_string(), "parked entered");
                    matched.push(format!("parked|{line}"));
                }
                "said" => {
                    let text = line.strip_prefix("said ").expect("a said line").to_owned();
                    lane_poll(&format!("parked said {text}"), || {
                        notes.lock().expect("lane notes").contains(&text)
                    });
                    matched.push(format!("parked|{line}"));
                }
                other => panic!("unhandled parked line: {other}"),
            }
        }

        // The gate opens before the deadline: the worker answers once and the
        // script resumes with the name the real service gave.
        gate.open();
        lane_poll("the worker-first delivery", || {
            let notes = notes.lock().expect("lane notes");
            notes.iter().any(|s| s == "got [First User]") && notes.iter().any(|s| s == "done")
        });

        // The clock moves past the call's deadline. The sweep finds the call
        // finished and drops it without delivering again; the return queue is read
        // around the sweep, before any drain can take a posted return away.
        let before = thread.lane_stats().expect("the stats read").sweep_posts;
        cell.store(35_000, Ordering::SeqCst);
        let after = thread.lane_step().expect("the lane steps");
        let posted = after.sweep_posts - before;

        for line in worker_lines {
            let (key, value) = split_key_value(line);
            let observed = value.rsplit(' ').next().unwrap_or(value);
            match key {
                "said" => {
                    let text = line.strip_prefix("said ").expect("a said line");
                    let notes = notes.lock().expect("lane notes");
                    assert!(notes.iter().any(|s| s == text), "worker-first said {text}");
                    drop(notes);
                    matched.push(format!("worker-first|{line}"));
                }
                "deliveries" => {
                    let notes = notes.lock().expect("lane notes");
                    let count = notes.iter().filter(|s| *s == "got [First User]").count();
                    drop(notes);
                    assert_eq!(observed, count.to_string(), "worker-first {line}");
                    matched.push(format!("worker-first|{line}"));
                }
                "runstate" => {
                    assert_eq!(value, "Waiting", "the recorded runstate is Waiting");
                    assert!(
                        !held_state(&thread, item).lane_parked,
                        "the script is still parked"
                    );
                    matched.push(format!("worker-first|{line}"));
                }
                "sweep" => {
                    assert_eq!(observed, posted.to_string(), "worker-first {line}");
                    matched.push(format!("worker-first|{line}"));
                }
                "outstanding" => {
                    assert_eq!(
                        observed,
                        after.outstanding.to_string(),
                        "worker-first {line}"
                    );
                    matched.push(format!("worker-first|{line}"));
                }
                other => panic!("unhandled worker-first line: {other}"),
            }
        }
        assert_no_faults(&notes);
        thread.stop().expect("the thread stops");
    }

    /// The deadline-first section: the first call is held past its deadline, the
    /// sweep answers the script with the failure value (`""`) and it parks in its
    /// second call; the first answer then arrives while the script waits on the
    /// second, its sequence number no longer matches, and the lane drops it.
    fn replay_deadline_first(lines: &[String], recorded: &str, matched: &mut Vec<String>) {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{
            LaneAnswer, LaneClock, LaneFault, LaneKind, LaneOutcome, LaneRegistration,
        };
        use std::sync::atomic::{AtomicU64, Ordering};

        let cell = Arc::new(AtomicU64::new(0));
        let mut thread = ScriptThread::start_with_lane_clock(LaneClock::Injected {
            cell: Arc::clone(&cell),
        })
        .expect("the script thread starts");
        let first_gate = LaneGate::new();
        let second_gate = LaneGate::new();
        let _gate_guard = GateGuard(vec![Arc::clone(&first_gate), Arc::clone(&second_gate)]);
        let body_first = Arc::clone(&first_gate);
        let body_second = Arc::clone(&second_gate);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |args| {
                        let key = arg_text(args);
                        if key.ends_with(b"a270") {
                            body_first.run();
                            Ok(LaneOutcome {
                                value: LaneAnswer::String(b"First User".to_vec()),
                                delay_ms: 0,
                                event: None,
                                email: None,
                            })
                        } else if key.ends_with(b"b270") {
                            body_second.run();
                            Ok(LaneOutcome {
                                value: LaneAnswer::String(b"Second User".to_vec()),
                                delay_ms: 0,
                                event: None,
                                email: None,
                            })
                        } else {
                            Err(LaneFault {
                                message: "unexpected agent key".to_owned(),
                            })
                        }
                    }),
                },
            )
            .expect("the body registers");
        let (sink, notes) = lane_note_sink();
        let item = uuid::Uuid::from_u128(301);
        let script = stand_in(recorded);
        thread
            .region_start(
                item,
                asset(item.as_u128()),
                script.as_bytes(),
                CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
                None,
            )
            .expect("the deadline-first start opens");
        lane_poll("the first call to reach the gate", || {
            first_gate.enter_count() > 0
        });

        // The deadline passes while the gate holds the call: the sweep answers the
        // script with the failure value ("") and it parks in its second call. The
        // posted-return count is read around the sweep, as the recording reads the
        // pin's return queue around its: the deadline pass posts the call's
        // failure value once, and the count is what shows the worker-first
        // section's zero is measured against a counter this run has proved live.
        let before_sweep = thread.lane_stats().expect("the stats read").sweep_posts;
        cell.store(35_000, Ordering::SeqCst);
        let after_sweep = thread.lane_step().expect("the lane steps");
        let sweep_posted = after_sweep.sweep_posts - before_sweep;
        lane_poll("T1 [] and the second call", || {
            let notes = notes.lock().expect("lane notes");
            notes.iter().any(|s| s == "T1 []") && second_gate.enter_count() > 0
        });
        assert!(
            held_state(&thread, item).lane_parked,
            "the script is not parked in its second call"
        );
        assert_eq!(
            first_gate.inside_count(),
            1,
            "the first call left the gate before the run opened it"
        );

        // The late answer now arrives while the script waits on its second call.
        // Its sequence number no longer matches and the lane drops it, so the
        // second call still gets its own name and the late answer never lands.
        first_gate.open();
        lane_poll("the late answer to be handled", || {
            thread
                .lane_stats()
                .expect("the stats read")
                .late_answer_dropped
                > 0
        });
        let runstate_when_late = runstate(&held_state(&thread, item)).to_owned();
        let transcript_late: Vec<String> = notes.lock().expect("lane notes").clone();

        // The second call's own name.
        second_gate.open();
        lane_poll("the second call to deliver", || {
            notes
                .lock()
                .expect("lane notes")
                .iter()
                .any(|s| s == "done")
        });
        let transcript: Vec<String> = notes.lock().expect("lane notes").clone();
        let late_dropped = thread
            .lane_stats()
            .expect("the stats read")
            .late_answer_dropped;
        let answers = transcript.iter().filter(|s| s.starts_with('T')).count();

        for line in lines {
            match line.as_str() {
                line if line == "said T1 []" => {
                    assert!(
                        transcript_late.contains(&"T1 []".to_owned())
                            && transcript.contains(&"T1 []".to_owned()),
                        "deadline-first said T1 []"
                    );
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "said T2 [Second User]" => {
                    assert!(
                        transcript.contains(&"T2 [Second User]".to_owned()),
                        "deadline-first said T2"
                    );
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "said done" => {
                    assert!(
                        transcript.contains(&"done".to_owned()),
                        "deadline-first said done"
                    );
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "late-handled yes" => {
                    assert_eq!(late_dropped, 1, "the late answer was not dropped once");
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "runstate when late Syscall" => {
                    assert_eq!(runstate_when_late, "Syscall", "the runstate when late");
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "answers 2" => {
                    assert_eq!(answers, 2, "the answer count");
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line.starts_with("sweep returns ") => {
                    let observed = line
                        .strip_prefix("sweep returns ")
                        .expect("the recorded count");
                    assert_eq!(observed, sweep_posted.to_string(), "deadline-first {line}");
                    matched.push(format!("deadline-first|{line}"));
                }
                other => panic!("unhandled deadline-first line: {other}"),
            }
        }
        // The late answer did not land: the transcript was one line when it was
        // handled, and exactly the three says at the end.
        assert_eq!(
            transcript_late,
            vec!["T1 []".to_owned()],
            "the late answer landed"
        );
        assert_eq!(
            transcript,
            vec![
                "T1 []".to_owned(),
                "T2 [Second User]".to_owned(),
                "done".to_owned()
            ],
            "the deadline-first transcript"
        );
        assert_no_faults(&notes);
        thread.stop().expect("the thread stops");
    }

    /// The async-cap section: eight `llRequestUsername` calls, each a long syscall
    /// the lane runs on its drain workers, cap 6. The lane saturates at 6 workers
    /// with 2 queued and 8 scripts parked; the gate then opens, every call answers
    /// with its own user's name and a 100 ms delay, and the workers drain.
    fn replay_async_cap(lines: &[String], async_scripts: &[&str], matched: &mut Vec<String>) {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{
            LaneAnswer, LaneEvent, LaneFault, LaneKind, LaneOutcome, LaneRegistration,
        };

        let mut thread = ScriptThread::start().expect("the script thread starts");
        let gate = LaneGate::new();
        let _gate_guard = GateGuard(vec![Arc::clone(&gate)]);
        let body_gate = Arc::clone(&gate);
        thread
            .lane_register(
                "llRequestUsername",
                LaneRegistration {
                    kind: LaneKind::Async,
                    failure: LaneAnswer::Void,
                    body: Arc::new(move |args| {
                        body_gate.run();
                        let key = arg_text(args);
                        let name = async_name(&key).ok_or_else(|| LaneFault {
                            message: "unexpected agent key".to_owned(),
                        })?;
                        Ok(LaneOutcome {
                            value: LaneAnswer::Key(key.clone()),
                            delay_ms: 100,
                            event: Some(LaneEvent {
                                key,
                                data: name.as_bytes().to_vec(),
                            }),
                            email: None,
                        })
                    }),
                },
            )
            .expect("the body registers");
        let notes = Arc::new(Mutex::new(Vec::new()));
        for (index, script) in async_scripts.iter().enumerate() {
            // Every session of this section shares one notes vector, and the
            // sink is the one `lane_note_sink` uses, so a fault here reaches
            // `assert_no_faults` at the end instead of being discarded.
            let sink = note_sink(Arc::clone(&notes));
            let item = uuid::Uuid::from_u128(400 + index as u128);
            thread
                .region_start(
                    item,
                    asset(item.as_u128()),
                    script.as_bytes(),
                    CHANGED_REGION_START,
                    true,
                    sink,
                    test_routing(),
                    None,
                )
                .expect("an async start opens");
        }

        // The lane saturates: 6 workers, each holding one call at the gate, 2 calls
        // queued, all 8 scripts parked.
        lane_poll("the async lane to saturate", || {
            let stats = thread.lane_stats().expect("the stats read");
            stats.async_workers == 6
                && stats.async_queued == 2
                && stats.parked == 8
                && gate.enter_count() == 6
        });
        let saturated = thread.lane_stats().expect("the stats read");
        let saturated_entered = gate.enter_count();

        // The gate opens: every queued call runs, every script answers with its own
        // user's name and the 100 ms sleep the answer carries, and the workers drain.
        gate.open();
        lane_poll("the async calls to all answer", || {
            let notes = notes.lock().expect("lane notes");
            (0..8).all(|index| {
                let ask = format!("ask {index} key");
                let ds = format!("ds {index} Lane User{index}");
                notes.contains(&ask) && notes.contains(&ds)
            })
        });
        lane_poll("the async workers to drain", || {
            let stats = thread.lane_stats().expect("the stats read");
            stats.async_workers == 0 && stats.async_queued == 0
        });
        let drained = thread.lane_stats().expect("the stats read");
        let final_notes = notes.lock().expect("lane notes").clone();

        for line in lines {
            let (key, value) = split_key_value(line);
            let observed = value.rsplit(' ').next().unwrap_or(value);
            match key {
                "workers" if value == "6" => {
                    assert_eq!(
                        value,
                        saturated.async_workers.to_string(),
                        "async-cap workers"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "queued" if value == "2" => {
                    assert_eq!(
                        value,
                        saturated.async_queued.to_string(),
                        "async-cap queued"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "parked" => {
                    assert_eq!(value, saturated.parked.to_string(), "async-cap parked");
                    matched.push(format!("async-cap|{line}"));
                }
                "entered" => {
                    assert_eq!(value, saturated_entered.to_string(), "async-cap entered");
                    matched.push(format!("async-cap|{line}"));
                }
                // The recorded line is the say's whole text: `ask i key` and
                // `ds i Lane Useri` are what the scripts say.
                "ask" | "ds" => {
                    assert!(
                        final_notes.iter().any(|s| *s == line.as_str()),
                        "async-cap {line}"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "workers" => {
                    assert_eq!(
                        observed,
                        drained.async_workers.to_string(),
                        "async-cap {line}"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "queued" => {
                    assert_eq!(
                        observed,
                        drained.async_queued.to_string(),
                        "async-cap {line}"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                other => panic!("unhandled async-cap line: {other}"),
            }
        }
        assert_no_faults(&notes);
        thread.stop().expect("the thread stops");
    }

    struct Fixture {
        depth: usize,
        other: usize,
        overflow: Vec<String>,
    }

    fn parse(text: &str) -> Fixture {
        let mut depth = None;
        let mut other = None;
        let mut overflow = None;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("depth") => depth = parts.next().and_then(|s| s.parse().ok()),
                Some("other") => other = parts.next().and_then(|s| s.parse().ok()),
                Some("overflow") => {
                    overflow = Some(parts.map(str::to_owned).collect());
                }
                _ => {}
            }
        }
        Fixture {
            depth: depth.expect("depth"),
            other: other.expect("other"),
            overflow: overflow.expect("overflow"),
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn listen(tag: u8) -> SessionPost {
        SessionPost::Listen(ListenPost {
            channel: 7,
            name: format!("name-{tag}").into_bytes(),
            key: [tag; 16],
            message: format!("t:{tag}").into_bytes(),
        })
    }

    fn remote_data(tag: u8, kind: i32) -> SessionPost {
        // `tag` is an ASCII digit byte: the fields carry the digit the way
        // the test's literals read (`remote_data(b'1', 1)` posts
        // "ch-1", idata 1), not the byte's value.
        let digit = char::from(tag);
        SessionPost::RemoteData(RemoteDataPost {
            kind,
            channel: format!("ch-{digit}").into_bytes(),
            message_id: format!("msg-{digit}").into_bytes(),
            idata: i32::from(digit as u8 - b'0'),
            sdata: format!("s-{digit}").into_bytes(),
        })
    }

    fn control(agent: [u8; 16], held: i32, changed: i32) -> SessionPost {
        SessionPost::Control(ControlPost {
            agent,
            held,
            changed,
        })
    }

    /// One posted dataserver event (Q375): the query key every post in the
    /// tests shares, and the answer's text carrying the tag byte.
    fn dataserver(other_script: bool, tag: u8) -> SessionPost {
        SessionPost::Dataserver(DataserverPost {
            other_script,
            key: [0x71; 16],
            data: vec![tag],
        })
    }

    /// The posted queue keeps arrival order with its arguments, takes the
    /// front, and reports the recorded phrase.
    #[test]
    fn the_posted_queue_keeps_order_and_arguments() {
        let mut queue = PostedQueue::new();
        assert!(queue.is_empty());
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(listen(b'a')));
        assert_eq!(queue.len(), 2);
        assert_eq!(
            queue.front(),
            Some(PostRef::Timer),
            "the front is not the oldest event"
        );
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["TIMER", "LISTEN"],
            "the recorded phrase is not the waiting kinds in order"
        );
        assert_eq!(
            queue.pop(),
            Some(SessionPost::Timer),
            "the pop is not the front"
        );
        assert_eq!(
            queue.pop(),
            Some(listen(b'a')),
            "the listen event lost its arguments"
        );
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());
    }

    /// The `remote_data` events join the posted queue with their arguments,
    /// as the pin's pump posts them (`XmlRequest.cs` 76-84 and 98-106 at
    /// Pin10), report their recorded phrase beside the timer's and the
    /// listen's, and the front ref names the payload the drive reads
    /// (Q443).
    #[test]
    fn the_posted_queue_keeps_remote_data_events() {
        let mut queue = PostedQueue::new();
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(listen(b'a')));
        assert!(queue.push(remote_data(b'1', 1)));
        assert!(queue.push(remote_data(b'2', 2)));
        assert!(queue.push(remote_data(b'3', 3)));
        assert_eq!(queue.len(), 5);
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            [
                "TIMER",
                "LISTEN",
                "REMOTE_DATA",
                "REMOTE_DATA",
                "REMOTE_DATA"
            ],
            "the recorded phrase is not the waiting kinds in order"
        );
        assert_eq!(queue.pop(), Some(SessionPost::Timer));
        assert_eq!(queue.pop(), Some(listen(b'a')));
        assert_eq!(
            queue.front(),
            Some(PostRef::RemoteData(&RemoteDataPost {
                kind: 1,
                channel: b"ch-1".to_vec(),
                message_id: b"msg-1".to_vec(),
                idata: 1,
                sdata: b"s-1".to_vec(),
            })),
            "the front is not the queued open event with its arguments"
        );
        assert_eq!(queue.pop(), Some(remote_data(b'1', 1)));
        assert_eq!(queue.pop(), Some(remote_data(b'2', 2)));
        assert_eq!(queue.pop(), Some(remote_data(b'3', 3)));
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());
    }

    /// The pin's `llMessageLinked` post (Q243): the sender's link number,
    /// `num`, `str` and the key, as `LSLSystemAPI.cs` 3081-3082 builds them at
    /// Pin10. The key is the recording's own — every byte of
    /// `42424242-4242-4242-4242-424242424242` is `0x42`.
    fn link_message(sender_link: i32, num: i32, text: &[u8]) -> SessionPost {
        SessionPost::LinkMessage(LinkMessagePost {
            sender_link,
            num,
            text: Arc::from(text.to_vec()),
            key: [0x42; 16],
        })
    }

    /// The `link_message` events join the posted queue with the pin's four
    /// arguments and report their recorded phrase beside the timer's, the
    /// listen's and the remote-data one (Q243).
    ///
    /// Two of the recording's lines are this test's: P4.19e dumps the count of
    /// every detect array it takes (`detect target LINK_MESSAGE 0`, `detect
    /// plain LINK_MESSAGE 0`) and the count of every queue it reads
    /// (`queue sender 0`, `queue target 0`, `queue plain 0`). The engine's own
    /// post always carries an array — `llMessageLinked` builds
    /// `new DetectParams[0]` (`LSLSystemAPI.cs` 3083) and `ConvertDetectParams`
    /// turns even a null into `Array.Empty` (`PhloxEngine.cs` 2477-2479) — so
    /// a post that carried records would not be this path, and a post that
    /// carried none at all is not representable here: Ferroan's array is not
    /// optional, and `PostedEvent::new` gives every session post
    /// `DetectVars::empty`. The two `.detect().len()` assertions below pin that
    /// construction and nothing more: they redden if a session post ever queued
    /// a records-carrying event, and the accessor is not blind —
    /// `the_queue_carries_each_events_detect_array` above reads a one-record
    /// array back through it — so no behavioural change to the delivery can
    /// redden them, and the array is structural here rather than observed. The
    /// kind is the ordinary one, not an overflow kind:
    /// past `EVENT_QUEUE_DEPTH` a link message is dropped as a listen event is
    /// dropped (`ProcessEventQueue` 1817-1830 at Pin10), and only `on_rez`,
    /// `state_entry`, `state_exit` and `timer` pass.
    #[test]
    fn the_posted_queue_keeps_link_messages() {
        let mut queue = PostedQueue::new();
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(link_message(1, 42, b"hello")));
        assert_eq!(queue.len(), 2);
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["TIMER", "LINK_MESSAGE"],
            "the recorded phrase is not the waiting kinds in order"
        );
        assert_eq!(
            queue
                .front_event()
                .expect("the queue holds its events")
                .detect()
                .len(),
            0,
            "the timer's event is not the empty array"
        );
        assert_eq!(
            queue.pop(),
            Some(SessionPost::Timer),
            "the pop is not the front"
        );
        assert_eq!(
            queue.front(),
            Some(PostRef::LinkMessage(&LinkMessagePost {
                sender_link: 1,
                num: 42,
                text: Arc::from(b"hello".to_vec()),
                key: [0x42; 16],
            })),
            "the front is not the queued link message with its arguments"
        );
        assert_eq!(
            queue
                .front_event()
                .expect("the link message is queued")
                .detect()
                .len(),
            0,
            "the link message's post does not carry the empty detect array"
        );
        assert_eq!(
            queue.pop(),
            Some(link_message(1, 42, b"hello")),
            "the link message lost its arguments"
        );
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());

        // The admission kind: an ordinary event, dropped past the depth.
        let mut flooded = PostedQueue::new();
        for _ in 0..EVENT_QUEUE_DEPTH {
            assert!(flooded.push(listen(b'x')));
        }
        assert!(
            !flooded.push(link_message(1, 1, b"full")),
            "a link message passed the depth cap an ordinary event does not"
        );
        assert_eq!(
            flooded.len(),
            EVENT_QUEUE_DEPTH,
            "the refused link message took a slot"
        );
    }

    /// The `changed` and `control` events (Q432d) join the posted queue with
    /// their arguments: the changed mask and the control's key and flags ride
    /// the payload deque in lockstep with the kinds, the recorded phrase names
    /// the waiting kinds in order, and the front ref names the payload the
    /// drive reads.
    #[test]
    fn the_posted_queue_keeps_changed_and_control_events() {
        let mut queue = PostedQueue::new();
        assert!(queue.push(SessionPost::Changed(8)));
        assert!(queue.push(control([0x74; 16], 4, 2)));
        assert!(queue.push(SessionPost::Changed(0x400)));
        assert_eq!(queue.len(), 3);
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["CHANGED", "CONTROL", "CHANGED"],
            "the recorded phrase is not the waiting kinds in order"
        );
        assert!(queue.has_control(), "the queued control is not spotted");
        assert_eq!(queue.pop(), Some(SessionPost::Changed(8)));
        assert_eq!(
            queue.front(),
            Some(PostRef::Control(&ControlPost {
                agent: [0x74; 16],
                held: 4,
                changed: 2,
            })),
            "the front is not the queued control with its arguments"
        );
        assert_eq!(
            queue.pop(),
            Some(control([0x74; 16], 4, 2)),
            "the control event lost its arguments"
        );
        assert!(
            !queue.has_control(),
            "a popped control still holds the queue"
        );
        assert_eq!(
            queue.pop(),
            Some(SessionPost::Changed(0x400)),
            "the changed behind the control is gone or lost its mask"
        );
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());
    }

    /// The `object_rez` event (Q450c) joins the posted queue with its payload:
    /// the rezzed root's 16 bytes ride the payload deque in lockstep with the
    /// kind, the recorded phrase names the waiting kinds in order, and the
    /// front ref names the bytes the drive's pusher reads. Two posts of
    /// different keys are the point — a payload deque that lost lockstep with
    /// its kinds would hand the second post's front the first post's key, and
    /// the handler would print a key the region never posted.
    #[test]
    fn the_posted_queue_keeps_object_rez_events() {
        let first = [0x45; 16];
        let second = [0x46; 16];
        let mut queue = PostedQueue::new();
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(SessionPost::ObjectRez(first)));
        assert!(queue.push(SessionPost::Changed(8)));
        assert!(queue.push(SessionPost::ObjectRez(second)));
        assert_eq!(queue.len(), 4);
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["TIMER", "OBJECT_REZ", "CHANGED", "OBJECT_REZ"],
            "the recorded phrase is not the waiting kinds in order"
        );
        assert_eq!(queue.pop(), Some(SessionPost::Timer));
        assert_eq!(
            queue.front(),
            Some(PostRef::ObjectRez(&first)),
            "the front does not name the rezzed root's key the drive reads"
        );
        assert_eq!(
            queue.pop(),
            Some(SessionPost::ObjectRez(first)),
            "the first post lost its key"
        );
        assert_eq!(
            queue.pop(),
            Some(SessionPost::Changed(8)),
            "the queue lost the event between the two posts"
        );
        assert_eq!(
            queue.front(),
            Some(PostRef::ObjectRez(&second)),
            "the second post's front is not its own key"
        );
        assert_eq!(
            queue.pop(),
            Some(SessionPost::ObjectRez(second)),
            "the second post lost its key or took the first's"
        );
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());
    }

    /// The event is ordinary on admission: the pin's four overflow names carry
    /// no `OBJECT_REZ` (`OverflowsQueueLimit`,
    /// `PhloxExecutionScheduler.cs` 1995-1997 at Pin10 `7dbaf74dd6`), so a
    /// post past the depth is refused where a timer's passes, and the refusal
    /// takes nothing out of the queue behind it.
    #[test]
    fn an_object_rez_past_the_depth_is_refused_as_an_ordinary_event_is() {
        let mut queue = PostedQueue::new();
        for at in 0..EVENT_QUEUE_DEPTH {
            assert!(queue.push(listen(at as u8)), "listen {at} was refused");
        }
        assert_eq!(queue.len(), EVENT_QUEUE_DEPTH);
        assert!(
            !queue.push(SessionPost::ObjectRez([0x47; 16])),
            "an object_rez past the depth was admitted"
        );
        assert_eq!(
            queue.len(),
            EVENT_QUEUE_DEPTH,
            "the refused post took a slot"
        );
        assert!(
            queue
                .kind_names()
                .eq((0..EVENT_QUEUE_DEPTH).map(|_| "LISTEN")),
            "the refusal disturbed the queue behind it"
        );
        assert!(
            queue.push(SessionPost::Timer),
            "a timer past the depth was dropped, so the refusal was not the depth's"
        );
    }

    /// `has_control` spots a queued control and nothing else — the read the
    /// command loop takes for the pin's zero-change rule (`IsNullChangeControl` +
    /// `ControlQueued`, `PhloxExecutionScheduler.cs` 1860-1865 and 2000-2008):
    /// a changed mask and a timer are not controls, and an empty queue holds none.
    #[test]
    fn has_control_spots_only_a_queued_control() {
        let mut queue = PostedQueue::new();
        assert!(!queue.has_control(), "an empty queue holds a control");
        assert!(queue.push(SessionPost::Changed(8)));
        assert!(queue.push(SessionPost::Timer));
        assert!(
            !queue.has_control(),
            "a changed or a timer reads as a control"
        );
        assert!(queue.push(control([0; 16], 1, 0)));
        assert!(queue.has_control());
        assert_eq!(queue.pop(), Some(SessionPost::Changed(8)));
        assert_eq!(queue.pop(), Some(SessionPost::Timer));
        assert!(queue.has_control(), "the queue lost its control");
        assert_eq!(queue.pop(), Some(control([0; 16], 1, 0)));
        assert!(!queue.has_control());
        assert!(queue.is_empty());
    }

    /// `RemovePendingTimerEvent`: a later request drops the queued timer and
    /// leaves the events behind it, arguments and all.
    #[test]
    fn remove_timer_takes_the_oldest_timer_only() {
        let mut queue = PostedQueue::new();
        assert!(!queue.remove_timer(), "an empty queue removed a timer");
        assert!(queue.push(listen(b'b')));
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(listen(b'c')));
        assert!(queue.remove_timer(), "the queued timer was not removed");
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["LISTEN", "LISTEN"],
            "the removal took an event that is not the queued timer"
        );
        assert!(!queue.remove_timer(), "a second removal took a listen");
        assert_eq!(
            queue.pop(),
            Some(listen(b'b')),
            "the removal disturbed the event order or the arguments"
        );
        assert_eq!(queue.kind_names().collect::<Vec<_>>(), ["LISTEN"]);
        assert_eq!(
            queue.pop(),
            Some(listen(b'c')),
            "the event behind the removed timer is gone"
        );
    }

    /// The session queue admits under the pin's `RuntimeState.EventQueue`
    /// rules through the one owner: a listen event is ordinary and stops at
    /// the depth, a timer passes the depth, and everything stops at the
    /// retention cap.
    #[test]
    fn the_posted_queue_admits_under_the_pin_rules() {
        let mut queue = PostedQueue::new();
        for at in 0..EVENT_QUEUE_DEPTH {
            assert!(queue.push(listen(at as u8)), "listen {at} was refused");
        }
        assert!(
            !queue.push(listen(EVENT_QUEUE_DEPTH as u8)),
            "an ordinary event past the depth was admitted"
        );
        assert!(
            queue.push(SessionPost::Timer),
            "a timer past the depth was dropped"
        );
        // The fill is timers: a timer passes the depth, and the queue holds
        // them up to the retention cap (the one-queued-timer fact keeps a
        // real run's timer count at one; this is the queue's own bound).
        while queue.len() < EVENT_RETAIN {
            assert!(queue.push(SessionPost::Timer));
        }
        assert_eq!(queue.len(), EVENT_RETAIN);
        assert!(
            !queue.push(SessionPost::Timer),
            "a post past the retention cap was admitted"
        );
        assert!(queue.pop().is_some());
        assert!(queue.push(SessionPost::Timer));
    }

    /// The `dataserver` events join the posted queue with their two values,
    /// as the region's notecard fan-out posts them once a fetch answer
    /// lands (`PhloxEngine.cs` 2137-2163 at Pin10), report the recorded
    /// phrase beside the timer's and the listen's, and the front ref names
    /// the payload the drive reads (Q375).
    #[test]
    fn the_posted_queue_keeps_dataserver_events() {
        let mut queue = PostedQueue::new();
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(listen(b'a')));
        assert!(queue.push(dataserver(false, 1)));
        assert!(queue.push(dataserver(true, 2)));
        assert_eq!(queue.len(), 4);
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["TIMER", "LISTEN", "DATASERVER", "DATASERVER"],
            "the recorded phrase is not the waiting kinds in order"
        );
        assert_eq!(queue.pop(), Some(SessionPost::Timer));
        assert_eq!(queue.pop(), Some(listen(b'a')));
        assert_eq!(
            queue.front(),
            Some(PostRef::Dataserver(&DataserverPost {
                other_script: false,
                key: [0x71; 16],
                data: vec![1],
            })),
            "the front does not name the dataserver payload the drive reads"
        );
        assert_eq!(
            queue.pop(),
            Some(dataserver(false, 1)),
            "the dataserver event lost its values"
        );
        assert_eq!(queue.pop(), Some(dataserver(true, 2)));
        assert_eq!(queue.pop(), None);
    }

    /// A `dataserver` post's own admission (Q375): the asker's copy is an
    /// ordinary event and the marked copy another script's answer, so the
    /// marked ones drop at the half-depth pre-check while ordinary events
    /// still fit the depth, as the pin's scheduler admits them
    /// (`PhloxExecutionScheduler.cs` 1787, 1822 at Pin10).
    #[test]
    fn the_dataserver_posts_admit_under_their_own_marks() {
        let mut marked = PostedQueue::new();
        for at in 0..OTHER_ANSWER_LIMIT {
            assert!(
                marked.push(dataserver(true, at as u8)),
                "marked post {at} was refused"
            );
        }
        assert!(
            !marked.push(dataserver(true, OTHER_ANSWER_LIMIT as u8)),
            "a marked post past the half-depth was admitted"
        );
        assert_eq!(marked.len(), OTHER_ANSWER_LIMIT);
        // The depth still holds room, and the asker's own copy is ordinary:
        // it joins the marked ones past the half-depth.
        assert!(marked.push(dataserver(false, 99)));
        assert_eq!(marked.len(), OTHER_ANSWER_LIMIT + 1);
        assert_eq!(
            marked.kind_names().collect::<Vec<_>>(),
            vec!["DATASERVER"; OTHER_ANSWER_LIMIT + 1]
        );

        let mut ordinary = PostedQueue::new();
        for at in 0..EVENT_QUEUE_DEPTH {
            assert!(ordinary.push(listen(at as u8)), "listen {at} was refused");
        }
        // The asker's copy queues as an ordinary event: the depth is full,
        // so it drops on the depth like any ordinary event, and the room
        // one pop makes admits the next.
        assert!(!ordinary.push(dataserver(false, 7)));
        assert!(ordinary.pop().is_some());
        assert!(
            ordinary.push(dataserver(false, 7)),
            "the asker's copy was not admitted as an ordinary event"
        );
    }
}
