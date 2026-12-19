// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The scene-chat seam (Q364, the P4.F3.1 whisper/say/shout row): the chat
//! line the frame's `llWhisper` and `llShout` handlers compute, and the sink
//! the region installs to deliver it.
//!
//! The pin's `llWhisper`/`llSay`/`llShout` cut the text in the API
//! (`CapChatBytes`, `LSLSystemAPI.cs` 1572-1581 at Pin10) and speak it through
//! `HostSimChat` (670-683): `Scene.SimChat` with `fromAgent` false, which
//! raises `OnChatFromWorld` on the calling thread. The chat module then
//! reaches the viewers on channel 0 and `DEBUG_CHANNEL` only
//! (`ChatModule.cs` 189-195), and the script engine's listen manager hears
//! every channel (`PhloxListenManager.DeliverChat`). The frame owns the scene
//! state the chat is spoken from — the part's position, name and owner — so
//! the frame computes the cut line (D39) and hands it to the installed sink;
//! the sink, which the region installs over the viewer audience and the listen
//! manager, does the delivery. The crate direction puts both out of the
//! frame's reach — the region depends on the scene, not the other way round —
//! so the frame owns the trait, the way the remote-data row owns
//! [`RemoteDataDoor`](crate::remote_data::RemoteDataDoor).
//!
//! `llSay` is not here: its binding predates this row (Q232 bound the default
//! script's `ll.Say`, and the region-start session records its says through
//! the start outbox), so the say line reaches the same sink from the region's
//! say delivery rather than from a scene-call handler. The three functions
//! share the cut, the chat types and the ranges; only the entry differs.
//!
//! Q365 (the P4.F3.2 region say / region say to / owner say row) adds the two
//! fields the three later functions need and that the whisper, say and shout
//! lines leave at their empty values. `llRegionSay` speaks
//! [`ferroan_scripting::CHAT_REGION`] through the same `HostSimChat` the other
//! three use, so its line is a [`ScriptChat`] of that kind with [`ChatViewers::Audience`] and no destination. `llRegionSayTo` and
//! `llOwnerSay` never reach `Scene.SimChat` at all — the pin calls
//! `ListenManager.DeliverChat` and `ControllingClient.SendChatMessage`
//! directly (`LSLSystemAPI.cs` 1594-1605, 1652-1662 at Pin10) — so their
//! lines carry [`ChatViewers::Agent`] or [`ChatViewers::Nobody`] for the one
//! client the pin would have sent to, and `llRegionSayTo`'s carries the
//! destination its listens are filtered by.

use uuid::Uuid;

/// `SlConst.DEBUG_CHANNEL` (`SlConst.cs` 77 at Pin10): 2147483647. Object chat
/// on this channel reaches the speaking part's owner only, as
/// `ChatTypeEnum.DebugChannel` (Q364).
pub const DEBUG_CHANNEL: i32 = i32::MAX;

/// `ChatTypeEnum.DebugChannel` (`ChatTypeEnum.cs` 30-42 at Pin10): 6. The
/// chat module rewrites object chat on `DEBUG_CHANNEL` to this type before
/// the owner test (`ChatModule.cs` 212), and it carries no distance cap
/// (`TrySendChatMessage`'s `default` arm).
pub const DEBUG_CHAT_TYPE: u8 = 6;

