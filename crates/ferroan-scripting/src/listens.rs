// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/PhloxListenManager.cs
//   (the rate constants and fields, the constructor's cap normalisation,
//   Add, DeliverChat, IsRateLimited and PostListenEvent)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work. The recording and the replay below are new Ferroan
// code; the recording side of the tests is Q259's.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The P4.7 listen manager and the P4.19c recording it is checked against.
//!
//! [`ListenManager`] is `PhloxListenManager`. [`ListenManager::add`] is
//! `Add`: it registers one listen with its filters, hands back the lowest
//! handle the script does not hold, returns the handle an active listen of
//! the same filters already holds, and refuses with -1 at the caps.
//! [`ListenManager::deliver_chat`] is `DeliverChat`, and the chain a
//! delivered chat runs is the order Phlox applies it: the listen is active,
//! the channel, the speaker's prim (a prim does not hear its own chat), the
//! distance when the chat is ranged, then the ordinal-exact name, key and
//! message filters (an empty name, an empty message and the zero key are
//! wildcards), then the rate cap, and only then the post. The exact range is
//! outside it: the range test is `>=` on the squared distance, so a speaker
//! exactly at the range is not heard. A matched listen is queued as a
//! `listen` event carrying the channel, the speaker's name, key and message,
//! and `listen` is not an overflow event, so it counts toward the script's
//! 64.
//!
//! The caps are the shipped ones the row names: 64 per script and 1000 per
//! region (`[LL-Functions]`; the code defaults are 65 and 1000), and 20
//! listen events a second per script (the code default; the ini key ships
//! commented, and 0 or below delivers them all as YEngine does with no
//! per-script rate). A cap below 1 means no limit — normalised to the
//! reference's signed maximum 2,147,483,647, the domain the signed handle
//! lives in — and a region cap below the script cap is raised to it, as
//! the constructor does. Every refusal and every drop reports through
//! `ferroan_diag` (`script.listen-per-script`, `script.listen-per-region`,
//! `script.listen-rate`).
//!
//! The pin caps no listen text: `Add` keeps the script's name and message
//! filters as they are, and `PostListenEvent` copies the speaker name and
//! message with no cap. Ferroan bounds both and reports every refusal and drop,
//! but the two bounds are grounded on different cuts: 1,024 UTF-8 bytes per
//! filter argument (`script.listen-filter-bytes`), the object-chat text a filter
//! can match, and 3,072 per delivered speaker name or message
//! (`script.listen-text-bytes`), the densest line `llRegionSay`'s
//! `CapCharacters` leaves — 1024 UTF-16 code units at three UTF-8 bytes each.
//!
//! YEngine's `WorldCommModule.TryEnqueueMessage` compares the name and
//! message before the distance and has no per-script rate. That order is
//! recorded on P4.7 and is not ported. The recording carries an actual
//! YEngine listener beside the Phlox one: it hears the just-inside say and
//! misses the say at exactly the 20 m range, so both engines' agreement on
//! the exact range is in the file, not only argued. The viewer path still
//! delivers at that distance (`ChatModule.cs` 451); that difference is pin
//! behaviour to keep and is not a script-listen tolerance.
//!
//! What is not here, and where it comes from: `llListen`, `llListenControl`,
//! `llListenRemove` and `osListenRegex` are P4.F3.3 (Q366); removal and the
//! reset release are P4.11 (Q245); the saved-listen restore is P4.13c
//! (Q249); `llRegionSayTo`'s destination is P4.F3.2 (Q365); the scene wiring
//! that feeds the builtins' chat and the scene's positions here, including
//! the worn-attachment fold, is P4.F3.1 (Q364); the rate cap's log runs
//! (`CapRun`) are the diag readout's. This row adds [`ListenRouter`], the
//! region-owned manager and the per-script event queues the channel-0
//! object say path (`deliver_script_say` in `ferroan-client`) delivers
//! through: the router has one owner and is `Send` so the say path moves it
//! to the script thread under [D6](../../docs/DECISIONS.md), and stays
//! single-owner and not `Sync`.
//!
//! `fixtures/script-oracle/listens.txt` is written by `tools/script-oracle`
//! (P4.19c, Q259): a real Phlox engine at the pin delivered chat to listens
//! under the shipped caps. The file carries the filter chain Phlox applies -
//! channel, then distance, then name, key and message
//! (`PhloxListenManager.DeliverChat`) - its order shown by the probes, since
//! the checks themselves are pure predicates and their deliveries are the
//! same under any order: the distance probe orders the distance check
//! against the two regex checks, and three order probes order the name, key
//! and message checks against each other - a prim not hearing itself, the
//! 64, 1000 and 20 caps, a
//! refused 65th listen kept as the -1 its own call returns, a speaker exactly
//! at the range not heard (the range test is `>=` on the squared distance),
//! the rate window the run pinned, and - beside the Phlox run - an actual
//! YEngine listener registered through the core WorldComm module hearing the
//! just-inside say and missing the say at exactly the range.
//!
//! `the_listens_recording_matches_the_p4_19c_row` matches the file against
//! the row: this set's own digest (`listens.sha256`, Q432's per-set
//! convention) covers it, the script hash ties it to `listens.lsl`,
//! the heard lines are exactly the five the filters let through, every
//! refused line is a chat the scene carried and the listener did not get,
//! the caps are the shipped 64, 1000 and 20, the 65th listen is refused by
//! the -1 its own call returns kept beside the 64 successes, the region
//! fills at 1000, the rate window delivers 20 of 25, and the speaker exactly
//! at the 20 m say range is the one not heard.
//! `the_listens_recording_replays_through_ferroan_listens` replays the file
//! through [`ListenManager`] and compares every recorded number. The
//! expected values are the recording; the row itself gives the filter order,
//! the caps, the refused 65th listen and the exact-range refusal.

use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::events::{EventQueue, Posted, PostedEvent};

use ferroan_diag::{
    Kind, SCRIPT_LISTEN_FILTER_BYTES, SCRIPT_LISTEN_PER_REGION, SCRIPT_LISTEN_PER_SCRIPT,
    SCRIPT_LISTEN_RATE, SCRIPT_LISTEN_TEXT_BYTES, drop_bound, refuse,
};
use uuid::Uuid;

/// UTF-8 bytes one registration filter argument (name or message) may hold.
/// The pin caps no argument — `Add` takes the script's strings as they are
/// (`PhloxListenManager.cs` 231–308) — so this is Ferroan's resource bound,
/// set at the outbound object-chat limit: the object-chat text a filter can
/// match is cut to `script.chat-bytes` (Phlox `CapChatBytes`,
/// `LSLSystemAPI.cs` 1563–1582 at Pin10), and a longer filter can never match
/// it. The tie is compile-time: `ferroan-scene`'s `OBJECT_SAY_BYTES` — the cut
/// that reports `script.chat-bytes` — asserts equality with this constant in
/// its `frame.rs`, so the two cannot drift.
///
/// `llRegionSay` (Q365) is the one wired source that is not cut here. It takes
/// `CapCharacters` (`LSLSystemAPI.cs` 1585–1591 at Pin10), which cuts 1024
/// UTF-16 code units and bounds no byte count, so a region-say line reaches
/// [`LISTEN_TEXT_BYTES`] at up to 3072 bytes and an exact message filter
/// cannot hold it: the registration that hears such a line is the one with an
/// empty message filter, the shape `RsoListenScript` registers and Q365's
/// recording replays. Moving this bound with the text bound is a separate
/// choice and it stays at the object-chat cut.
pub const LISTEN_FILTER_BYTES: usize = 1024;

/// UTF-8 bytes one delivered speaker name or message may hold. The pin's
/// `PostListenEvent` copies the scene's text with no cap
/// (`PhloxListenManager.cs` 751–789 at Pin10, the copy at 762–768), and
/// delivery makes a fresh owned copy of each for every matching registration, so
/// this is Ferroan's own
/// resource bound on those copies: it is checked once, before them, and a line
/// past it is dropped with a readout rather than copied.
///
/// Its value is the densest legal line a wired source can speak, and not the
/// object-chat cut. `llRegionSay` cuts its text with `CapCharacters`
/// (`LSLSystemAPI.cs` 1585–1591 at Pin10), `MaxRegionSayCharacters` 1024 UTF-16
/// code units (:1564), and bounds no byte count; a code unit outside the
/// surrogate range encodes to three UTF-8 bytes, so the densest line it leaves
/// is 1024 × 3 = 3072 bytes — 1024 BMP characters, none of them a surrogate
/// pair, which is four bytes for two units and therefore less dense. A bound
/// at the object-chat cut's 1024 bytes would drop that legal line before the
/// channel walk and post no registration for it, while the pin delivers it.
/// Object chat's `script.chat-bytes` cut sits inside 3072 and needs no case of
/// its own. The tie is compile-time: `ferroan-scene`'s `REGION_SAY_CHARACTERS`
/// asserts `* 3 ==` this constant in its `frame.rs`.
pub const LISTEN_TEXT_BYTES: usize = 3072;

/// `ChatTypeEnum.Whisper`: the whisper range applies.
pub const CHAT_WHISPER: u8 = 0;
/// `ChatTypeEnum.Say`: the say range applies.
pub const CHAT_SAY: u8 = 1;
/// `ChatTypeEnum.Shout`: the shout range applies.
pub const CHAT_SHOUT: u8 = 2;
/// `ChatTypeEnum.Region`: no range; every listen on the channel hears it.
pub const CHAT_REGION: u8 = 7;
/// `ChatTypeEnum.Owner` (`llOwnerSay`, Q365): reaches no listen, because the
/// pin never calls `DeliverChat` for it. `LSLSystemAPI.cs` 1594-1605 at Pin10
/// sends the owner's client the packet itself and calls nothing else but
/// `ChatSleep`, so `Scene.SimChat` never runs and
/// `PhloxEngine.OnChatFromWorld` 1042-1046 never hears it. A delivery that
/// reached this manager with the type would meet `DeliverChat`'s `default`
/// arm (508), which returns; the type is here so the row can name it.
pub const CHAT_OWNER: u8 = 8;
/// `ChatTypeEnum.Direct` (`llRegionSayTo`, Q365): an addressed chat. Phlox
/// delivers it to the destination prim's listens, or to the listens in the
/// destination avatar's attachments (`PhloxListenManager.cs` 540–558,
/// `DestIdMatches` 589–596), and to no listen elsewhere in the region: the
/// type carries no range (506-508), so the destination is the only filter.
pub const CHAT_DIRECT: u8 = 9;

/// The most listens one script may hold with no
/// `[LL-Functions] max_listens_per_script`: SL's 65, and the core
/// `WorldCommModule`'s default (`m_maxhandles`). The shipped ini sets 64.
pub const DEFAULT_MAX_LISTENS_PER_SCRIPT: i64 = 65;
/// The most listens all of one region's scripts may hold with no
/// `[LL-Functions] max_listens_per_region`: `WorldCommModule`'s default
/// (`m_maxlisteners`). The shipped ini sets the same.
pub const DEFAULT_MAX_LISTENS_PER_REGION: i64 = 1000;
/// The listen events per second one script may receive with no
/// `[InWorldz.Phlox] MaxListenEventsPerSecond`. The key ships commented, so
/// 20 stands. 0 or below delivers them all.
pub const DEFAULT_MAX_LISTEN_EVENTS_PER_SECOND: i64 = 20;
/// The default `[Chat] whisper_distance`.
pub const DEFAULT_WHISPER_DISTANCE: i64 = 10;
/// The default `[Chat] say_distance`.
pub const DEFAULT_SAY_DISTANCE: i64 = 20;
/// The default `[Chat] shout_distance`.
pub const DEFAULT_SHOUT_DISTANCE: i64 = 100;

/// The caps and ranges a [`ListenManager`] carries, as `ReadListenCaps` and
/// the `[Chat]` keys give them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenLimits {
    /// `[LL-Functions] max_listens_per_script`. Below 1 means no limit,
    /// normalised to 2,147,483,647 — the reference's signed maximum, the
    /// domain the handle lives in — and a larger value clamps to it.
    pub max_listens_per_script: i64,
    /// `[LL-Functions] max_listens_per_region`. Below 1 means no limit,
    /// normalised the same way, and a region cap below the script cap is
    /// raised to it.
    pub max_listens_per_region: i64,
    /// `[InWorldz.Phlox] MaxListenEventsPerSecond`. 0 or below delivers them
    /// all.
    pub max_listen_events_per_second: i64,
    /// `[Chat] whisper_distance`.
    pub whisper_distance: i64,
    /// `[Chat] say_distance`.
    pub say_distance: i64,
    /// `[Chat] shout_distance`.
    pub shout_distance: i64,
}

impl Default for ListenLimits {
    /// The code defaults: 65 per script, 1000 per region, 20 a second, and
    /// the `[Chat]` distances 10, 20 and 100. The shipped region overrides
    /// the script cap to 64 (`RegionServerDefaults.ini` 2184).
    fn default() -> Self {
        Self {
            max_listens_per_script: DEFAULT_MAX_LISTENS_PER_SCRIPT,
            max_listens_per_region: DEFAULT_MAX_LISTENS_PER_REGION,
            max_listen_events_per_second: DEFAULT_MAX_LISTEN_EVENTS_PER_SECOND,
            whisper_distance: DEFAULT_WHISPER_DISTANCE,
            say_distance: DEFAULT_SAY_DISTANCE,
            shout_distance: DEFAULT_SHOUT_DISTANCE,
        }
    }
}

/// One line of chat as `DeliverChat` takes it: the type, the channel, the
/// speaker and the message. `speaker_position` is where the chat says it was
/// spoken from; a ranged chat re-reads the speaker's position through the
/// resolver when the source knows the speaker.
#[derive(Debug, Clone, Copy)]
pub struct Chat<'a> {
    /// A `ChatTypeEnum` value: [`CHAT_WHISPER`], [`CHAT_SAY`], [`CHAT_SHOUT`],
    /// [`CHAT_REGION`], [`CHAT_DIRECT`] or [`CHAT_OWNER`]. Every other value
    /// reaches no listen, as Phlox's `default: return` (508) does;
    /// [`CHAT_OWNER`] reaches none because the pin never calls `DeliverChat`
    /// for an owner say at all (`LSLSystemAPI.cs` 1594-1605 at Pin10).
    pub kind: u8,
    pub channel: i32,
    pub speaker_name: &'a str,
    pub speaker_key: Uuid,
    pub message: &'a str,
    pub speaker_position: [f32; 3],
    /// `llRegionSayTo`'s destination, nil for every other chat (Q365).
    /// `DeliverChat`'s `destId` (`PhloxListenManager.cs` 485-486 at Pin10):
    /// an addressed chat carries no range (506-508) and only a destination
    /// that matches a listen's host hears it (540-558, `DestIdMatches`
    /// 589-596).
    pub destination: Uuid,
}