/// One line of script chat as the frame computed it: the type, the channel,
/// the cut message, and the speaking part's identity and pose.
///
/// The fields are the ones the pin's delivery reads. `kind` is a
/// `ChatTypeEnum` value — [`CHAT_WHISPER`](ferroan_scripting::CHAT_WHISPER),
/// [`CHAT_SAY`](ferroan_scripting::CHAT_SAY) or
/// [`CHAT_SHOUT`](ferroan_scripting::CHAT_SHOUT) — and fixes both the viewer
/// packet's chat type and the listen range. `message` is the text after the
/// API cut (`CapChatBytes`, 1024 UTF-8 bytes), so a listener hears the same
/// cut the viewer's packet carries. `speaker` is the part's UUID (the pin's
/// `m_host.UUID`, the chat's `SenderUUID`), `name` the part's name and
/// `owner` the part's `OwnerID` — the debug-channel owner test and the
/// packet's owner field read it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptChat {
    /// The `ChatTypeEnum` value: whisper, say or shout.
    pub kind: u8,
    /// The channel the script spoke on.
    pub channel: i32,
    /// The message after the API cut.
    pub message: String,
    /// The speaking part's UUID.
    pub speaker: Uuid,
    /// The speaking part's name.
    pub name: String,
    /// The speaking part's world position.
    pub position: [f32; 3],
    /// The speaking part's owner id.
    pub owner: Uuid,
    /// Where the viewer packet goes (Q365). The whisper, say and shout lines
    /// and `llRegionSay`'s carry [`ChatViewers::Audience`], the chat module's
    /// own rule; `llOwnerSay` and `llRegionSayTo` carry [`ChatViewers::Agent`]
    /// or [`ChatViewers::Nobody`], because the pin sends theirs straight to one
    /// client and never enters the chat module.
    pub viewers: ChatViewers,
    /// `llRegionSayTo`'s destination key, nil for every other chat (Q365).
    /// `PhloxListenManager.DeliverChat` takes it as `destId`
    /// (`LSLSystemAPI.cs` 1661-1662 at Pin10) and only a destination that
    /// matches hears an addressed chat (`DestIdMatches` 589-596).
    pub destination: Uuid,
}

/// Where one computed chat line's viewer packet goes, as the pin's three
/// deliveries decide (Q365).
///
/// The pin has three ways out to a client, and only the first is the chat
/// module's. `Scene.SimChat` raises `OnChatFromWorld`, which
/// `ChatModule.OnChatFromWorld` 189-195 lets through on channel 0 and
/// `DEBUG_CHANNEL` alone and then broadcasts to the scene's presences
/// (`DeliverChatToAvatars` 197-301) — [`ChatViewers::Audience`]. `llRegionSayTo`
/// on channel 0 to a present non-child avatar calls
/// `sp.ControllingClient.SendChatMessage` itself (`LSLSystemAPI.cs` 1652-1659
/// at Pin10) and `llOwnerSay` calls it for the owner's presence (1597-1601),
/// both with no channel test, no distance test and no parcel hide —
/// [`ChatViewers::Agent`]. A missing owner, a group-owned prim, an absent
/// destination or a child agent is the pin sending nothing —
/// [`ChatViewers::Nobody`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatViewers {
    /// The chat module's audience rule: channel 0 and `DEBUG_CHANNEL` reach
    /// the seated viewers, and every other channel reaches none.
    Audience,
    /// One named agent, straight to its client, with no channel gate and no
    /// range. The id is the packet's destination and not necessarily its owner
    /// field: `llOwnerSay` and the channel-0 `llRegionSayTo` both write the
    /// prim's UUID there (TB174: `LSLSystemAPI.cs` 1600-1602 and 1655-1659 at
    /// Pin10 pass `m_host.UUID` as both ids into `SendChatMessage`'s `sourceID`
    /// and `ownerID`, which `LLClientView.cs` 1130-1131 writes to the packet).
    Agent(Uuid),
    /// No viewer packet. The pin's `llOwnerSay` with no owner or no such
    /// presence, and its `llRegionSayTo` with an absent or child destination.
    Nobody,
}

/// The scene-chat sink: where the frame's `llWhisper` and `llShout` handlers
/// hand the chat they computed.
///
/// The region installs one over the viewer audience and the listen manager;
/// `deliver` runs on the frame thread, inside the scene call that made the
/// chat, so an implementation that reaches a thread the frame must not block
/// on — the script thread, whose command loop runs between drives — queues
/// and returns rather than waits, the shape the remote-data pump's posts
/// follow. No sink installed is the pin's null-host case for delivery: the
/// cut line is computed and dropped, as `HostSimChat` drops a chat the scene
/// never raises.
pub trait ScriptChatSink: Send + Sync {
    /// Delivers one chat line. Runs on the frame thread; never blocks on a
    /// thread the frame owes an answer.
    fn deliver(&self, chat: ScriptChat);
}