/// What a listening prim is, as an addressed chat's destination filter needs
/// to know (Q365).
///
/// The pin resolves a listen's host from the scene on every delivery
/// (`PhloxListenManager.cs` 544-556 at Pin10): `GetSceneObjectPart` first, and
/// `GetScenePresence` for a key that is no part — "a listen's host is its prim,
/// or for botListen the bot's avatar". `DestIdMatches` (589-596) then reads two
/// facts off the part, its group's `IsAttachment` and its `OwnerID`. A key that
/// is neither is not heard (553), which is what [`ListenHosts::none`] answers
/// and what the region answers until the scene-backed resolver lands with
/// `llListen` (Q366, [D-Q364-chat-resolver-poses]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenHost {
    /// A scene part. `attachment` is its group's `IsAttachment` and `owner`
    /// its `OwnerID` — an attachment's the avatar it is worn by, which is the
    /// id `llRegionSayTo` is addressed to when an attachment is to hear it.
    Part { attachment: bool, owner: Uuid },
    /// An avatar presence rather than a part: the pin's bot-listen fallback,
    /// heard only when the destination is that very avatar (554).
    Agent,
}

/// One matched listen, as `PostListenEvent` builds it: the four arguments
/// the `listen` handler takes, and the script that holds the listen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenEvent {
    /// The listening script's item.
    pub item: Uuid,
    pub channel: i32,
    /// The speaker's name.
    pub name: String,
    /// The speaker's key, as the handler's `key id` argument.
    pub key: String,
    pub message: String,
}

/// Where matched listen events go. Phlox posts each to the scheduler, which
/// queues it for the listening script under the manager's lock; a listen
/// removed before the post lands is not posted, and that check comes with
/// removal (P4.11, P4.F3.3). `listen` is not an overflow event, so it counts
/// toward the script's 64. [`ListenRouter`] implements this over the script
/// thread; P4.F3.1 (Q364) extends it over the builtins' chat.
pub trait ListenSink {
    /// Queue one matched listen for the script that holds it.
    fn post(&mut self, event: ListenEvent);
}

/// One registered listen. Mirrors the LSL `llListen()` parameters plus the
/// prim identity delivery needs; the script's item is the key of the map the
/// manager holds them in. The saved record, the regex bitfield and the
/// removed flag come with P4.13c, P4.F3.3 and P4.11.
#[derive(Debug, Clone)]
struct ListenEntry {
    handle: i32,
    host: Uuid,
    channel: i32,
    name: String,
    key: Uuid,
    msg: String,
    /// Always true until `llListenControl` (P4.F3.3) arrives; the chain
    /// checks it as Phlox's does.
    active: bool,
}

/// The region's listens: `PhloxListenManager`. One manager belongs to one
/// owner. Phlox's lock is the caller's thread discipline here: `add` and
/// `deliver_chat` run on the thread that owns the manager. The
/// [`ListenRouter`] below is the owner's unit: it is `Send` so the
/// channel-0 object say path can move it to the script thread under
/// [D6](../../docs/DECISIONS.md), and it stays single-owner and not `Sync`.
/// P4.F3.1 (Q364) extends it over the full chat builtins.
pub struct ListenManager {
    limits: ListenLimits,
    per_script: usize,
    per_region: usize,
    /// All listens, keyed by (item, handle) for the caps and the reuse rule,
    /// and by channel for delivery: a line of chat looks only at the listens
    /// on its channel instead of every listen in the region.
    by_item: HashMap<Uuid, HashMap<i32, ListenEntry>>,
    by_channel: HashMap<i32, Vec<(Uuid, i32)>>,
    /// A script's listen delivery count in the current one-second window.
    rate_tracker: HashMap<Uuid, (i64, i64)>,
    /// Every listen this manager's scripts hold in the region, active or
    /// switched off, for the per-region cap.
    listen_count: usize,
    /// Listen events the rate cap has dropped.
    dropped: u64,
    /// The wall-clock second the rate cap counts in. `Send` so the
    /// [`ListenRouter`] can carry the manager to the script thread; the
    /// closure itself stays on the one owner.
    current_second: Box<dyn Fn() -> i64 + Send>,
}

impl ListenManager {
    /// A manager with the caps and ranges given, as Phlox's constructor takes
    /// them: a cap below 1 means no limit, normalised to the reference's
    /// signed maximum 2,147,483,647 — the domain the signed handle lives in
    /// (`PhloxListenManager.cs` 169–171, 205–208) — and a region cap below
    /// the script cap is raised to it. [`ListenLimits::default`] is the code
    /// defaults; the shipped region passes 64, 1000, 20 and the 10, 20, 100
    /// ranges.
    pub fn new(limits: ListenLimits) -> Self {
        let per_script = cap(limits.max_listens_per_script);
        let per_region = cap(limits.max_listens_per_region).max(per_script);
        Self {
            limits,
            per_script: per_script as usize,
            per_region: per_region as usize,
            by_item: HashMap::new(),
            by_channel: HashMap::new(),
            rate_tracker: HashMap::new(),
            listen_count: 0,
            dropped: 0,
            current_second: Box::new(system_second),
        }
    }

    /// `Add`: register one listen and hand back its handle, the lowest
    /// integer at least 1 this script does not hold (0 is never a handle). An
    /// active listen of this script already holding the same channel, host,
    /// key and ordinal-equal name and message returns its handle; one
    /// switched off with `llListenControl` is not reused. -1 when a cap or
    /// the text bound refuses, with no script error and no shout.
    pub fn add(
        &mut self,
        item: Uuid,
        host: Uuid,
        channel: i32,
        name: &str,
        key: Uuid,
        msg: &str,
    ) -> i32 {
        // The text bound: the pin caps no filter argument, and every
        // registration compares and copies them. Ferroan bounds both before
        // either, and refuses a longer filter with -1 like a full cap; the
        // readout's observed value is the bytes that would have been stored.
        let filter_cap = u64::try_from(LISTEN_FILTER_BYTES).unwrap_or(u64::MAX);
        let name_bytes = u64::try_from(name.len()).unwrap_or(u64::MAX);
        let msg_bytes = u64::try_from(msg.len()).unwrap_or(u64::MAX);
        if name_bytes > filter_cap || msg_bytes > filter_cap {
            refuse(
                SCRIPT_LISTEN_FILTER_BYTES,
                Kind::Hard,
                filter_cap,
                name_bytes.max(msg_bytes),
                "script listen",
            );
            return -1;
        }
        // Halcyon's AddListener reuse rule: same filter settings, same handle.
        if let Some(handle) = self
            .by_item
            .get(&item)
            .and_then(|by_handle| {
                by_handle.values().find(|held| {
                    held.active
                        && held.channel == channel
                        && held.host == host
                        && held.key == key
                        && held.name == name
                        && held.msg == msg
                })
            })
            .map(|held| held.handle)
        {
            return handle;
        }
        // The per-script cap counts every listen the script holds, active or
        // switched off.
        if let Some(existing) = self.by_item.get(&item)
            && existing.len() >= self.per_script
        {
            refuse(
                SCRIPT_LISTEN_PER_SCRIPT,
                Kind::Hard,
                u64::try_from(self.per_script).unwrap_or(u64::MAX),
                u64::try_from(existing.len())
                    .unwrap_or(u64::MAX)
                    .saturating_add(1),
                "script listen",
            );
            return -1;
        }
        // WorldCommModule.Listen: `if (m_curlisteners < m_maxlisteners)`,
        // after the reuse check; -1 otherwise.
        if self.listen_count >= self.per_region {
            refuse(
                SCRIPT_LISTEN_PER_REGION,
                Kind::Hard,
                u64::try_from(self.per_region).unwrap_or(u64::MAX),
                u64::try_from(self.listen_count)
                    .unwrap_or(u64::MAX)
                    .saturating_add(1),
                "script listen",
            );
            return -1;
        }
        // Each script numbers its own listens: the lowest handle at least 1
        // it does not hold, as the core WorldCommModule's ListenerManager
        // .GetNewHandle and Halcyon's do (PhloxListenManager.cs 272–276).
        // The handle is signed, and the cap normalisation keeps an
        // unlimited cap inside that domain; a script holding every handle
        // of the domain is refused like a full cap, and the scan never
        // increments past the boundary.
        let handle = match next_free_handle(1, |candidate| {
            self.by_item
                .get(&item)
                .is_some_and(|held| held.contains_key(&candidate))
        }) {
            Some(handle) => handle,
            // Unreachable while the per-script cap normalises to i32::MAX:
            // the cap check above refuses once the script holds that many,
            // so the scan always finds a free handle below it. The
            // boundary is checked anyway, so the increment cannot leave
            // the signed domain.
            None => {
                let maximum = u64::try_from(i32::MAX).unwrap_or(u64::MAX);
                refuse(
                    SCRIPT_LISTEN_PER_SCRIPT,
                    Kind::Hard,
                    maximum,
                    maximum + 1,
                    "script listen",
                );
                return -1;
            }
        };
        self.by_item.entry(item).or_default().insert(
            handle,
            ListenEntry {
                handle,
                host,
                channel,
                name: name.to_owned(),
                key,
                msg: msg.to_owned(),
                active: true,
            },
        );
        self.by_channel
            .entry(channel)
            .or_default()
            .push((item, handle));
        self.listen_count += 1;
        handle
    }

    /// `DeliverChat`: evaluate every registered listen against one line of
    /// chat, and post the matches to their scripts through `sink`, in the
    /// channel index's order.
    ///
    /// `positions` answers where a key speaks and listens from - the prim's
    /// position, or for a worn attachment its avatar's, as `ChatPosition`
    /// does - and `None` when the source does not know the key. A key it does
    /// not know hears nothing ranged; a speaker it does know speaks from the
    /// position it answers, over the chat's own.
    ///
    /// `hosts` answers what a key's listen host is, and only an addressed chat
    /// (`llRegionSayTo`'s, Q365) asks it: the pin runs the host lookup for a
    /// chat that is addressed even though an addressed chat carries no range
    /// (`PhloxListenManager.cs` 540 at Pin10, `if (ranged || destId !=
    /// UUID.Zero)`), and `DestIdMatches` (589-596) reads the part's attachment
    /// flag and owner off it. A key `hosts` does not know is not heard, the
    /// pin's `continue` at 553.
    pub fn deliver_chat(
        &mut self,
        chat: &Chat<'_>,
        positions: &dyn Fn(Uuid) -> Option<[f32; 3]>,
        hosts: &dyn Fn(Uuid) -> Option<ListenHost>,
        sink: &mut dyn ListenSink,
    ) {
        let (range, ranged) = match chat.kind {
            CHAT_WHISPER => (self.limits.whisper_distance as f32, true),
            CHAT_SAY => (self.limits.say_distance as f32, true),
            CHAT_SHOUT => (self.limits.shout_distance as f32, true),
            // Region reaches the whole region: Phlox gives it an unlimited
            // range, and YEngine's squared ranges deliver it with no
            // distance test.
            CHAT_REGION => (0.0, false),
            // Direct (`llRegionSayTo`, Q365) also reaches the whole region —
            // the pin gives it positive infinity too (506-507) — and its
            // destination is the only filter, applied per candidate below
            // (540-558).
            CHAT_DIRECT => (0.0, false),
            // Every other ChatTypeEnum reaches no listen, the pin's
            // `default: return` (508). `CHAT_OWNER` is one: the pin never
            // calls `DeliverChat` for an owner say, and a delivery that did
            // would meet this arm.
            _ => return,
        };
        // An addressed chat is `llRegionSayTo`'s and carries its destination.
        // The pin refuses a key that does not parse or is `NULL_KEY` before it
        // calls `DeliverChat` (`LSLSystemAPI.cs` 1649 at Pin10), so a Direct
        // line with no destination is a caller that did not supply one: it
        // reaches no listen here rather than the whole region, the fail-closed
        // side of a case the pin cannot produce.
        if chat.kind == CHAT_DIRECT && chat.destination.is_nil() {
            return;
        }
        // The addressed test, as the pin's: every one of its three reads
        // tests `destId != UUID.Zero` (540, 547 and 554).
        let addressed = !chat.destination.is_nil();
        // The delivered-text bound: the pin's PostListenEvent copies the
        // speaker name and message as the scene holds them, with no cap
        // (751–789), and delivery makes a fresh owned copy of each for every
        // matching registration. Ferroan bounds the name and the message
        // once, before the copies, and drops a longer line with a readout
        // rather than copy it. The bound is the densest legal line a wired
        // source can speak — `llRegionSay`'s 1024 UTF-16 code units at three
        // UTF-8 bytes each, 3072 — so a line that reaches it is a caller past
        // every source's cut and not a legal region say the pin would deliver.
        let text_cap = u64::try_from(LISTEN_TEXT_BYTES).unwrap_or(u64::MAX);
        let name_bytes = u64::try_from(chat.speaker_name.len()).unwrap_or(u64::MAX);
        let message_bytes = u64::try_from(chat.message.len()).unwrap_or(u64::MAX);
        if name_bytes > text_cap || message_bytes > text_cap {
            drop_bound(
                SCRIPT_LISTEN_TEXT_BYTES,
                Kind::Hard,
                text_cap,
                name_bytes.max(message_bytes),
                "script listen",
            );
            return;
        }
        // Where the speaker is now: the source knows the speaker, so the
        // scene's position replaces the chat's own, as DeliverChat re-reads
        // it for a ranged chat.
        let mut speaker_position = chat.speaker_position;
        if ranged && let Some(position) = positions(chat.speaker_key) {
            speaker_position = position;
        }
        let range_sq = range * range;
        // A snapshot so delivery does not hold the index, as Phlox's does.
        let candidates: Vec<(Uuid, i32)> = self
            .by_channel
            .get(&chat.channel)
            .cloned()
            .unwrap_or_default();
        for (item, handle) in candidates {
            // The chain, in the order Phlox applies it: active, channel, the
            // speaker's prim, the host block — the destination when the chat
            // is addressed, then the distance when ranged — then name, key and
            // message. The entry borrow ends before the rate check.
            let matched = self
                .by_item
                .get(&item)
                .and_then(|by_handle| by_handle.get(&handle))
                .is_some_and(|entry| {
                    entry.active
                        && entry.channel == chat.channel
                        // A prim does not hear its own chat.
                        && entry.host != chat.speaker_key
                        // An addressed chat's destination filter, ahead of
                        // the distance the pin also skips for it (540-558):
                        // `DestIdMatches` (589-596) answers the destination
                        // prim's own listens, or the listens in an attachment
                        // whose owner is the destination, and a host the scene
                        // resolves to neither a part nor a presence is not
                        // heard (553). The sender is already gone here — a
                        // prim does not hear its own chat, including when the
                        // destination is that prim (538).
                        && (!addressed
                            || hosts(entry.host).is_some_and(|host| match host {
                                ListenHost::Agent => entry.host == chat.destination,
                                ListenHost::Part { attachment, owner } => {
                                    entry.host == chat.destination
                                        || (attachment && owner == chat.destination)
                                }
                            }))
                        && (!ranged
                            || positions(entry.host).is_some_and(|host_position| {
                                // The exact range is outside it: a speaker
                                // exactly at the range is not heard.
                                distance_squared(host_position, speaker_position) < range_sq
                            }))
                        // The name filter (empty = wildcard), ordinal-exact.
                        && (entry.name.is_empty() || entry.name == chat.speaker_name)
                        // The key filter (the zero key = wildcard).
                        && (entry.key.is_nil() || entry.key == chat.speaker_key)
                        // The message filter (empty = wildcard).
                        && (entry.msg.is_empty() || entry.msg == chat.message)
                });
            if !matched {
                continue;
            }
            // Rate limit: drop if this script has received too many listens
            // this second.
            if self.is_rate_limited(item) {
                continue;
            }
            // Match — build and queue the event (PostListenEvent): the four
            // arguments the VM hands the handler.
            sink.post(ListenEvent {
                item,
                channel: chat.channel,
                name: chat.speaker_name.to_owned(),
                key: chat.speaker_key.to_string(),
                message: chat.message.to_owned(),
            });
        }
    }

    /// How many listens this manager's scripts hold in the region.
    pub fn listen_count(&self) -> usize {
        self.listen_count
    }

    /// Listen events the rate cap has dropped.
    pub fn dropped_listen_events(&self) -> u64 {
        self.dropped
    }

    /// The wall-clock second the rate cap counts in. Phlox's seam is
    /// internal, "a test sets its own"; the replay pins it so a burst meets
    /// one second however long the run takes. The default is the system
    /// clock.
    pub fn set_current_second<F>(&mut self, current_second: F)
    where
        F: Fn() -> i64 + Send + 'static,
    {
        self.current_second = Box::new(current_second);
    }

    /// `IsRateLimited`: the count for one script in the current one-second
    /// window. True when the cap refuses the event; the refusal is counted
    /// and reported.
    fn is_rate_limited(&mut self, item: Uuid) -> bool {
        let cap = self.limits.max_listen_events_per_second;
        if cap <= 0 {
            return false;
        }
        let now = (self.current_second)();
        if let Some((held, window)) = self.rate_tracker.get(&item).copied()
            && window == now
        {
            if held < cap {
                self.rate_tracker.insert(item, (held + 1, now));
                return false;
            }
            self.dropped = self.dropped.saturating_add(1);
            drop_bound(
                SCRIPT_LISTEN_RATE,
                Kind::Hard,
                u64::try_from(cap).unwrap_or(u64::MAX),
                u64::try_from(held).unwrap_or(u64::MAX).saturating_add(1),
                "script listen",
            );
            return true;
        }
        // A new second: the count starts again.
        self.rate_tracker.insert(item, (1, now));
        false
    }
}

/// The region's listen wiring: a region-owned [`ListenManager`] and the
/// per-script [`EventQueue`] a delivered listen posts to. One owner, on the
/// script thread under [D6](../../docs/DECISIONS.md): the channel-0 object
/// say path (`deliver_script_say` in `ferroan-client`) moves the router
/// there once, and the script thread delivers and takes. The queues are the
/// P4.2 ones: `listen` is not an overflow event, so it counts toward the
/// script's 64, and a drop reports through `script.event-queue`. The
/// contents wait behind the queue entries, as the pin's queue holds the
/// posted event, and a take moves them with it. P4.F3.1 (Q364) extends this
/// over the builtins' chat and the scene's positions, including the
/// worn-attachment fold.
pub struct ListenRouter {
    manager: ListenManager,
    /// The queues the delivered listens post to, per listening script item.
    queues: HashMap<Uuid, EventQueue>,
    /// The matched listens behind the queues, per item: the four arguments
    /// the `listen` handler takes, in queue order.
    pending: HashMap<Uuid, VecDeque<ListenEvent>>,
}

impl ListenRouter {
    /// A router with the caps and ranges given, as [`ListenManager::new`]
    /// takes them: the shipped region passes 64, 1000, 20 and the 10, 20,
    /// 100 ranges.
    pub fn new(limits: ListenLimits) -> Self {
        Self {
            manager: ListenManager::new(limits),
            queues: HashMap::new(),
            pending: HashMap::new(),
        }
    }

    /// The region's manager: the caps, the counts and the rate window.
    pub fn manager(&mut self) -> &mut ListenManager {
        &mut self.manager
    }

    /// Register one listen for a script, as [`ListenManager::add`] does: the
    /// handle, or -1 at a cap or over the text bound.
    pub fn add(
        &mut self,
        item: Uuid,
        host: Uuid,
        channel: i32,
        name: &str,
        key: Uuid,
        msg: &str,
    ) -> i32 {
        self.manager.add(item, host, channel, name, key, msg)
    }

    /// Deliver one line of object chat — the channel-0 say path's text —
    /// through the manager with this router as the sink. The kind is
    /// [`CHAT_SAY`]: object chat is a say. The whisper and shout builtins
    /// (Q364) use [`deliver_object_chat`](Self::deliver_object_chat) with
    /// their own kind, and Q365's three use it with [`CHAT_REGION`],
    /// [`CHAT_DIRECT`] and [`CHAT_OWNER`]. A say is never addressed, so the
    /// destination is nil and the host resolver is never asked: Q365's
    /// `deliver_chat` consults `hosts` only for an addressed chat.
    pub fn deliver_object_say(
        &mut self,
        source: Uuid,
        channel: i32,
        name: &str,
        message: &str,
        position: [f32; 3],
        positions: &dyn Fn(Uuid) -> Option<[f32; 3]>,
    ) {
        self.deliver_object_chat(
            CHAT_SAY,
            source,
            channel,
            name,
            message,
            position,
            Uuid::nil(),
            positions,
            &|_| None,
        );
    }

    /// Deliver one line of typed object chat through the manager with this
    /// router as the sink (Q364): `kind` is a `ChatTypeEnum` value —
    /// [`CHAT_WHISPER`], [`CHAT_SAY`], [`CHAT_SHOUT`], [`CHAT_REGION`],
    /// [`CHAT_DIRECT`] or [`CHAT_OWNER`] — and fixes the range
    /// [`ListenManager::deliver_chat`] applies (10, 20 and 100 metres; a
    /// speaker exactly at the range is not heard; region and direct none, the
    /// whole region; owner none at all). Q365 adds [`CHAT_REGION`], which
    /// `llRegionSay` speaks, and [`CHAT_DIRECT`] with `destination`, which
    /// `llRegionSayTo` addresses. The two cuts are not the same width: object
    /// chat arrives cut to `script.chat-bytes`, as the pin's `CapChatBytes`
    /// does, and a listener and a viewer's packet carry that one text alike,
    /// while `llRegionSay` arrives cut in `CapCharacters`' code units and can
    /// carry up to [`LISTEN_TEXT_BYTES`] of it, which the listener hears in full
    /// and the viewer's packet field shortens again.
    #[allow(clippy::too_many_arguments)]
    pub fn deliver_object_chat(
        &mut self,
        kind: u8,
        source: Uuid,
        channel: i32,
        name: &str,
        message: &str,
        position: [f32; 3],
        destination: Uuid,
        positions: &dyn Fn(Uuid) -> Option<[f32; 3]>,
        hosts: &dyn Fn(Uuid) -> Option<ListenHost>,
    ) {
        let chat = Chat {
            kind,
            channel,
            speaker_name: name,
            speaker_key: source,
            message,
            speaker_position: position,
            destination,
        };
        let mut sink = RouterSink {
            queues: &mut self.queues,
            pending: &mut self.pending,
        };
        self.manager
            .deliver_chat(&chat, positions, hosts, &mut sink);
    }

    /// The listening script's next queued listen, with its four arguments,
    /// or `None` when its queue is empty. A take moves the contents with
    /// the queue entry, as a queue pop frees the slot.
    pub fn take(&mut self, item: Uuid) -> Option<ListenEvent> {
        let queue = self.queues.get_mut(&item)?;
        queue.pop()?;
        self.pending.get_mut(&item)?.pop_front()
    }

    /// How many events the script's queue holds.
    pub fn queue_len(&self, item: Uuid) -> usize {
        self.queues.get(&item).map_or(0, EventQueue::len)
    }
}

/// The router's sink: the queues and the pending contents, borrowed apart
/// so `deliver_object_say` can hold the manager and the sink at once.
struct RouterSink<'a> {
    queues: &'a mut HashMap<Uuid, EventQueue>,
    pending: &'a mut HashMap<Uuid, VecDeque<ListenEvent>>,
}

impl ListenSink for RouterSink<'_> {
    fn post(&mut self, event: ListenEvent) {
        // `listen` is not an overflow event: it counts toward the
        // script's 64, and the queue reports a drop. The contents wait
        // with the queue entry only when it queued.
        let queue = self.queues.entry(event.item).or_default();
        if queue.push(PostedEvent::new(Posted::Ordinary)) {
            self.pending.entry(event.item).or_default().push_back(event);
        }
    }
}

/// A cap as the constructor normalises it: below 1 means no limit, the
/// reference's signed maximum (`PhloxListenManager.cs` 169–171 and
/// 205–208), and a larger positive value clamps to the same maximum —
/// the handle a registration gets is signed, and the reference's config
/// reader cannot represent a cap beyond it.
fn cap(value: i64) -> i32 {
    if value < 1 {
        i32::MAX
    } else {
        i32::try_from(value).unwrap_or(i32::MAX)
    }
}

/// The lowest handle at least 1 a script does not hold, or `None` when
/// every handle of the signed domain is held: the increment would leave
/// the domain the cap normalisation keeps registration in. The pin's scan
/// (`PhloxListenManager.cs` 272–276) cannot reach that point, because the
/// cap it checks first is the same domain; Ferroan checks the boundary
/// itself instead of trusting the order.
fn next_free_handle(mut handle: i32, held: impl Fn(i32) -> bool) -> Option<i32> {
    while held(handle) {
        handle = handle.checked_add(1)?;
    }
    Some(handle)
}

/// `Vector3.DistanceSquared`, in the same float arithmetic.
fn distance_squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    dx * dx + dy * dy + dz * dz
}

/// The system clock's second, the rate cap's default window.
fn system_second() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::events::{EventQueue, Posted, PostedEvent};

    use super::*;

    /// One order probe's registration, as the engine holds it for the handle
    /// `osListenRegex` returned: the channel, the name and message filters, the
    /// key filter and the `osListenRegex` bitfield.
    #[derive(Clone)]
    struct OrderListen {
        role: String,
        channel: i64,
        name: String,
        key: String,
        msg: String,
        bits: i64,
        handle: i64,
    }

    /// One order probe's speaker: its prim, where it stands and what it is
    /// named, which is what the name check compares.
    #[derive(Clone)]
    struct OrderSpeaker {
        role: String,
        id: String,
        at: [f64; 3],
        name: String,
    }

    /// One order probe's stage: the handle its registration returned, what the
    /// manager says the listener is now, and the notices that stage shouted.
    #[derive(Clone)]
    struct OrderStage {
        role: String,
        handle: i64,
        state: String,
        notices: i64,
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn unhex(text: &str) -> String {
        let bytes: Vec<u8> = text
            .as_bytes()
            .chunks(2)
            .map(|pair| {
                let digit = |c: u8| match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    _ => panic!("not hex: {}", String::from_utf8_lossy(pair)),
                };
                (digit(pair[0]) << 4) | digit(pair[1])
            })
            .collect();
        String::from_utf8(bytes).expect("the recording's hex is UTF-8")
    }

    /// A position triple as the recording writes it (`12.5 40 23`).
    fn position(words: &[&str]) -> [f64; 3] {
        let mut parts = words.iter();
        let mut value = || {
            parts
                .next()
                .and_then(|word| word.parse::<f64>().ok())
                .unwrap_or_else(|| panic!("not a position: {words:?}"))
        };
        [value(), value(), value()]
    }

    fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
        let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    /// One participant the run places: the listener, a speaker, the rate
    /// listener or the burst prim.
    struct Placed {
        name: String,
        id: Uuid,
        at: [f64; 3],
    }

    impl Placed {
        /// The position as the manager measures with: the run places its
        /// prims at values `f32` holds exactly.
        fn position(&self) -> [f32; 3] {
            [self.at[0] as f32, self.at[1] as f32, self.at[2] as f32]
        }
    }

    /// One chat line: the speaker, the channel and the message, as the scene
    /// carried it.
    struct ChatLine {
        speaker: String,
        channel: i32,
        message: String,
    }

    /// One listen line: what Phlox posted to the listener, the four arguments
    /// the VM hands the handler.
    #[derive(PartialEq, Debug)]
    struct Heard {
        channel: i32,
        name: String,
        key: String,
        message: String,
    }

    /// `fixtures/script-oracle/listens.txt`, parsed once for both tests.
    struct Recording {
        engine: String,
        script_hash: String,
        caps: (i64, i64, i64),
        /// The rate window the harness pinned the manager's seam to. The
        /// recording carries the value, so the replay reads it from the
        /// capture instead of choosing its own.
        rate_window: i64,
        ranges: (i64, i64, i64),
        listener: Placed,
        speakers: Vec<Placed>,
        ratee: Placed,
        burst: Placed,
        chats: Vec<ChatLine>,
        heard: Vec<Heard>,
        rate: (i64, i64, i64),
        /// The fill lines: the script's number, the listens it took, the
        /// refusals counted in the loop, and the 65th call's own return
        /// kept apart from the totals - the pin's ListenCapConfigTests
        /// check that return is -1.
        fills: Vec<(i64, i64, i64, i64)>,
        listens: String,
        queue: String,
        // The YEngine listener observation (the review's FIX 5): an actual YEngine
        // listener registered through the core WorldComm module heard the
        // just-inside say and missed the say at exactly the range.
        yscript_hash: String,
        ylistener: Placed,
        y_speakers: Vec<Placed>,
        y_chats: Vec<ChatLine>,
        y_heard: Vec<Heard>,
        // The distance probe's recording: the prims, the pin's timing case,
        // the chats it carried, the handles the registrations returned, what
        // each stage left the two probe listeners, and the notices they
        // shouted.
        probe_listener_at: Option<[f64; 3]>,
        probe_far_at: Option<[f64; 3]>,
        probe_near_at: Option<[f64; 3]>,
        probe_evil: Option<String>,
        probe_input: Option<String>,
        probe_chats: Vec<(String, i64, String)>,
        probe_handles: Option<(i64, i64)>,
        probe_far: Option<(i64, String, i64, String, i64)>,
        probe_near: Option<(i64, String, i64, String, i64)>,
        probe_notices: Vec<String>,
        // The name, key and message order probe's recording: the listener,
        // the exact name and the timing case, each probe's registration as
        // the engine holds it, its speaker, the line the scene carried, what
        // the listener is left with and the notices it shouted.
        order_listener_at: Option<[f64; 3]>,
        order_exact: Option<String>,
        order_evil: Option<String>,
        order_input: Option<String>,
        order_listens: Vec<OrderListen>,
        order_speakers: Vec<OrderSpeaker>,
        order_chats: Vec<(String, i64, String)>,
        order_stages: Vec<OrderStage>,
        order_notices: Vec<String>,
    }

    impl Recording {
        /// A speaker or the listener by name.
        fn participant(&self, name: &str) -> &Placed {
            if self.listener.name == name {
                return &self.listener;
            }
            self.speakers
                .iter()
                .find(|speaker| speaker.name == name)
                .unwrap_or_else(|| panic!("the recording has no {name}"))
        }
    }

    fn parse(text: &str) -> Recording {
        let mut engine = None;
        let mut script_hash = None;
        let mut caps = None;
        let mut rate_window = None;
        let mut ranges = None;
        let mut listener = None;
        let mut speakers: Vec<Placed> = Vec::new();
        let mut ratee = None;
        let mut burst = None;
        let mut chats: Vec<ChatLine> = Vec::new();
        let mut heard: Vec<Heard> = Vec::new();
        let mut rate = None;
        let mut fills: Vec<(i64, i64, i64, i64)> = Vec::new();
        let mut listens = None;
        let mut queue = None;
        // The YEngine listener observation (the review's FIX 5).
        let mut yscript_hash = None;
        let mut ylistener = None;
        let mut y_speakers: Vec<Placed> = Vec::new();
        let mut y_chats: Vec<ChatLine> = Vec::new();
        let mut y_heard: Vec<Heard> = Vec::new();
        // The order probe's recording: the prims, the pin's timing case, the
        // chats it carried, the handles the registrations returned, what each
        // stage left the two probe listeners, and the notices they shouted.
        let mut probe_listener_at = None;
        let mut probe_far_at = None;
        let mut probe_near_at = None;
        let mut probe_evil: Option<String> = None;
        let mut probe_input: Option<String> = None;
        let mut probe_chats: Vec<(String, i64, String)> = Vec::new();
        let mut probe_handles: Option<(i64, i64)> = None;
        let mut probe_far: Option<(i64, String, i64, String, i64)> = None;
        let mut probe_near: Option<(i64, String, i64, String, i64)> = None;
        let mut probe_notices: Vec<String> = Vec::new();
        // The name, key and message order probe's recording: the listener, the
        // exact name and the timing case, each probe's registration as the
        // engine holds it, its speaker, the line the scene carried, what the
        // listener is left with and the notices it shouted.
        let mut order_listener_at = None;
        let mut order_exact: Option<String> = None;
        let mut order_evil: Option<String> = None;
        let mut order_input: Option<String> = None;
        let mut order_listens: Vec<OrderListen> = Vec::new();
        let mut order_speakers: Vec<OrderSpeaker> = Vec::new();
        let mut order_chats: Vec<(String, i64, String)> = Vec::new();
        let mut order_stages: Vec<OrderStage> = Vec::new();
        let mut order_notices: Vec<String> = Vec::new();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", _] => {}
                ["engine", name] => engine = Some((*name).to_owned()),
                ["script", hash] => script_hash = Some((*hash).to_owned()),
                [
                    "caps",
                    "per-script",
                    per_script,
                    "per-region",
                    per_region,
                    "rate",
                    rate_cap,
                ] => {
                    caps = Some((
                        per_script.parse().unwrap(),
                        per_region.parse().unwrap(),
                        rate_cap.parse().unwrap(),
                    ));
                }
                ["rate-window", window] => rate_window = Some(window.parse().unwrap()),
                ["ranges", "whisper", whisper, "say", say, "shout", shout] => {
                    ranges = Some((
                        whisper.parse().unwrap(),
                        say.parse().unwrap(),
                        shout.parse().unwrap(),
                    ));
                }
                ["listener", name, id, "owner", _owner, "at", ..] => {
                    listener = Some(Placed {
                        name: (*name).to_owned(),
                        id: id.parse().unwrap(),
                        at: position(&words[6..]),
                    });
                }
                ["speaker", name, id, "at", ..] => speakers.push(Placed {
                    name: (*name).to_owned(),
                    id: id.parse().unwrap(),
                    at: position(&words[4..]),
                }),
                // The rate run's own prims; the rate line carries the result.
                ["ratee", name, id, "at", ..] => {
                    ratee = Some(Placed {
                        name: (*name).to_owned(),
                        id: id.parse().unwrap(),
                        at: position(&words[4..]),
                    })
                }
                ["burst", name, id, "at", ..] => {
                    burst = Some(Placed {
                        name: (*name).to_owned(),
                        id: id.parse().unwrap(),
                        at: position(&words[4..]),
                    })
                }
                ["chat", speaker, channel, hex] => chats.push(ChatLine {
                    speaker: (*speaker).to_owned(),
                    channel: channel.parse().unwrap(),
                    message: unhex(hex),
                }),
                ["listen", channel, name, key, hex] => heard.push(Heard {
                    channel: channel.parse().unwrap(),
                    name: (*name).to_owned(),
                    key: (*key).to_owned(),
                    message: unhex(hex),
                }),
                ["rate", sent, delivered, refused] => {
                    rate = Some((
                        sent.parse().unwrap(),
                        delivered.parse().unwrap(),
                        refused.parse().unwrap(),
                    ));
                }
                // The 65th call's own return, kept apart from the totals: the
                // pin's ListenCapConfigTests check it is -1, and a totals-only
                // line would also accept an earlier refusal with a 65th taken.
                ["fill", script, accepted, refused, over] => fills.push((
                    script.parse().unwrap(),
                    accepted.parse().unwrap(),
                    refused.parse().unwrap(),
                    over.parse().unwrap(),
                )),
                ["listens", total] => listens = Some((*total).to_owned()),
                ["queue", left] => queue = Some((*left).to_owned()),
                // The YEngine listener observation (the review's FIX 5).
                ["yscript", hash] => yscript_hash = Some((*hash).to_owned()),
                ["ylistener", name, id, "owner", _owner, "at", ..] => {
                    ylistener = Some(Placed {
                        name: (*name).to_owned(),
                        id: id.parse().unwrap(),
                        at: position(&words[6..]),
                    });
                }
                ["yspeaker", name, id, "at", ..] => y_speakers.push(Placed {
                    name: (*name).to_owned(),
                    id: id.parse().unwrap(),
                    at: position(&words[4..]),
                }),
                ["ychat", speaker, channel, hex] => y_chats.push(ChatLine {
                    speaker: (*speaker).to_owned(),
                    channel: channel.parse().unwrap(),
                    message: unhex(hex),
                }),
                ["yheard", channel, name, key, hex] => y_heard.push(Heard {
                    channel: channel.parse().unwrap(),
                    name: (*name).to_owned(),
                    key: (*key).to_owned(),
                    message: unhex(hex),
                }),
                // The order probe: the pin's own timing case (a name and a
                // message regex that time out) shows which checks the engine
                // reaches, from the side effects they leave.
                ["probe", "listener", _name, _id, "at", ..] => {
                    probe_listener_at = Some(position(&words[5..]));
                }
                ["probe", "speaker", "far", _id, "at", ..] => {
                    probe_far_at = Some(position(&words[5..]));
                }
                ["probe", "speaker", "near", _id, "at", ..] => {
                    probe_near_at = Some(position(&words[5..]));
                }
                ["probe", "evil", hex] => probe_evil = Some(unhex(hex)),
                ["probe", "input", hex] => probe_input = Some(unhex(hex)),
                ["probe", "chat", role, channel, hex] => {
                    probe_chats.push(((*role).to_owned(), channel.parse().unwrap(), unhex(hex)))
                }
                ["probe", "handles", message, name] => {
                    probe_handles = Some((message.parse().unwrap(), name.parse().unwrap()))
                }
                ["probe", "far", m, m_state, n, n_state, "notices", refused] => {
                    probe_far = Some((
                        m.parse().unwrap(),
                        (*m_state).to_owned(),
                        n.parse().unwrap(),
                        (*n_state).to_owned(),
                        refused.parse().unwrap(),
                    ))
                }
                ["probe", "near", m, m_state, n, n_state, "notices", refused] => {
                    probe_near = Some((
                        m.parse().unwrap(),
                        (*m_state).to_owned(),
                        n.parse().unwrap(),
                        (*n_state).to_owned(),
                        refused.parse().unwrap(),
                    ))
                }
                ["probe", "notice", hex] => probe_notices.push(unhex(hex)),
                // The name, key and message order probes. The registration
                // line carries what the engine holds for the handle the call
                // returned, so the pairing of a refusing check with a timing
                // regex is in the file and not only in the tool.
                ["order", "listener", _name, _id, "at", ..] => {
                    order_listener_at = Some(position(&words[5..]));
                }
                ["order", "exact", hex] => order_exact = Some(unhex(hex)),
                ["order", "evil", hex] => order_evil = Some(unhex(hex)),
                ["order", "input", hex] => order_input = Some(unhex(hex)),
                [
                    "order",
                    "listen",
                    role,
                    channel,
                    "name",
                    name,
                    "key",
                    key,
                    "msg",
                    msg,
                    "bits",
                    bits,
                    "handle",
                    handle,
                ] => order_listens.push(OrderListen {
                    role: (*role).to_owned(),
                    channel: channel.parse().unwrap(),
                    name: unhex(name),
                    key: (*key).to_owned(),
                    msg: unhex(msg),
                    bits: bits.parse().unwrap(),
                    handle: handle.parse().unwrap(),
                }),
                ["order", "speaker", role, id, "at", .., "name", name] => {
                    order_speakers.push(OrderSpeaker {
                        role: (*role).to_owned(),
                        id: (*id).to_owned(),
                        at: position(&words[5..words.len() - 2]),
                        name: unhex(name),
                    })
                }
                ["order", "chat", role, channel, hex] => {
                    order_chats.push(((*role).to_owned(), channel.parse().unwrap(), unhex(hex)))
                }
                ["order", role, handle, state, "notices", count] => order_stages.push(OrderStage {
                    role: (*role).to_owned(),
                    handle: handle.parse().unwrap(),
                    state: (*state).to_owned(),
                    notices: count.parse().unwrap(),
                }),
                ["order", "notice", hex] => order_notices.push(unhex(hex)),
                _ => panic!("unknown line in listens.txt: {line}"),
            }
        }
        Recording {
            engine: engine.expect("the recording has no engine"),
            script_hash: script_hash.expect("the recording has no script hash"),
            caps: caps.expect("the recording has no caps"),
            rate_window: rate_window.expect("the recording has no rate window"),
            ranges: ranges.expect("the recording has no ranges"),
            listener: listener.expect("the recording has no listener"),
            speakers,
            ratee: ratee.expect("the recording has no rate listener"),
            burst: burst.expect("the recording has no burst prim"),
            chats,
            heard,
            rate: rate.expect("the recording has no rate result"),
            fills,
            listens: listens.expect("the recording has no listen count"),
            queue: queue.expect("the recording has no queue result"),
            // The YEngine listener observation (the review's FIX 5).
            yscript_hash: yscript_hash.expect("the recording has no YEngine script hash"),
            ylistener: ylistener.expect("the recording has no YEngine listener"),
            y_speakers,
            y_chats,
            y_heard,
            // The order probes' recording: parsed above, asserted in the
            // match test below.
            probe_listener_at,
            probe_far_at,
            probe_near_at,
            probe_evil,
            probe_input,
            probe_chats,
            probe_handles,
            probe_far,
            probe_near,
            probe_notices,
            order_listener_at,
            order_exact,
            order_evil,
            order_input,
            order_listens,
            order_speakers,
            order_chats,
            order_stages,
            order_notices,
        }
    }

    /// The digest and the script hash that tie a test's file to the run the
    /// recording carries.
    fn recorded_run(listens: &str) -> Recording {
        let digest = include_str!("../../../fixtures/script-oracle/listens.sha256");
        let script = include_str!("../../../fixtures/script-oracle/listens.lsl");
        let yscript = include_str!("../../../fixtures/script-oracle/ylistens.lsl");
        // The digest is this set's own (`listens.sha256`, written by the
        // oracle beside the recording, Q432's per-set convention), and the
        // run is of this script.
        assert_eq!(sha256(listens.as_bytes()), digest.trim());
        let rec = parse(listens);
        assert_eq!(rec.script_hash, sha256(script.as_bytes()));
        assert_eq!(rec.yscript_hash, sha256(yscript.as_bytes()));
        rec
    }

    /// P4.19c's listens recording against the row: what Phlox delivered under
    /// the shipped caps, and the numbers the row names. The expected numbers
    /// are the recording; the row itself gives the filter order, the caps,
    /// the refused 65th listen and the exact-range refusal.
    #[test]
    fn the_listens_recording_matches_the_p4_19c_row() {
        let text = include_str!("../../../fixtures/script-oracle/listens.txt");
        let rec = recorded_run(text);
        let script = include_str!("../../../fixtures/script-oracle/listens.lsl");

        // The run is the pin's Phlox on the listener script.
        assert_eq!(rec.engine, "InWorldz.Phlox");

        // The caps the row names: 64 per script, 1000 per region, 20 a second.
        assert_eq!(rec.caps, (64, 1000, 20));
        // The ranges are the shipped defaults, so the say range the exact-range
        // case turns on is 20 m.
        assert_eq!(rec.ranges, (10, 20, 100));

        assert_eq!(rec.listener.name, "Listener");
        let listener_at = rec.listener.at;
        let named = rec.participant("Named");
        let inside = rec.participant("Inside");
        let edge = rec.participant("Edge");
        let other = rec.participant("Other");

        // The distance and name, key and message probes' recording, out of
        // the parse: the assertions below read the probes the way the tool
        // recorded them.
        let probe_evil = rec.probe_evil.clone();
        let probe_input = rec.probe_input.clone();
        let probe_listener_at = rec.probe_listener_at;
        let probe_far_at = rec.probe_far_at;
        let probe_near_at = rec.probe_near_at;
        let probe_chats = rec.probe_chats.clone();
        let probe_handles = rec.probe_handles;
        let probe_far = rec.probe_far.clone();
        let probe_near = rec.probe_near.clone();
        let probe_notices = rec.probe_notices.clone();
        let order_listener_at = rec.order_listener_at;
        let order_exact = rec.order_exact.clone();
        let order_evil = rec.order_evil.clone();
        let order_input = rec.order_input.clone();
        let order_listens = rec.order_listens.clone();
        let order_speakers = rec.order_speakers.clone();
        let order_chats = rec.order_chats.clone();
        let order_stages = rec.order_stages.clone();
        let order_notices = rec.order_notices.clone();

        // The script registers the four listens the chain turns on: the plain
        // channel, the name, the key and the message filters, with the Named
        // speaker's key as the key filter's literal.
        assert!(
            script.contains("llListen(11, \"\", NULL_KEY, \"\");"),
            "the script does not register the plain listen"
        );
        assert!(
            script.contains("llListen(12, \"Named\", NULL_KEY, \"\");"),
            "the script does not register the name filter"
        );
        assert!(
            script.contains(&format!(
                "llListen(13, \"\", \"{id}\", \"\");",
                id = named.id
            )),
            "the script does not register the key filter on the Named speaker"
        );
        assert!(
            script.contains("llListen(14, \"\", NULL_KEY, \"exact words\");"),
            "the script does not register the message filter"
        );

        // The filter chain, in the order Phlox applies it: channel, then
        // distance, then name, key and message. The five heard lines are
        // exactly the lines the filters let through, in delivery order; the
        // order itself is the order probe's evidence below, since these lines
        // alone are the same under any order of the checks.
        assert_eq!(
            rec.heard,
            vec![
                Heard {
                    channel: 11,
                    name: "Named".to_owned(),
                    key: named.id.to_string(),
                    message: "hello there".to_owned(),
                },
                Heard {
                    channel: 12,
                    name: "Named".to_owned(),
                    key: named.id.to_string(),
                    message: "hi".to_owned(),
                },
                Heard {
                    channel: 13,
                    name: "Named".to_owned(),
                    key: named.id.to_string(),
                    message: "keyed".to_owned(),
                },
                Heard {
                    channel: 14,
                    name: "Named".to_owned(),
                    key: named.id.to_string(),
                    message: "exact words".to_owned(),
                },
                Heard {
                    channel: 11,
                    name: "Inside".to_owned(),
                    key: inside.id.to_string(),
                    message: "nearby".to_owned(),
                },
            ],
            "the listener heard more or fewer than the five the filters let"
        );

        // Every heard line is a chat the scene carried, from the speaker whose
        // key the line holds.
        for line in &rec.heard {
            assert!(
                rec.chats.iter().any(|chat| chat.speaker == line.name
                    && chat.channel == line.channel
                    && chat.message == line.message),
                "the listener heard {} {:?} which the scene never carried",
                line.channel,
                line.message
            );
        }

        // The refusals, one per filter and the self case: each is a chat the
        // scene carried and the listener did not get.
        let refused = |speaker: &str, channel: i32, message: &str| {
            assert!(
                rec.chats.iter().any(|chat| chat.speaker == speaker
                    && chat.channel == channel
                    && chat.message == message),
                "the scene never carried {speaker}'s {message:?} on {channel}"
            );
            assert!(
                !rec.heard.iter().any(|line| line.channel == channel
                    && line.message == message
                    && line.name == speaker),
                "{speaker}'s {message:?} on {channel} was heard although the row refuses it"
            );
        };
        // A prim does not hear itself: the listener's own say on its own channel.
        refused("Listener", 11, "myself");
        // Channel: the listener holds no listen on 21.
        refused("Named", 21, "wrong channel");
        // Name: channel 12 answers only the name the filter holds.
        refused("Other", 12, "hi");
        // Key: channel 13 answers only the key the filter holds.
        refused("Other", 13, "keyed");
        // Message: channel 14 answers only the exact message.
        refused("Named", 14, "almost exact");

        // Distance: the speaker exactly at the say range is not heard, and the
        // speaker just inside it is. The positions are the recording's, and
        // the range is the recording's say range.
        let say_range = rec.ranges.1 as f64;
        assert_eq!(
            distance(edge.at, listener_at),
            say_range,
            "the Edge speaker is not exactly at the range"
        );
        refused("Edge", 11, "at the edge");
        assert!(
            distance(inside.at, listener_at) < say_range,
            "the Inside speaker is not inside the range"
        );
        // Other's two refusals above are the name and key filters' evidence,
        // and that evidence holds only while Other stands inside the say
        // range: beyond it the distance check would refuse the same two
        // lines and the filters would show nothing.
        assert!(
            distance(other.at, listener_at) < say_range,
            "the Other speaker is not inside the range, so its refusals show no filter"
        );

        // The distance probe: the distance check is one of the chain's checks
        // whose order the recording can show, because the name and message
        // checks leave a side effect when their regex times out
        // (PhloxListenManager.RegexMatches switches the listener off and the
        // owner is told once). The far speaker is beyond the say range and the
        // near speaker inside it, both named with the input the pin's own
        // timing case uses (ListenRegexTimeoutTests' Evil pattern and its 30-a
        // Victim input). If the engine reached the name or message check before
        // the distance check, the far speaker's say would time a regex out; the
        // far stage shows both probe listeners still active and no notice, and
        // the near stage times both out with the pin's notice. That orders the
        // distance check against the two regex checks; the three order probes
        // below order the name, key and message checks against each other, the
        // same side effect reaching the pure checks.
        assert_eq!(
            probe_evil.as_deref(),
            Some("(a+)+$"),
            "the probe does not run the pin's timing pattern"
        );
        assert_eq!(
            probe_input.as_deref(),
            Some(format!("{}!", "a".repeat(30)).as_str()),
            "the probe does not run the pin's timing input"
        );
        let probe_at = probe_listener_at.expect("the recording has no probe listener");
        let probe_far_at = probe_far_at.expect("the recording has no probe far speaker");
        let probe_near_at = probe_near_at.expect("the recording has no probe near speaker");
        assert!(
            distance(probe_far_at, probe_at) >= say_range,
            "the probe far speaker is not beyond the say range"
        );
        assert!(
            distance(probe_near_at, probe_at) < say_range,
            "the probe near speaker is not inside the say range"
        );
        // Each speaker said the input on both probe channels, and the scene
        // carried all four lines.
        let mut probe_chat_keys: Vec<(String, i64)> = probe_chats
            .iter()
            .map(|(role, channel, _)| (role.clone(), *channel))
            .collect();
        probe_chat_keys.sort();
        assert_eq!(
            probe_chat_keys,
            vec![
                ("far".to_owned(), 41),
                ("far".to_owned(), 42),
                ("near".to_owned(), 41),
                ("near".to_owned(), 42),
            ],
            "the probe speakers did not each say on the message and name channels"
        );
        for (_, _, message) in &probe_chats {
            assert_eq!(
                message,
                probe_input
                    .as_deref()
                    .expect("the recording has no probe input"),
                "a probe chat did not carry the pin's timing input"
            );
        }
        let (message_handle, name_handle) =
            probe_handles.expect("the recording has no probe handles");
        assert!(
            message_handle > 0 && name_handle > 0,
            "the probe registrations returned {} and {}",
            message_handle,
            name_handle
        );
        let (far_m, far_m_state, far_n, far_n_state, far_notices) =
            probe_far.expect("the recording has no probe far stage");
        let (near_m, near_m_state, near_n, near_n_state, near_notices) =
            probe_near.expect("the recording has no probe near stage");
        assert_eq!(
            (far_m, far_n),
            (message_handle, name_handle),
            "the far stage does not name the probe handles"
        );
        assert_eq!(
            (near_m, near_n),
            (message_handle, name_handle),
            "the near stage does not name the probe handles"
        );
        assert_eq!(
            (far_m_state.as_str(), far_n_state.as_str(), far_notices),
            ("active", "active", 0),
            "the far speaker reached the name or message check although it is beyond the range"
        );
        assert_eq!(
            (near_m_state.as_str(), near_n_state.as_str(), near_notices),
            ("disabled", "disabled", 2),
            "the near speaker did not time both probe regexes out"
        );
        assert_eq!(
            probe_notices.len(),
            near_notices as usize,
            "the recording does not carry one notice per shouted timeout"
        );
        for notice in &probe_notices {
            // The pin's own texts: the shout's prefix (LSLSystemAPI.ShoutError)
            // over the manager's notice (PhloxListenManager 644).
            assert_eq!(
                notice, "Script error: osListenRegex: pattern timed out; listener disabled",
                "the probe notice is not the pin's"
            );
        }

        // The name, key and message order probes. The key check and the exact
        // name and message comparisons are pure, so a delivery alone cannot
        // order them - but RegexMatches leaves a side effect when its regex
        // times out (PhloxListenManager 619-642: the listener is switched off
        // and the owner is told once), and ordering a regex check against a
        // pure check is observable through it. Each probe below pairs a check
        // that refuses with a later regex that times out, and the pin's order -
        // name (563), key (568), message (572) - is the only one that leaves
        // the first listener switched off with one notice and the other two
        // active with none:
        //
        //   a key ahead of the name leaves all three active with no notice,
        //   because the first probe's key refuses before its name regex runs;
        //   a message ahead of the key switches the second probe's listener
        //   off as well, and a message ahead of the name switches the third
        //   one off.
        //
        // The registrations are the engine's own, read back out of the manager,
        // so the pairing is in the file: the first probe's name filter is the
        // timing pattern behind a key no speaker carries, and the other two
        // hold their pattern as the message filter.
        assert_eq!(
            order_evil.as_deref(),
            Some("(a+)+$"),
            "the order probes do not run the pin's timing pattern"
        );
        assert_eq!(
            order_input.as_deref(),
            Some(format!("{}!", "a".repeat(30)).as_str()),
            "the order probes do not run the pin's timing input"
        );
        let order_at = order_listener_at.expect("the recording has no order probe listener");
        let order_input = order_input
            .clone()
            .expect("the recording has no order probe input");
        let order_exact = order_exact.expect("the recording has no order probe exact name");
        // The third probe's exact name matches none of the speakers, so that
        // check refuses before the message regex can run.
        assert_ne!(
            order_exact, order_input,
            "the order probe's exact name is the speaker's name, so the name check cannot refuse"
        );
        assert_eq!(
            order_listens.len(),
            3,
            "the recording does not carry three registrations"
        );
        assert_eq!(
            order_speakers.len(),
            3,
            "the recording does not carry three speakers"
        );
        assert_eq!(
            order_chats.len(),
            3,
            "the recording does not carry three probe lines"
        );
        assert_eq!(
            order_stages.len(),
            3,
            "the recording does not carry three probe stages"
        );
        let order_role = |role: &str| {
            let listen = order_listens
                .iter()
                .find(|found| found.role == role)
                .unwrap_or_else(|| panic!("the recording has no {role} registration"));
            let speaker = order_speakers
                .iter()
                .find(|found| found.role == role)
                .unwrap_or_else(|| panic!("the recording has no {role} speaker"));
            let chat = order_chats
                .iter()
                .find(|(found, ..)| found == role)
                .unwrap_or_else(|| panic!("the recording has no {role} chat line"));
            let stage = order_stages
                .iter()
                .find(|found| found.role == role)
                .unwrap_or_else(|| panic!("the recording has no {role} stage"));
            (listen, speaker, chat, stage)
        };
        let mut seen_handles = Vec::new();
        let mut seen_channels = Vec::new();
        for role in ["name-key", "key-msg", "name-msg"] {
            let (listen, speaker, chat, stage) = order_role(role);
            // Each probe's speaker stands inside the say range, so the distance
            // check lets its line through and the probe's own checks are met.
            assert!(
                distance(speaker.at, order_at) < say_range,
                "the {role} speaker is not inside the say range, so its probe shows no check"
            );
            // Every speaker is named with the input and says it, so whichever
            // of the two regex checks runs first runs on the pin's timing case.
            assert_eq!(
                speaker.name, order_input,
                "the {role} speaker is not named with the pin's timing input"
            );
            assert_eq!(
                chat.2, order_input,
                "the {role} probe line does not carry the pin's timing input"
            );
            assert_eq!(
                chat.1, listen.channel,
                "the {role} line is not on its own channel"
            );
            // One script numbers its own listens from 1, so the three handles
            // and the three channels are distinct: two alike would mean two
            // probes described one listener and the recording would prove less.
            assert!(
                !seen_handles.contains(&listen.handle),
                "the {role} probe shares handle {} with another",
                listen.handle
            );
            assert!(
                !seen_channels.contains(&listen.channel),
                "the {role} probe shares channel {} with another",
                listen.channel
            );
            seen_handles.push(listen.handle);
            seen_channels.push(listen.channel);
            // The stage line names the handle its registration returned.
            assert_eq!(
                stage.handle, listen.handle,
                "the {role} stage does not name its handle"
            );
        }
        // The first probe: the timing pattern as the name filter, behind a key
        // no speaker carries. The name runs first at the pin and times out.
        let (listen, speaker, _, stage) = order_role("name-key");
        assert_eq!(
            listen.name, "(a+)+$",
            "the name-key probe does not hold the pattern as its name filter"
        );
        assert_eq!(
            listen.msg, "",
            "the name-key probe holds a message filter as well"
        );
        assert_eq!(
            listen.bits, 1,
            "the name-key probe is not registered as a name regex"
        );
        assert_ne!(
            listen.key, speaker.id,
            "the name-key probe's key filter is the speaker's key, so the key check cannot refuse"
        );
        assert_eq!(
            (stage.state.as_str(), stage.notices),
            ("disabled", 1),
            "the name check did not run before the key check"
        );
        // The second probe: a key no speaker carries ahead of the timing
        // pattern as the message filter. The key refuses first at the pin.
        let (listen, speaker, _, stage) = order_role("key-msg");
        assert_eq!(
            listen.name, "",
            "the key-msg probe holds a name filter as well"
        );
        assert_eq!(
            listen.msg, "(a+)+$",
            "the key-msg probe does not hold the pattern as its message filter"
        );
        assert_eq!(
            listen.bits, 2,
            "the key-msg probe is not registered as a message regex"
        );
        assert_ne!(
            listen.key, speaker.id,
            "the key-msg probe's key filter is the speaker's key, so the key check cannot refuse"
        );
        assert_eq!(
            (stage.state.as_str(), stage.notices),
            ("active", 0),
            "the key check did not run before the message check"
        );
        // The third probe: an exact name no speaker carries ahead of the timing
        // pattern as the message filter. The name refuses first at the pin.
        let (listen, _, _, stage) = order_role("name-msg");
        assert_eq!(
            listen.name, order_exact,
            "the name-msg probe does not hold the recorded exact name"
        );
        assert_eq!(
            listen.msg, "(a+)+$",
            "the name-msg probe does not hold the pattern as its message filter"
        );
        assert_eq!(
            listen.bits, 2,
            "the name-msg probe is not registered as a message regex"
        );
        assert_eq!(
            listen.key, "00000000-0000-0000-0000-000000000000",
            "the name-msg probe's key filter is not NULL_KEY, so the key check \
could be what refuses it and the name check would show nothing"
        );
        assert_eq!(
            (stage.state.as_str(), stage.notices),
            ("active", 0),
            "the name check did not run before the message check"
        );
        // One notice for the one timeout, and it is the pin's text. The count
        // is the stages' own: a stage that counted a notice the file does not
        // carry, or the file carrying one no stage counted, fails here.
        let counted: i64 = order_stages.iter().map(|stage| stage.notices).sum();
        assert_eq!(
            order_notices.len() as i64,
            counted,
            "the recording does not carry one notice per shouted timeout"
        );
        assert_eq!(
            counted, 1,
            "the three probes did not time exactly one regex out"
        );
        assert_eq!(
            order_notices[0], "Script error: osListenRegex: pattern timed out; listener disabled",
            "the order probe notice is not the pin's"
        );

        // The YEngine observation: an actual YEngine listener, registered through
        // the core WorldComm module, heard the just-inside say and missed the say
        // at exactly the range - the delivery predicate WorldCommModule.TryEnqueueMessage
        // applies (WorldCommModule.cs 687-743, the strict test at 737). Both
        // engines agree a speaker exactly at the range is not heard, as the row
        // requires.
        assert_eq!(rec.ylistener.name, "YListener");
        let yinside = rec
            .y_speakers
            .iter()
            .find(|speaker| speaker.name == "YInside")
            .expect("the recording has no YInside speaker");
        let yedge = rec
            .y_speakers
            .iter()
            .find(|speaker| speaker.name == "YEdge")
            .expect("the recording has no YEdge speaker");
        // The script registers the one open listen on the YEngine channel.
        let yscript = include_str!("../../../fixtures/script-oracle/ylistens.lsl");
        assert!(
            yscript.contains("llListen(41, \"\", NULL_KEY, \"\");"),
            "the YEngine script does not register the plain listen"
        );
        // The geometry is the Phlox run's: YInside just inside, YEdge exactly at
        // the say range, from the YEngine listener.
        assert_eq!(
            distance(yedge.at, rec.ylistener.at),
            say_range,
            "the YEdge speaker is not exactly at the range"
        );
        assert!(
            distance(yinside.at, rec.ylistener.at) < say_range,
            "the YInside speaker is not inside the range"
        );
        // The scene carried both says.
        assert!(
            rec.y_chats.iter().any(|chat| chat.speaker == "YInside"
                && chat.channel == 41
                && chat.message == "just inside"),
            "the scene never carried the YInside say"
        );
        assert!(
            rec.y_chats.iter().any(|chat| chat.speaker == "YEdge"
                && chat.channel == 41
                && chat.message == "at the edge"),
            "the scene never carried the YEdge say"
        );
        // The listener heard exactly the inside say, with the four arguments, and
        // missed the say at exactly the range.
        assert_eq!(
            rec.y_heard.len(),
            1,
            "the YEngine listener heard more or fewer than the one say"
        );
        let yheard = &rec.y_heard[0];
        assert_eq!(yheard.channel, 41);
        assert_eq!(yheard.name, "YInside");
        assert_eq!(yheard.key, yinside.id.to_string());
        assert_eq!(yheard.message, "just inside");
        assert!(
            rec.y_chats.iter().any(|chat| chat.speaker == yheard.name
                && chat.channel == yheard.channel
                && chat.message == yheard.message),
            "the YEngine listener heard a say the scene never carried"
        );
        assert!(
            !rec.y_heard.iter().any(|line| line.name == "YEdge"),
            "the YEngine listener heard the say at exactly the range"
        );

        // The rate cap: the burst of 25 meets one window, 20 are delivered and
        // the rest refused.
        assert_eq!(rec.rate, (25, 20, 5));
        assert_eq!(
            rec.rate.1, rec.caps.2,
            "the delivered count is not the rate cap"
        );

        // The per-script cap: every fill script takes its 64 and the 65th,
        // made apart, returns -1 - the pin's own ListenCapConfigTests check
        // (AConfigured64GivesAScript64ListensAndThe65thReturnsMinusOne), kept
        // here beside the 64 successes so an earlier refusal with a 65th taken
        // cannot pass as these totals. The 16th meets the region cap first,
        // starting at the 960 the first fifteen hold, and the region stands at
        // 1000.
        assert_eq!(rec.fills.len(), 16, "the recording fills neither cap");
        for (index, fill) in rec.fills.iter().enumerate() {
            let (script, accepted, refused, over) = *fill;
            assert_eq!(script, index as i64 + 1);
            assert_eq!(
                accepted + refused,
                64,
                "fill {script} did not try 64 listens"
            );
            if script < 16 {
                assert_eq!(
                    (accepted, refused, over),
                    (64, 0, -1),
                    "fill {script} was not refused the 65th listen"
                );
            } else {
                assert_eq!(
                    (accepted, refused, over),
                    (40, 24, -1),
                    "fill {script} did not meet the region cap at 1000"
                );
            }
        }
        assert_eq!(rec.listens, "1000", "the region does not stand at 1000");

        // The listener's queue is empty at the end of the run.
        assert_eq!(rec.queue, "0");
    }

    /// The replay's sink: every event Phlox would post goes into the
    /// listening script's queue, as `listen` counts toward the script's 64,
    /// and is recorded for the comparison.
    struct ReplaySink {
        queues: HashMap<Uuid, EventQueue>,
        delivered: Vec<ListenEvent>,
    }

    impl ReplaySink {
        fn new() -> Self {
            Self {
                queues: HashMap::new(),
                delivered: Vec::new(),
            }
        }
    }

    impl ListenSink for ReplaySink {
        fn post(&mut self, event: ListenEvent) {
            let queue = self.queues.entry(event.item).or_default();
            // A drop here would mean the script never ran the event; the run
            // below compares every recorded number.
            assert!(
                queue.push(PostedEvent::new(Posted::Ordinary)),
                "the queue dropped a listen event"
            );
            self.delivered.push(event);
        }
    }

    /// The script runs its queued events: pop them all, as the scheduler runs
    /// a queued event when the script is runnable.
    fn drain(queue: &mut EventQueue) -> usize {
        let mut ran = 0;
        while queue.pop().is_some() {
            ran += 1;
        }
        ran
    }

    /// P4.7's pass: the P4.19c recording replayed through Ferroan's listen
    /// manager. Every number compared is the recording's. The manager carries
    /// the recorded caps and ranges; the recorded chats go through
    /// `deliver_chat` in the order the scene carried them, and the five heard
    /// lines come back exactly, in delivery order, which is also every
    /// refusal: the self case, the wrong channel, the name, key and message
    /// filters and the speaker exactly at the say range each leave no event.
    /// The listener runs its five listens and its queue holds what the
    /// recording's last line carries. The rate burst meets the window the
    /// recording carries — the value the harness pinned the manager's seam
    /// to — so the replay reads the window from the capture instead of a
    /// test-local constant, and the recorded delivered and refused counts
    /// come back from the manager. The region cap runs on a manager of its
    /// own, as the recording's second harness does: sixteen scripts of 65
    /// listens, each script's accepted and refused counts the recording
    /// carries, and the region standing at the recorded total.
    #[test]
    fn the_listens_recording_replays_through_ferroan_listens() {
        let text = include_str!("../../../fixtures/script-oracle/listens.txt");
        let rec = recorded_run(text);

        // The manager carries the recorded caps and ranges.
        let limits = ListenLimits {
            max_listens_per_script: rec.caps.0,
            max_listens_per_region: rec.caps.1,
            max_listen_events_per_second: rec.caps.2,
            whisper_distance: rec.ranges.0,
            say_distance: rec.ranges.1,
            shout_distance: rec.ranges.2,
        };
        let mut manager = ListenManager::new(limits);
        // The rate window the recording carries — the value the harness
        // pinned the manager's seam to — so the burst meets one second
        // however long the run takes. One window serves the whole replay.
        let rate_window = rec.rate_window;
        manager.set_current_second(move || rate_window);

        // The positions the run places, from the recording. The resolver
        // answers the prim's own position; the worn-attachment fold is the
        // scene's, and the wiring row supplies it.
        let mut places: HashMap<Uuid, [f32; 3]> = HashMap::new();
        places.insert(rec.listener.id, rec.listener.position());
        for speaker in &rec.speakers {
            places.insert(speaker.id, speaker.position());
        }
        places.insert(rec.ratee.id, rec.ratee.position());
        places.insert(rec.burst.id, rec.burst.position());
        let positions = |key: Uuid| places.get(&key).copied();

        // The queues and the deliveries, as the scheduler holds them.
        let mut sink = ReplaySink::new();

        // The run's own scripts. The recording places prims, not the items
        // their scripts hold.
        let listener_item = Uuid::from_u128(0x100);
        let ratee_item = Uuid::from_u128(0x101);

        // The listener's four listens, the registrations the recording's
        // script source carries; the recording-side test above ties the
        // script hash to those calls.
        let named = rec.participant("Named");
        for (channel, name, key, msg) in [
            (11, "", Uuid::nil(), ""),
            (12, "Named", Uuid::nil(), ""),
            (13, "", named.id, ""),
            (14, "", Uuid::nil(), "exact words"),
        ] {
            assert!(
                manager.add(listener_item, rec.listener.id, channel, name, key, msg) > 0,
                "the listener's own listen on {channel} was refused"
            );
        }
        assert_eq!(
            manager.listen_count(),
            4,
            "the listener does not hold the four listens"
        );

        // The recorded chats, in the order the scene carried them, each a
        // say from the recorded speaker at the recorded position.
        for chat in &rec.chats {
            let speaker = rec.participant(&chat.speaker);
            manager.deliver_chat(
                &Chat {
                    kind: CHAT_SAY,
                    channel: chat.channel,
                    speaker_name: &chat.speaker,
                    speaker_key: speaker.id,
                    message: &chat.message,
                    speaker_position: speaker.position(),
                    destination: Uuid::nil(),
                },
                &positions,
                &|_| None,
                &mut sink,
            );
        }

        // The five heard lines, exactly, in delivery order, all to the
        // listener. Every refusal is a recorded chat that left no event here.
        assert_eq!(
            sink.delivered.len(),
            rec.heard.len(),
            "the manager delivered more or fewer than the recording heard"
        );
        for (event, heard) in sink.delivered.iter().zip(&rec.heard) {
            assert_eq!(event.item, listener_item);
            assert_eq!(event.channel, heard.channel);
            assert_eq!(event.name, heard.name);
            assert_eq!(event.key, heard.key);
            assert_eq!(event.message, heard.message);
        }

        // The listener runs the listens it heard; its queue is what the
        // recording's last line carries at the end of the run.
        let listener_queue = sink
            .queues
            .get_mut(&listener_item)
            .expect("the listener queued nothing");
        assert_eq!(
            drain(listener_queue),
            rec.heard.len(),
            "the listener did not run the listens it heard"
        );

        // The rate run, on the same manager: the second listener on the
        // channel the harness's rate script registers, and the burst of the
        // recorded number of says from 5 m away. The burst's message text is
        // the harness's; the filters are wildcards, so the recording does not
        // carry it.
        assert!(
            manager.add(ratee_item, rec.ratee.id, 31, "", Uuid::nil(), "") > 0,
            "the rate listener's own listen was refused"
        );
        assert_eq!(manager.listen_count(), 5);
        let heard_before = sink.delivered.len();
        for index in 1..=rec.rate.0 {
            manager.deliver_chat(
                &Chat {
                    kind: CHAT_SAY,
                    channel: 31,
                    speaker_name: &rec.burst.name,
                    speaker_key: rec.burst.id,
                    message: &format!("burst {index}"),
                    speaker_position: rec.burst.position(),
                    destination: Uuid::nil(),
                },
                &positions,
                &|_| None,
                &mut sink,
            );
        }
        assert_eq!(
            sink.delivered.len() - heard_before,
            rec.rate.1 as usize,
            "the burst did not fill the rate window"
        );
        assert_eq!(
            manager.dropped_listen_events(),
            rec.rate.2 as u64,
            "the burst's says are not the recorded delivered and refused counts"
        );
        // A fixed window: the refused says stay refused. The rate listener
        // runs its delivered listens and its queue is left empty.
        assert_eq!(sink.delivered.len(), heard_before + rec.rate.1 as usize);
        let ratee_queue = sink
            .queues
            .get_mut(&ratee_item)
            .expect("the rate listener queued nothing");
        assert_eq!(drain(ratee_queue), rec.rate.1 as usize);
        assert!(ratee_queue.is_empty());
        assert_eq!(
            manager.dropped_listen_events(),
            rec.rate.2 as u64,
            "the fixed window delivered more than the cap allows"
        );

        // The recording's queue line: the listener's queue at the end.
        assert_eq!(
            sink.queues.get(&listener_item).map_or(0, EventQueue::len),
            rec.queue.parse::<usize>().unwrap(),
            "the listener's queue is not what the recording left"
        );

        // The region cap, on a manager of its own, as the recording's fill
        // harness does: the region already holding nothing. Each fill script
        // makes the 65 `llListen` calls on the channels the recording's fill
        // script uses, and reports what the recording carries back. The
        // recording keeps the 65th call's own return apart from the totals -
        // the per-script cap refuses it and the pin's ListenCapConfigTests
        // check that return is -1 - so the replay's one refusal past the
        // first 64 calls' account is exactly that call.
        let mut filled = ListenManager::new(limits);
        assert_eq!(filled.listen_count(), 0);
        assert_eq!(rec.fills.len(), 16);
        for (index, fill) in rec.fills.iter().enumerate() {
            let script = index as i64 + 1;
            assert_eq!(fill.0, script);
            let item = Uuid::from_u128(0x200 + script as u128);
            let host = Uuid::from_u128(0x300 + script as u128);
            let mut accepted = 0;
            let mut refused = 0;
            for call in 1..=65 {
                if filled.add(item, host, 2000 + call, "", Uuid::nil(), "") > 0 {
                    accepted += 1;
                } else {
                    refused += 1;
                }
            }
            assert_eq!(
                accepted + refused,
                65,
                "fill {script} did not try 65 listens"
            );
            assert_eq!(
                fill.3, -1,
                "fill {script} did not keep the 65th call's own -1 return"
            );
            assert_eq!(
                (accepted as i64, refused as i64),
                (fill.1, fill.2 + 1),
                "fill {script} does not match the recording's totals and kept return"
            );
        }
        assert_eq!(
            filled.listen_count(),
            rec.listens.parse::<usize>().unwrap(),
            "the region does not stand at the recorded count"
        );
    }

    /// The cap normalisation: below 1 means no limit, the reference's signed
    /// maximum (`PhloxListenManager.cs` 169–171 and 205–208), which is also
    /// the domain the signed handle lives in; a cap the reference's reader
    /// cannot represent clamps to the same maximum.
    #[test]
    fn the_unlimited_cap_normalises_to_the_signed_maximum() {
        assert_eq!(cap(0), i32::MAX);
        assert_eq!(cap(-1), i32::MAX);
        assert_eq!(cap(i64::MIN), i32::MAX);
        assert_eq!(cap(1), 1);
        assert_eq!(cap(64), 64);
        assert_eq!(cap(i64::from(i32::MAX) + 1), i32::MAX);
        assert_eq!(cap(i64::MAX), i32::MAX);
    }

    /// The handle scan's boundary, checked without allocating registrations:
    /// a predicate that answers "held" for every handle stops at the domain
    /// boundary instead of incrementing past it, the last handle of the
    /// domain is still handed out, and a hole below the boundary is found.
    #[test]
    fn the_handle_scan_stops_at_the_domain_boundary() {
        assert_eq!(next_free_handle(1, |_| true), None);
        assert_eq!(
            next_free_handle(i32::MAX - 1, |candidate| candidate < i32::MAX),
            Some(i32::MAX)
        );
        assert_eq!(next_free_handle(1, |candidate| candidate != 3), Some(3));
    }

    /// The constructor's raise, exercised through registrations: a region cap
    /// below the script cap is raised to it (`PhloxListenManager.cs`
    /// 169–171, 205–208 — the rule the module doc, the crate README and the
    /// `script.listen-per-region` row all state), so 64 distinct listens
    /// register under a region cap of 1 — unraised, the second registration
    /// would be refused — and the 65th is refused by the script cap. With the
    /// region cap above the script cap, the script cap binds first. The
    /// per-script readout is not asserted here: its counter line is shared
    /// with the replay's kept 65th call, and a parallel test's emission
    /// would make the assertion vacuous.
    #[test]
    fn a_region_cap_below_the_script_cap_is_raised_to_it() {
        let mut manager = ListenManager::new(ListenLimits {
            max_listens_per_script: 64,
            max_listens_per_region: 1,
            ..ListenLimits::default()
        });
        let item = Uuid::from_u128(0x1400);
        let host = Uuid::from_u128(0x1500);
        for channel in 1..=64 {
            assert!(
                manager.add(item, host, channel, "", Uuid::nil(), "") > 0,
                "the raised region cap refused registration {channel}"
            );
        }
        assert_eq!(
            manager.listen_count(),
            64,
            "the raise did not land at the script cap"
        );
        assert_eq!(
            manager.add(item, host, 65, "", Uuid::nil(), ""),
            -1,
            "the script cap did not bind at the raised region cap"
        );

        // The other shape: a region cap above the script cap leaves the
        // script cap binding first.
        let mut wide = ListenManager::new(ListenLimits {
            max_listens_per_script: 2,
            max_listens_per_region: 1000,
            ..ListenLimits::default()
        });
        assert!(wide.add(item, host, 1, "", Uuid::nil(), "") > 0);
        assert!(wide.add(item, host, 2, "", Uuid::nil(), "") > 0);
        assert_eq!(
            wide.add(item, host, 3, "", Uuid::nil(), ""),
            -1,
            "the region cap let a third registration through the script cap"
        );
    }

    /// The documented disabled rate cap: a `max_listen_events_per_second` of
    /// 0 or below means no limit, so a burst past the shipped 20 delivers to
    /// the listen every time and counts no drop — the rule the module doc,
    /// the crate README and the `script.listen-rate` row all state, and
    /// `IsRateLimited`'s first test in the pin. The control runs the same
    /// burst on the shipped cap with the window pinned, so the test tells a
    /// disabled cap from a cap that never fires. The assertions are the
    /// manager's own delivery and drop counters; the global rate readout is
    /// not asserted, for the sharing the cap test names.
    #[test]
    fn a_disabled_rate_cap_delivers_every_chat_in_the_burst() {
        for rate in [0_i64, -1] {
            let mut manager = ListenManager::new(ListenLimits {
                max_listen_events_per_second: rate,
                ..ListenLimits::default()
            });
            let item = Uuid::from_u128(0x1600);
            let host = Uuid::from_u128(0x1700);
            assert!(manager.add(item, host, 5, "", Uuid::nil(), "") > 0);
            let mut sink = ReplaySink::new();
            for _ in 0..25 {
                manager.deliver_chat(
                    &Chat {
                        kind: CHAT_SAY,
                        channel: 5,
                        speaker_name: "Named",
                        speaker_key: Uuid::from_u128(0x1800),
                        message: "hello",
                        speaker_position: [0.0, 0.0, 0.0],
                        destination: Uuid::nil(),
                    },
                    &|who| {
                        if who == host {
                            Some([0.0_f32; 3])
                        } else {
                            None
                        }
                    },
                    &|_| None,
                    &mut sink,
                );
            }
            assert_eq!(
                sink.delivered.len(),
                25,
                "the disabled rate cap at {rate} dropped a delivery"
            );
            assert_eq!(
                manager.dropped_listen_events(),
                0,
                "the disabled rate cap at {rate} counted a drop"
            );
        }

        // The control: the shipped cap of 20 in one pinned second drops the
        // five excess chats of the same burst.
        let mut manager = ListenManager::new(ListenLimits::default());
        manager.set_current_second(|| 1_764_806_400_i64);
        let item = Uuid::from_u128(0x1600);
        let host = Uuid::from_u128(0x1700);
        assert!(manager.add(item, host, 5, "", Uuid::nil(), "") > 0);
        let mut sink = ReplaySink::new();
        for _ in 0..25 {
            manager.deliver_chat(
                &Chat {
                    kind: CHAT_SAY,
                    channel: 5,
                    speaker_name: "Named",
                    speaker_key: Uuid::from_u128(0x1800),
                    message: "hello",
                    speaker_position: [0.0, 0.0, 0.0],
                    destination: Uuid::nil(),
                },
                &|who| {
                    if who == host {
                        Some([0.0_f32; 3])
                    } else {
                        None
                    }
                },
                &|_| None,
                &mut sink,
            );
        }
        assert_eq!(
            sink.delivered.len(),
            20,
            "the shipped rate cap did not hold the burst at 20"
        );
        assert_eq!(
            manager.dropped_listen_events(),
            5,
            "the shipped rate cap did not count the five excess chats"
        );
    }

    /// An addressed chat (`llRegionSayTo`, Q365) reaches only a destination
    /// that matches the listening prim: the destination prim's own listens, or
    /// the listens in an attachment whose owner is the destination
    /// (`PhloxListenManager.cs` 540–558 and `DestIdMatches` 589–596 at Pin10).
    /// The sender's own prim does not hear it (538), including when the
    /// destination is that prim, and a host the scene resolves to neither a
    /// part nor a presence is not heard (553). An addressed chat carries no
    /// range (506–507), so a destination that matches is heard at any
    /// distance, and the position resolver is never asked for it. Region chat
    /// still reaches the whole region.
    ///
    /// This replaces Q241's
    /// `an_addressed_chat_reaches_no_listen_until_the_destination_arrives`,
    /// which pinned the refusal that kept an addressed chat from reaching a
    /// listener region-wide while the record carried no destination. The
    /// destination is this row's, so the question is which listeners the
    /// destination admits and which it refuses.
    #[test]
    fn an_addressed_chat_reaches_only_its_destination() {
        let speaker = Uuid::from_u128(0x600);
        let destination = Uuid::from_u128(0x700);
        let wearer = Uuid::from_u128(0x800);
        let other = Uuid::from_u128(0x900);
        let attached = Uuid::from_u128(0xA00);
        let attached_elsewhere = Uuid::from_u128(0xB00);
        let sender_itself = speaker;
        let unresolved = Uuid::from_u128(0xC00);
        let avatar = Uuid::from_u128(0xD00);

        // One registration per host, all on channel 5, and the scene's answer
        // for each key. The pin resolves the host per delivery
        // (`PhloxListenManager.cs` 544-556 at Pin10).
        let facts = [
            (
                destination,
                ListenHost::Part {
                    attachment: false,
                    owner: Uuid::nil(),
                },
            ),
            (
                other,
                ListenHost::Part {
                    attachment: false,
                    owner: Uuid::nil(),
                },
            ),
            (
                attached,
                ListenHost::Part {
                    attachment: true,
                    owner: destination,
                },
            ),
            (
                attached_elsewhere,
                ListenHost::Part {
                    attachment: true,
                    owner: wearer,
                },
            ),
            (
                sender_itself,
                ListenHost::Part {
                    attachment: false,
                    owner: Uuid::nil(),
                },
            ),
            (avatar, ListenHost::Agent),
        ];
        let answer = |key: Uuid| {
            // `unresolved` is in no entry: the scene knows neither a part nor
            // a presence under it, and the pin continues at 553.
            facts
                .iter()
                .find(|(host, _)| *host == key)
                .map(|(_, host)| *host)
        };
        let mut manager = ListenManager::new(ListenLimits::default());
        let mut items = Vec::new();
        for (number, (host, _)) in facts.iter().enumerate() {
            let item = Uuid::from_u128(0x400 + number as u128);
            assert!(manager.add(item, *host, 5, "", Uuid::nil(), "") > 0);
            items.push((*host, item));
        }
        let last = Uuid::from_u128(0x400 + facts.len() as u128);
        assert!(manager.add(last, unresolved, 5, "", Uuid::nil(), "") > 0);
        items.push((unresolved, last));

        // The position resolver answers nothing at all: an addressed chat is
        // not ranged (506-507), so the pin never reads a host's position for
        // it and the distance test at 557 is skipped.
        let no_places = |_: Uuid| None;
        let addressed = |to: Uuid| Chat {
            kind: CHAT_DIRECT,
            channel: 5,
            speaker_name: "Named",
            speaker_key: speaker,
            message: "addressed",
            speaker_position: [0.0, 0.0, 0.0],
            destination: to,
        };

        // The destination is a prim: its own listen hears, the attachment its
        // avatar wears hears, and nothing else does — not the plain part, not
        // another avatar's attachment, not the sender's own prim and not the
        // key the scene does not resolve.
        let mut sink = ReplaySink::new();
        manager.deliver_chat(&addressed(destination), &no_places, &answer, &mut sink);
        let heard: Vec<Uuid> = sink.delivered.iter().map(|event| event.item).collect();
        assert_eq!(
            heard,
            vec![items[0].1, items[2].1],
            "an addressed chat to a prim reached listeners other than its destination"
        );

        // The destination is the avatar that wears `attached_elsewhere`: that
        // attachment hears it and the destination prim does not.
        let mut worn = ReplaySink::new();
        manager.deliver_chat(&addressed(wearer), &no_places, &answer, &mut worn);
        let worn_heard: Vec<Uuid> = worn.delivered.iter().map(|event| event.item).collect();
        assert_eq!(
            worn_heard,
            vec![items[3].1],
            "an addressed chat to an avatar reached the wrong listeners"
        );

        // The destination is an avatar with a bot listen of its own: the pin
        // reads `destId != bot.UUID` at 554, so that listen hears and no part
        // does.
        let mut bot = ReplaySink::new();
        manager.deliver_chat(&addressed(avatar), &no_places, &answer, &mut bot);
        let bot_heard: Vec<Uuid> = bot.delivered.iter().map(|event| event.item).collect();
        assert_eq!(
            bot_heard,
            vec![items[5].1],
            "an addressed chat to an avatar's own listen reached the wrong listeners"
        );

        // The sender does not hear its own addressed chat, even when the
        // destination is that prim (538).
        let mut self_sink = ReplaySink::new();
        manager.deliver_chat(
            &addressed(sender_itself),
            &no_places,
            &answer,
            &mut self_sink,
        );
        assert!(
            self_sink.delivered.is_empty(),
            "a prim heard its own addressed chat"
        );

        // A Direct line with no destination is the case the pin's own
        // `llRegionSayTo` cannot produce: `LSLSystemAPI.cs` 1649 at Pin10
        // refuses a key that does not parse or is NULL_KEY before the call.
        // It reaches no listen rather than the whole region.
        let mut bare = ReplaySink::new();
        manager.deliver_chat(&addressed(Uuid::nil()), &no_places, &answer, &mut bare);
        assert!(
            bare.delivered.is_empty(),
            "an unaddressed Direct line reached a listen"
        );

        // Region chat is not addressed and reaches the whole region — every
        // host above, the unresolved key included, with no destination filter
        // and no range (506-508).
        let mut region_sink = ReplaySink::new();
        manager.deliver_chat(
            &Chat {
                kind: CHAT_REGION,
                ..addressed(Uuid::nil())
            },
            &no_places,
            &answer,
            &mut region_sink,
        );
        assert_eq!(
            region_sink.delivered.len(),
            items.len() - 1,
            "region chat did not reach every listen on the channel but the sender's own"
        );
    }

    /// An owner say (`llOwnerSay`, Q365) reaches no listen at all, because the
    /// pin never calls `DeliverChat` for it: `LSLSystemAPI.cs` 1594-1605 at
    /// Pin10 sends the owner's client the packet and calls nothing else but
    /// `ChatSleep`, so `Scene.SimChat` never runs and
    /// `PhloxEngine.OnChatFromWorld` 1042-1046 never hears it. A delivery that
    /// reached the manager with the type would meet its `default: return`
    /// (508), which is what this pins from the manager's side.
    #[test]
    fn an_owner_say_reaches_no_listen() {
        let mut manager = ListenManager::new(ListenLimits::default());
        let host = Uuid::from_u128(0x500);
        assert!(manager.add(Uuid::from_u128(0x400), host, 0, "", Uuid::nil(), "") > 0);
        let mut sink = ReplaySink::new();
        manager.deliver_chat(
            &Chat {
                kind: CHAT_OWNER,
                channel: 0,
                speaker_name: "Named",
                speaker_key: Uuid::from_u128(0x600),
                message: "to the owner",
                speaker_position: [0.0, 0.0, 0.0],
                destination: Uuid::nil(),
            },
            &|_| None,
            &|_| None,
            &mut sink,
        );
        assert!(
            sink.delivered.is_empty(),
            "an owner say reached a script listen"
        );
    }

    /// The reuse rule: Phlox's AddListener is "called with same filter
    /// settings, return same handle" — an active listen of this script with
    /// the same channel, host, key and ordinal-equal name and message comes
    /// back with its handle, and the filters must be the same, not merely
    /// overlapping (`PhloxListenManager.cs` 241–252). The handle returns
    /// without a second registration, so the manager still holds one listen
    /// and one channel-index entry, and a chat on the channel reaches it
    /// once.
    #[test]
    fn the_same_filters_come_back_with_the_same_handle() {
        let mut manager = ListenManager::new(ListenLimits::default());
        let item = Uuid::from_u128(0xC00);
        let host = Uuid::from_u128(0xD00);
        let key = Uuid::from_u128(0xE00);
        let first = manager.add(item, host, 5, "Named", key, "hello");
        assert!(first > 0, "the first registration was refused");
        let second = manager.add(item, host, 5, "Named", key, "hello");
        assert_eq!(
            second, first,
            "the same filters did not come back with the same handle"
        );
        assert_eq!(
            manager.listen_count(),
            1,
            "the reuse registered a second listen"
        );
        // The reused listen delivers once: the reuse added no second
        // channel-index entry. The speaker is the listen's own key filter.
        let mut sink = ReplaySink::new();
        manager.deliver_chat(
            &Chat {
                kind: CHAT_SAY,
                channel: 5,
                speaker_name: "Named",
                speaker_key: key,
                message: "hello",
                speaker_position: [0.0, 0.0, 0.0],
                destination: Uuid::nil(),
            },
            &|who| {
                if who == host {
                    Some([0.0_f32; 3])
                } else {
                    Some([1.0_f32; 3])
                }
            },
            &|_| None,
            &mut sink,
        );
        assert_eq!(
            sink.delivered.len(),
            1,
            "the reused listen delivered twice or not at all"
        );
        // The filters must be the same, not merely overlapping: a different
        // channel, name, key or message is a new listen, not a reuse.
        let other_channel = manager.add(item, host, 6, "Named", key, "hello");
        assert!(
            other_channel > 0 && other_channel != first,
            "a different channel reused the handle"
        );
        let other_name = manager.add(item, host, 5, "Other", key, "hello");
        assert!(
            other_name > 0 && other_name != first,
            "a different name reused the handle"
        );
        let other_key = manager.add(item, host, 5, "Named", Uuid::from_u128(0x1000), "hello");
        assert!(
            other_key > 0 && other_key != first,
            "a different key reused the handle"
        );
        let other_msg = manager.add(item, host, 5, "Named", key, "world");
        assert!(
            other_msg > 0 && other_msg != first,
            "a different message reused the handle"
        );
        assert_eq!(
            manager.listen_count(),
            5,
            "the non-reused registrations changed the count"
        );
    }

    /// The whisper and shout range arms: Phlox gives a Whisper the
    /// `[Chat]` whisper_distance, a Say the say_distance and a Shout the
    /// shout_distance (`PhloxListenManager.cs` 503–505), the code defaults
    /// 10, 20 and 100 (180–182), and a speaker exactly at the range is not
    /// heard — the `>=` on the squared distance (557), the row's rule. A
    /// whisper inside the say range but outside the whisper range is not
    /// heard; a shout beyond the shout range is not heard; and each arm
    /// carries its own distance, so no arm can borrow another's.
    #[test]
    fn a_whisper_and_a_shout_carry_their_own_ranges() {
        let mut manager = ListenManager::new(ListenLimits::default());
        let item = Uuid::from_u128(0x1100);
        let host = Uuid::from_u128(0x1200);
        let speaker = Uuid::from_u128(0x1300);
        assert!(manager.add(item, host, 7, "", Uuid::nil(), "") > 0);
        // One delivery of one kind from one distance: heard or not.
        let heard = |manager: &mut ListenManager, kind: u8, at: f32| -> bool {
            let mut sink = ReplaySink::new();
            let chat = Chat {
                kind,
                channel: 7,
                speaker_name: "Named",
                speaker_key: speaker,
                message: "hello",
                speaker_position: [at, 0.0, 0.0],
                destination: Uuid::nil(),
            };
            // The resolver knows both keys, as DeliverChat re-reads them:
            // the listener's prim at the origin, the speaker at its distance.
            let places = |who: Uuid| match who {
                w if w == host => Some([0.0_f32; 3]),
                w if w == speaker => Some([at, 0.0, 0.0]),
                _ => None,
            };
            manager.deliver_chat(&chat, &places, &|_| None, &mut sink);
            !sink.delivered.is_empty()
        };
        // The whisper arm: heard inside 10, not heard at 10, and not heard
        // at 15 — inside the say range but outside the whisper range.
        assert!(
            heard(&mut manager, CHAT_WHISPER, 5.0),
            "a whisper inside the whisper range was not heard"
        );
        assert!(
            !heard(&mut manager, CHAT_WHISPER, 10.0),
            "a speaker exactly at the whisper range was heard"
        );
        assert!(
            !heard(&mut manager, CHAT_WHISPER, 15.0),
            "a whisper inside the say range was heard"
        );
        // The say arm: heard inside 20, not heard at 20, and not heard at
        // 50 — inside the shout range but outside the say range.
        assert!(
            heard(&mut manager, CHAT_SAY, 15.0),
            "a say inside the say range was not heard"
        );
        assert!(
            !heard(&mut manager, CHAT_SAY, 20.0),
            "a speaker exactly at the say range was heard"
        );
        assert!(
            !heard(&mut manager, CHAT_SAY, 50.0),
            "a say inside the shout range was heard"
        );
        // The shout arm: heard inside 100, not heard at 100, and not heard
        // at 150 — beyond the shout range.
        assert!(
            heard(&mut manager, CHAT_SHOUT, 50.0),
            "a shout inside the shout range was not heard"
        );
        assert!(
            !heard(&mut manager, CHAT_SHOUT, 100.0),
            "a speaker exactly at the shout range was heard"
        );
        assert!(
            !heard(&mut manager, CHAT_SHOUT, 150.0),
            "a shout beyond the shout range was heard"
        );
    }

    /// The registration text bound: the pin caps no filter argument, and
    /// Ferroan refuses a longer one with -1 like a full cap, before the
    /// comparison and the copy, and reports it. A filter at the bound still
    /// registers.
    #[test]
    fn an_oversized_filter_is_refused_before_the_copy() {
        let mut manager = ListenManager::new(ListenLimits::default());
        let item = Uuid::from_u128(0x700);
        let host = Uuid::from_u128(0x800);
        let long = "a".repeat(LISTEN_FILTER_BYTES + 1);
        assert_eq!(manager.add(item, host, 1, &long, Uuid::nil(), ""), -1);
        assert_eq!(manager.add(item, host, 1, "", Uuid::nil(), &long), -1);
        assert_eq!(manager.listen_count(), 0, "a refused filter registered");
        let at_cap = "a".repeat(LISTEN_FILTER_BYTES);
        assert!(
            manager.add(item, host, 1, &at_cap, Uuid::nil(), "") > 0,
            "a filter at the bound was refused"
        );
        assert!(
            ferroan_diag::metrics().lines().any(|line| line
                .starts_with(r#"ferroan_limit_hits_total{limit="script.listen-filter-bytes""#)),
            "the refusal left no readout"
        );
    }

    /// The delivered-text bound: the name and the message are checked once,
    /// before the per-registration copies, and a longer line is dropped with
    /// a readout. A name or a message at the bound still delivers.
    #[test]
    fn an_oversized_delivered_line_is_dropped_before_the_copy() {
        let mut manager = ListenManager::new(ListenLimits::default());
        let item = Uuid::from_u128(0x900);
        let host = Uuid::from_u128(0xa00);
        let speaker = Uuid::from_u128(0xb00);
        assert!(manager.add(item, host, 1, "", Uuid::nil(), "") > 0);
        let places = |key: Uuid| {
            if key == host {
                Some([0.0_f32; 3])
            } else {
                None
            }
        };
        let mut sink = ReplaySink::new();
        fn chat<'a>(name: &'a str, message: &'a str, speaker: Uuid) -> Chat<'a> {
            Chat {
                kind: CHAT_SAY,
                channel: 1,
                speaker_name: name,
                speaker_key: speaker,
                message,
                speaker_position: [0.0, 0.0, 0.0],
                destination: Uuid::nil(),
            }
        }
        let long = "a".repeat(LISTEN_TEXT_BYTES + 1);
        manager.deliver_chat(
            &chat("Named", &long, speaker),
            &places,
            &|_| None,
            &mut sink,
        );
        manager.deliver_chat(
            &chat(&long, "hello", speaker),
            &places,
            &|_| None,
            &mut sink,
        );
        assert!(sink.delivered.is_empty(), "an oversized line was delivered");
        let at_cap = "a".repeat(LISTEN_TEXT_BYTES);
        manager.deliver_chat(
            &chat("Named", &at_cap, speaker),
            &places,
            &|_| None,
            &mut sink,
        );
        assert_eq!(sink.delivered.len(), 1, "a line at the bound was dropped");
        assert!(
            ferroan_diag::metrics().lines().any(|line| line
                .starts_with(r#"ferroan_limit_hits_total{limit="script.listen-text-bytes""#)),
            "the drop left no readout"
        );
    }

    /// Q365's review fix: a legal `llRegionSay` line wider than the object-chat
    /// cut reaches a listen. `llRegionSay` takes `CapCharacters`
    /// (`LSLSystemAPI.cs` 1585-1591 at Pin10), which cuts 1024 UTF-16 code
    /// units and bounds no byte count, and on a channel that is neither 0 nor
    /// `DEBUG_CHANNEL` the pin's chat module returns before it delivers to any
    /// viewer (`ChatModule.cs` 192), so the listen IS the delivery and
    /// `PostListenEvent` copies the text with no cap (`PhloxListenManager.cs`
    /// 751-789). The pin's own 1026-byte line is the recording's `regioncut`
    /// `emoji-fit` case and its `heard` rows; this is the manager's half of it,
    /// beside the densest line the cut can leave, which is what
    /// [`LISTEN_TEXT_BYTES`] is grounded on.
    #[test]
    fn a_region_say_line_wider_than_the_object_chat_cut_reaches_the_listen() {
        let mut manager = ListenManager::new(ListenLimits::default());
        let item = Uuid::from_u128(0x910);
        let host = Uuid::from_u128(0xa10);
        let speaker = Uuid::from_u128(0xb10);
        // The empty message filter the recording's listener registers
        // (`RsoListenScript`'s one `llListen`): an exact filter is bounded at
        // `LISTEN_FILTER_BYTES` and cannot hold a line past it.
        assert!(manager.add(item, host, 8, "", Uuid::nil(), "") > 0);
        let places = |key: Uuid| {
            if key == host {
                Some([0.0_f32; 3])
            } else {
                None
            }
        };
        let mut sink = ReplaySink::new();
        fn region_say<'a>(message: &'a str, speaker: Uuid) -> Chat<'a> {
            Chat {
                kind: CHAT_REGION,
                channel: 8,
                speaker_name: "RsoCut",
                speaker_key: speaker,
                message,
                speaker_position: [0.0, 0.0, 0.0],
                destination: Uuid::nil(),
            }
        }
        // 1022 ASCII and one supplementary character: 1024 code units and 1026
        // UTF-8 bytes, the case the recording's `emoji-fit` row speaks. A bound
        // at the object-chat cut's 1,024 bytes drops it and keeps the other
        // four, which is the defect this test is the witness against.
        let fit = format!("{}\u{1F600}", "a".repeat(1022));
        assert_eq!(fit.len(), 1026);
        assert_eq!(fit.encode_utf16().count(), 1024);
        // The densest legal line: 1024 code units outside the surrogate range
        // are three UTF-8 bytes each. `ferroan-scene`'s `frame.rs` asserts at
        // compile time that this is `REGION_SAY_CHARACTERS * 3`, so the
        // division below is exact and the text lands on the bound.
        let dense = "\u{4E00}".repeat(LISTEN_TEXT_BYTES / 3);
        assert_eq!(dense.len(), LISTEN_TEXT_BYTES);
        assert_eq!(dense.encode_utf16().count(), 1024);
        for message in [&fit, &dense] {
            sink.delivered.clear();
            manager.deliver_chat(&region_say(message, speaker), &places, &|_| None, &mut sink);
            assert_eq!(
                sink.delivered.len(),
                1,
                "a {}-byte region say on channel 8 reached no listen",
                message.len()
            );
            let event = &sink.delivered[0];
            assert_eq!(event.item, item, "the listen posted to another script");
            assert_eq!(event.channel, 8, "the listen's channel");
            assert_eq!(
                event.name.as_bytes(),
                b"RsoCut",
                "the listen's speaker name"
            );
            // The pin posts `key.ToString()`, the canonical text, and the
            // handler reads it as a key (`PhloxListenManager.cs` 766).
            assert_eq!(event.key, speaker.to_string(), "the listen's speaker key");
            assert_eq!(
                event.message.as_bytes(),
                message.as_bytes(),
                "the {}-byte line the listen carried is not the line spoken",
                message.len()
            );
        }
    }
}
