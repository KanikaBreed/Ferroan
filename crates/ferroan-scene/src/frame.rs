// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The region frame thread. [D6](../../../docs/DECISIONS.md) keeps it off the
//! async runtime. It ticks at the shipped `FrameTime` and still answers height
//! and layer queries. Each tick steps every avatar that is not sitting on the
//! ground. Login, chat, a local teleport and a hop completion store the pose.
//! An `AgentUpdate` stores movement intent. Teleport packets stay on the circuit.
//!
//! A call that needs an answer goes on the request channel and returns a
//! [`Pending`] reply, a tokio oneshot the async caller awaits.
//! [`TerrainFrame::object_say`] is the exception: the caller blocks on a
//! standard-library channel, one call is in flight, and that wait is not the
//! test-only `blocking_wait`. Each circuit has at most one
//! [`Pending`] outstanding, so that channel is bounded by the circuits.
//! `AgentUpdate`, `SetAlwaysRun` and the
//! child flag are posted with no answer on the bounded inbound queue, behind
//! one coalesced wake. Every request first applies the posts already queued,
//! so one caller's calls apply in the order it made them. The serve's end
//! removes the presence, so a later login starts fresh.
//!
//! Each tick posts one physics heartbeat while physics is enabled and reads
//! the pose only after that reply. A disabled interval skips the heartbeat.
//! Objects, presences and the frame count still run. A script ray and a body
//! insert stay queued, and a sample still reaches the worker. The next
//! successful simulate answers that ray and inserts that body before the step
//! (`JoltScene.cs` 2802–2811). A failed heartbeat leaves both queued. The pose
//! is not written onto avatars. The stand-in still steps them.
//!
//! Each tick also ends a script frame ([`FrameScriptClock`]): the frame's
//! physics dilation and the reporter's latest unrounded sim FPS are posted to
//! the script thread, which folds the script time measured since the last
//! tick. The tick adds one frame to the reporter's shared sums and leaves the
//! scene part of the next report there. The reporter's own timer
//! (`crate::sim_stats`) closes an interval every three seconds, also while
//! the frame is stalled, and publishes one `SimStats` to every root viewer's
//! feed (`Scene.SendSimStatsPackets`, `Scene.cs` 2118–2123). The script
//! thread fills `ActiveScripts`, `ScriptMS` and `ScriptEps` into that report.
//! A cached position read must not call `Physics::sample`: that call waits
//! for the step, as `TryGetBodyState` does.
//!
//! After each tick the frame runs `ScenePresence.Update`'s terse test on every
//! attached viewer's avatar ([`crate::terse`]) and offers a due update to
//! every attached viewer's feed. The circuit drains its feed. Arrivals,
//! `SendInitialData` and departures also queue the other avatars' full
//! updates, appearances and kills on the feeds ([`crate::avatars`]). Every
//! 50th frame each open viewer gets the minimap dots ([`crate::coarse`]).
//! Each frame ends with `RegionHeartbeatEnd`: every root's animator updates
//! on every second one ([`crate::animation`]). A departure carries the live
//! animator for `CopyTo`, a hop completion applies the sender's (`CopyFrom`),
//! and a hop away that arrived resets it (`MakeChildAgent`).
//!
//! The circuit queues one `ParcelProperties` element after
//! `AgentMovementComplete`. A zero-flag initial-data gate and a walk onto
//! another parcel each queue one as well. That walk also runs
//! `ParcelCrossCheck` when the parcel id changes, one mover at a time.
//! The box was stored when the land was loaded. The frame and circuit share avatar local IDs as in
//! `Source/OpenSim.Region.Framework/Scenes/{SceneBase,ScenePresence}.cs`
//! at Tranquillity `c401bceecd1684832ae8ba86a31b5ee01a4ded7b`.
//!
//! Child neighbours are decided here and carried out elsewhere. Arrival and
//! the child half of `CheckForSignificantMovement` only `try_send` a
//! [`ChildNotice`]. The 16 m significant-movement trigger is not this path.
//! HTTP stays off this thread.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ferroan_config::Config;
use ferroan_diag::{
    Action, Hit, Kind, PHYSICS_REQUEST_QUEUE, REGION_APPEARANCE_SAVES, REGION_CHILD_NOTICES,
    REGION_CROSS_JOBS, REGION_GIVE_JOBS, REGION_INVENTORY_REZ_JOBS, REGION_SCENE_INBOUND,
    REGION_TAKE_JOBS, SCRIPT_CHAT_BYTES, SCRIPT_CHAT_NAME, SCRIPT_REZ_REQUESTS, hit, refuse,
};
use ferroan_physics::{
    HeldWork, Physics, PlacedBody, Pose, REQUEST_QUEUE, RayReply, Refusal, StepView,
    console_physics, statistics_fps_factor,
};
use ferroan_protocol::msgs::ChatFromSimulator;
use ferroan_scripting::{
    EngineLayout, ExecError, HostSay, OsslGate, RegionClock, RegionSink, RezError, RezRouting,
    ScriptThread,
};
use glam::Vec3;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::animation::{Anim, AnimationTransfer};
use crate::avatars::{AvatarFull, AvatarLook, AvatarPacket, block_rotation};
use crate::client_flags::{LinksetPermissions, PermissionMode};
use crate::coarse::{self, COARSE_EVERY_FRAMES, CoarseState};
use crate::compress::{self, TerrainLayer};
use crate::culling::CullSettings;
use crate::entity_queue::{FULL_UPDATE, FULL_UPDATE_WITH_ANIM};
use crate::error::TerrainError;
use crate::health::{AvatarHealth, DamageBatch, DamageListener, DamageOutcome};
use crate::height::{DEFAULT_HEIGHT, Heightmap, movement_z};
use crate::inventory_rez;
use crate::inventory_transfer;
use crate::link;
use crate::money::{MoneyAction, PayPriceAction};
use crate::motion::{Body, Motion, MotionUpdate, ReturnData, clock_ms};
use crate::object_change::{self, Offer, PrimEdit};
use crate::object_permissions::{ActionPermissions, ActionTarget, ObjectAction, PresenceState};
use crate::prim_update::StoredPrimUpdate;
use crate::prioritizer::{PriorityEntity, PriorityViewer, best_avatar_responsiveness};
use crate::region_start::{RegionScriptItem, RegionScriptOutcome, decide, stored_item};
use crate::rez::{self, RezRequest, clean_string};
use crate::set_appearance::{
    AppearanceSave, SetAppearanceInput, apply_size, apply_texture_entries, apply_visual_params,
};
use crate::sim_stats::{LiveScene, Reporter, STATS_INTERVAL, StatsShared};
use crate::stored_scene::{LinkMember, StoredScene};
use crate::terse::{
    AvatarBoard, AvatarTerse, InitialData, InitialStep, LastSent, UNIT_W, ViewerFeed, look_at,
};
use crate::{ObjectGroup, ObjectPart, PhysicsScaleLimits, PrimScaleLimits, walk};

/// `Constants.MinSimulationHeight`.
const MIN_HEIGHT: f32 = -100.0;
/// `Constants.MaxSimulationHeight`.
const MAX_HEIGHT: f32 = 50_000.0;
/// Substituted when a local teleport offset is outside the region.
const EMERGENCY: [f32; 3] = [128.0, 128.0, 128.0];
/// The region size the minimap scales to. `ferroan-region` refuses any
/// other size.
const REGION_SIZE: [u32; 2] = [256, 256];
/// `TeleportFlags.IsFlying`.
pub const TELEPORT_IS_FLYING: u32 = 1 << 13;

/// Queues one `ParcelProperties` element for an agent. The region passes
/// `parcel-properties`, which is the name a limit readout shows.
pub type ParcelSender = Arc<dyn Fn(Uuid, &[u8]) + Send + Sync>;

/// Queues one event-queue element for an agent, the shape [`ParcelSender`] has.
/// The region points it at the recipient's own queue with the caller name a
/// limit readout shows; Q625's give path passes `inventory-give`.
pub type GiveSender = Arc<dyn Fn(Uuid, &[u8]) + Send + Sync>;

/// A same-region teleport the circuit already accepted. The frame applies the
/// landing (`TeleportAgentWithinRegion`) and stores the pose. The circuit
/// sends the packets.
#[derive(Clone, Copy, Debug)]
pub struct LocalTeleport {
    pub position: [f32; 3],
    pub look_at: [f32; 3],
    pub half_height: f32,
    pub default_landing: [f32; 3],
    pub size_x: f32,
    pub size_y: f32,
    pub flags: u32,
}

/// What a local teleport stored, plus the look and flags the packet uses.
/// The flags gain `IsFlying` when the avatar was flying.
#[derive(Clone, Copy, Debug)]
pub struct TeleportStored {
    pub pose: Presence,
    pub look_at: [f32; 3],
    pub flags: u32,
}

/// The returning `UpdateAgent` for a hop completion.
#[derive(Clone, Debug)]
pub struct HopReturn {
    pub position: [f32; 3],
    pub look_at: [f32; 3],
    pub data: ReturnData,
}

/// Shipped `[Startup] FrameTime`. The scene constructor's 0.0908 applies only
/// before that ini read (`Scene.cs` lines 863 and 1145 at pin `c401bceecd`).
pub const FRAME_TIME: f32 = 0.0909;

/// Waiting scene posts. C# `packetInbox` is unbounded. Height queries do not
/// use this queue.
pub const SCENE_INBOUND: usize = 256;

/// `AvatarFactoryModule.m_sendtime`: seconds before `QueueAppearanceSend`'s
/// broadcast fires. The shipped default; `[Appearance] DelayBeforeAppearanceSend`
/// overrides it in C# and is not read here (D171).
pub const APPEARANCE_SEND_DELAY: Duration = Duration::from_secs(2);
/// `AvatarFactoryModule.m_savetime`: seconds before `QueueAppearanceSave`'s
/// row write fires. The shipped default; `[Appearance] DelayBeforeAppearanceSave`
/// overrides it in C# and is not read here (D171).
pub const APPEARANCE_SAVE_DELAY: Duration = Duration::from_secs(5);
/// Appearance save jobs the frame has made due and the region's save worker has
/// not taken (`region.appearance-saves`). One job is one agent's deferred row
/// write. C#'s save queue is a `ConcurrentDictionary` of one entry per agent run
/// on an unbounded pool; Ferroan bounds the hand-off so a stalled save worker
/// cannot grow it without limit, and a job past this is refused and reported.
pub const APPEARANCE_SAVE_JOBS: usize = 64;

/// Phlox `MaxChatBytes`. The API cut, before the viewer field shortens it.
const OBJECT_SAY_BYTES: usize = 1024;
/// `StringToBytes1024`: the message field, terminator included.
const OBJECT_SAY_FIELD: usize = 1024;
/// `osUTF8Getbytes` destination for the sender name, terminator included.
const OBJECT_SAY_NAME: usize = 255;
/// `ChatSourceType.Object`.
const SOURCE_OBJECT: u8 = 2;
/// `ChatTypeEnum.Say`.
const CHAT_SAY: u8 = 1;
/// `ChatAudibleLevel.Fully`.
const AUDIBLE_FULLY: u8 = 1;
/// The refusal `BuySellModule.ObjectSaleInfo` sends when
/// `CanSellObject` refuses (`BuySellModule.cs` 93). `SendAgentAlertMessage`
/// adds the leading slash the pin adds for a non-modal alert.
const SELL_DENIED: &str = "You don't have permission to set object on sale";

/// Clears the object-say flag when the blocking call returns, including
/// [`TerrainError::Stopped`].
struct SayFlight<'a>(&'a AtomicBool);

impl Drop for SayFlight<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Phlox `CapUtf8Bytes`. A character the cut would split is dropped whole.
fn cap_object_say(message: &str) -> &str {
    let bytes = message.as_bytes();
    if bytes.len() <= OBJECT_SAY_BYTES {
        return message;
    }
    let mut cut = OBJECT_SAY_BYTES;
    while cut > 0 && (bytes[cut] & 0xC0) == 0x80 {
        cut -= 1;
    }
    let observed = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let configured = u64::try_from(OBJECT_SAY_BYTES).unwrap_or(u64::MAX);
    hit(&Hit {
        id: SCRIPT_CHAT_BYTES,
        kind: Kind::Hard,
        configured,
        observed,
        action: Action::Truncate,
        route: "object-say",
        agent_id: None,
    });
    &message[..cut]
}

/// `Utils.StringToBytes` with a maximum that includes the terminator.
/// A U+0000 ends the text before it is encoded. Nothing written is an empty
/// field. A nonempty field ends with one NUL and never holds more than
/// `max_with_nul` bytes.
fn message_field(text: &str, max_with_nul: usize) -> Vec<u8> {
    if text.is_empty() || max_with_nul == 0 {
        return Vec::new();
    }
    let room = max_with_nul - 1;
    let mut out = Vec::new();
    let mut cut = false;
    for ch in text.chars() {
        if ch == '\0' {
            break;
        }
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        if out.len() + encoded.len() > room {
            cut = true;
            break;
        }
        out.extend_from_slice(encoded.as_bytes());
    }
    if cut {
        hit(&Hit {
            id: SCRIPT_CHAT_BYTES,
            kind: Kind::Hard,
            configured: u64::try_from(max_with_nul).unwrap_or(u64::MAX),
            observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
            action: Action::Truncate,
            route: "object-say",
            agent_id: None,
        });
    }
    if out.is_empty() {
        return Vec::new();
    }
    out.push(0);
    out
}

/// `Util.osUTF8Getbytes` with a terminator and a destination of `max_with_nul`
/// bytes. Only the first `max_with_nul - 1` UTF-16 code units are read, and
/// the encoded bytes stop on a character boundary inside that same room. An
/// empty result is an empty field. A nonempty field ends with a NUL unless
/// the encoded bytes already did.
fn name_field(text: &str, max_with_nul: usize) -> Vec<u8> {
    if text.is_empty() || max_with_nul == 0 {
        return Vec::new();
    }
    let room = max_with_nul - 1;
    let mut units_left = room;
    let mut out = Vec::new();
    let mut cut = false;
    for ch in text.chars() {
        let units = ch.len_utf16();
        if units > units_left {
            cut = true;
            break;
        }
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        if out.len() + encoded.len() > room {
            cut = true;
            break;
        }
        units_left -= units;
        out.extend_from_slice(encoded.as_bytes());
    }
    if cut {
        hit(&Hit {
            id: SCRIPT_CHAT_NAME,
            kind: Kind::Hard,
            configured: u64::try_from(max_with_nul).unwrap_or(u64::MAX),
            observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
            action: Action::Truncate,
            route: "object-say",
            agent_id: None,
        });
    }
    if out.is_empty() {
        return Vec::new();
    }
    if out.last().is_some_and(|byte| *byte != 0) {
        out.push(0);
    }
    out
}

/// Waiting child notices. Pin8's queue is unbounded. A full queue rolls a
/// movement pass back and defers an arrival.
pub const CHILD_NOTICE_QUEUE: usize = 64;

/// Per-avatar pose owned by the frame thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presence {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    pub control_flags: u32,
    pub draw_distance: f32,
}

/// A presence as admission and tests read it. `child` is the child-agent flag.
/// `actor` is the physics actor. A view child has the flag and no actor.
/// `camera` is `CameraPosition`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    pub pose: Presence,
    pub child: bool,
    pub actor: bool,
    pub camera: [f32; 3],
}

/// One inbound child `AgentPosition` after the source-cell shift.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChildViewUpdate {
    pub position: [f32; 3],
    pub camera: [f32; 3],
    pub far: f32,
}

/// What the frame stored for that update. `applied` is false when the seated
/// agent is not a child: the pose stays, and the caller still returns success.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChildViewStored {
    pub applied: bool,
    pub pose: Presence,
    pub camera: [f32; 3],
    pub reprioritized: bool,
}

/// `ScenePresence.CHILDUPDATES_TIME` at Pin8 `c401bceecd` (line 194).
const CHILD_UPDATES_MS: i64 = 2_000;
/// Arrival stores `EnvironmentTickCount() + 10000` (lines 2577 and 4400).
const CHILD_ARRIVAL_STAMP_MS: i64 = 10_000;
/// `Util.EnvironmentTickCountMask + 1` (`Util.cs` 3610 and 3623). A negative
/// tick difference is this wrap, not a hold.
const CHILD_TICK_MODULUS: i64 = 0x4000_0000;
/// Shipped `[InterestManagement] ReprioritizationInterval` at Pin8
/// `c401bceecd`. `RegionServerDefaults.ini` 2756 sets 2000.0, and the region
/// constructor reads it (`Scene.cs` 1195–1196). The 5000 at 1270 is only the
/// base constructor, before that read. A region may install another finite
/// value. The distance below is the floor after that same constructor.
const REPRIORITIZE_INTERVAL_MS: i64 = 2_000;
/// `m_minReprioritizationDistance` (`Scene.cs` 806). `RootReprioritizationDistance`
/// is clamped up to this (1199–1201). The shipped file sets 10.0, so the
/// effective distance is 32 m.
const REPRIORITIZE_DISTANCE: f32 = 32.0;
/// `SendInitialData` stores `EnvironmentTickCount() + 15000`
/// (`ScenePresence.cs` 4389). `EnvironmentTickCountSubtract` wraps that
/// future stamp (`Util.cs` 3620–3623), so the delay does not hold (TB155, D113).
const REPRIORITIZE_INITIAL_DELAY_MS: i64 = 15_000;
/// `CHILDAGENTSCHECK_MOVEMENT`, the square of 32 m (line 193).
const CHILD_CHECK_DISTANCE_SQ: f32 = 1024.0;
/// `CHILDUPDATES_MOVEMENT`, the square of 10 m (line 192).
const CHILD_UPDATE_DISTANCE_SQ: f32 = 100.0;
/// View and draw changes use a strict 32 m threshold (lines 4757 and 4790).
const CHILD_RANGE_CHANGE: f32 = 32.0;
/// `AvatarAppearance` height when the viewer has not stored one.
const CHILD_DEFAULT_HEIGHT: f32 = 1.9;
/// Shipped `MinRegionViewDistance` / `MaxRegionViewDistance` until the
/// region installs its own limits.
const CHILD_VIEW_MIN: f32 = 96.0;
const CHILD_VIEW_MAX: f32 = 255.0;

/// Which neighbour pass the region task should run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildPass {
    /// `EnableChildAgents`: diff the visible set.
    Enable,
    /// `SendOutChildAgentUpdates`: `AgentPosition` for children already open.
    Position,
}

/// One child pass. The scene thread builds it and does not wait for HTTP.
#[derive(Clone, Debug)]
pub struct ChildNotice {
    pub agent: Uuid,
    pub pass: ChildPass,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub camera: [f32; 3],
    pub draw_distance: f32,
    pub height: f32,
    pub god: bool,
    /// When set, the region answers with [`TerrainFrame::settle_child`].
    /// An arrival sample does not settle, so it cannot clear a later pass.
    pub settle: bool,
    /// The pass this notice belongs to. A settle for another pass is ignored,
    /// which keeps the arrival stamp if an older pass finishes afterwards.
    pub epoch: u64,
}

/// What the child half of `CheckForSignificantMovement` would do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChildDue {
    None,
    Enable,
    Position,
}

/// Positions and ranges a settle can restore when the pass did not commit.
#[derive(Clone, Copy, Debug)]
struct ChildSnap {
    update_position: [f32; 3],
    check_position: [f32; 3],
    draw: f32,
    view: f32,
    god: bool,
}

/// The sample `due` compares with the gate. God is false on the frame;
/// the comparison still sees a change when a test supplies one.
struct ChildSample {
    now_ms: i64,
    child: bool,
    position: [f32; 3],
    draw: f32,
    view: f32,
    god: bool,
}

#[derive(Debug)]
struct ChildGate {
    last_ms: i64,
    update_position: [f32; 3],
    check_position: [f32; 3],
    last_draw: f32,
    last_view: f32,
    last_god: bool,
    busy: bool,
    armed: bool,
    known_other: bool,
    arrival_pending: bool,
    epoch: u64,
    inflight: u64,
    saved: Option<ChildSnap>,
}

impl Default for ChildGate {
    fn default() -> Self {
        Self {
            last_ms: 0,
            update_position: [0.0, 0.0, 0.0],
            check_position: [0.0, 0.0, 0.0],
            last_draw: 0.0,
            last_view: 0.0,
            last_god: false,
            busy: false,
            armed: false,
            known_other: false,
            arrival_pending: false,
            epoch: 0,
            inflight: 0,
            saved: None,
        }
    }
}

/// The region task's sender and the view-distance clamp, shared with the
/// scene thread. The scene thread only `try_lock`s the sender. The
/// reprioritization interval and distance are the shipped interest-management
/// values until the region installs its own.
struct ChildWatch {
    sender: std::sync::Mutex<Option<tokio::sync::mpsc::Sender<ChildNotice>>>,
    view_min: AtomicU32,
    view_max: AtomicU32,
    /// `[InterestManagement] ReprioritizationInterval`, in milliseconds.
    interval_ms: AtomicU32,
    /// `[InterestManagement] RootReprioritizationDistance`, already clamped.
    distance: AtomicU32,
}

impl ChildWatch {
    fn new() -> Self {
        Self {
            sender: std::sync::Mutex::new(None),
            view_min: AtomicU32::new(CHILD_VIEW_MIN.to_bits()),
            view_max: AtomicU32::new(CHILD_VIEW_MAX.to_bits()),
            interval_ms: AtomicU32::new((REPRIORITIZE_INTERVAL_MS as f32).to_bits()),
            distance: AtomicU32::new(REPRIORITIZE_DISTANCE.to_bits()),
        }
    }

    fn limits(&self) -> (f32, f32) {
        (
            f32::from_bits(self.view_min.load(Ordering::Relaxed)),
            f32::from_bits(self.view_max.load(Ordering::Relaxed)),
        )
    }

    fn set_reprioritize(&self, interval_ms: f32, distance: f32) {
        let interval_ms = if interval_ms.is_finite() {
            interval_ms
        } else {
            REPRIORITIZE_INTERVAL_MS as f32
        };
        let distance = if distance.is_finite() {
            distance.max(REPRIORITIZE_DISTANCE)
        } else {
            REPRIORITIZE_DISTANCE
        };
        self.interval_ms
            .store(interval_ms.to_bits(), Ordering::Relaxed);
        self.distance.store(distance.to_bits(), Ordering::Relaxed);
    }

    fn reprioritize(&self) -> (f32, f32) {
        (
            f32::from_bits(self.interval_ms.load(Ordering::Relaxed)),
            f32::from_bits(self.distance.load(Ordering::Relaxed)),
        )
    }
}

/// Where the departing avatar is, for a source hop: `ScenePresence.Flying`
/// and the camera center and rotations `CopyTo` sends (the body rotation
/// after `IsUsableRotation`, the camera from updates the filter kept).
#[derive(Clone, Debug, PartialEq)]
pub struct Departure {
    pub always_run: bool,
    pub flying: bool,
    /// `CopyTo`'s animations, default, implicit default and motion state.
    pub animations: AnimationTransfer,
    pub camera_center: [f32; 3],
    pub head_rotation: [f32; 4],
    pub body_rotation: [f32; 4],
}

/// What GridUser's logout reads when a presence leaves: `AbsolutePosition`
/// and `Lookat` (`ActivityDetector.OnConnectionClose`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leaving {
    pub position: [f32; 3],
    pub look_at: [f32; 3],
}

/// One viewer attached to the frame: the feed its circuit drains, the seed
/// flag `SendInitialData` waits for (`CapsFlags.SentSeeds`), whether its
/// circuit is open, and what the other viewers are told about its avatar.
pub struct ViewerLink {
    pub feed: Arc<ViewerFeed>,
    pub seeds_sent: Arc<AtomicBool>,
    /// `LLClientView.IsActive`: set once `UseCircuitCode` opened the circuit.
    /// C# has no client before that, so it sends the viewer no minimap dots.
    pub circuit_open: Arc<AtomicBool>,
    pub look: Arc<AvatarLook>,
    /// `TeleportFlags` from the accepted login. Zero asks for terrain and the
    /// overlay again at `SendInitialData` (`ScenePresence.cs` 4338).
    pub teleport_flags: u32,
    /// `CanDeleteObject` inputs for this viewer. The region sets `groups` at
    /// attach. `is_god` and `friend_roots` stay unset in production, as in
    /// Pin8: god mode is not granted, and the friend path is dead through TB96.
    pub rights: DeleteRights,
    /// `ScenePresence.IsViewerUIGod`, the viewer's parcel-hide exception
    /// (`GodController.cs` 129): the region sets it at attach from the
    /// controller's initial `viewergodlevel`, which `automatic_gods` without
    /// `implicit_gods` fills with the rights level. A viewer marked here is
    /// never hidden from, and a subject marked here crosses a border without
    /// losing the avatars on its parcels. The runtime viewer toggle
    /// (`RequestGodlikePowers`), the child `GodData` sync and `IsGod` itself
    /// are not ported on this row; they stay with a GodController row.
    pub viewer_god: bool,
}

/// God, group powers and friend modify grants for `CanDeleteObject`.
/// A restored group is never an attachment, so that input stays on the scene.
/// `is_god` and `friend_roots` stay unset in production. The region sets only
/// `groups` at attach, matching Pin8: god mode is not granted, and the friend
/// path is dead through TB96.
#[derive(Clone, Debug, Default)]
pub struct DeleteRights {
    pub is_god: bool,
    /// Group id to the powers from the login membership map.
    pub groups: HashMap<Uuid, u64>,
    /// Root ids for which `IsFriendWithPerms(object, owner)` is true.
    pub friend_roots: HashSet<Uuid>,
}

/// A root that hopped away has arrived at its destination
/// (`HasMovedAway`, then `MakeChildAgent`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovedAway {
    /// The destination is within view range: `HasMovedAway(true)`, which
    /// sends no kill outside a hidden parcel.
    pub near: bool,
    /// Roots with a child agent in the destination (`knowsNeighbourRegion`).
    /// `MakeChildAgent` does not kill the avatar on their viewers.
    pub known_by: Vec<Uuid>,
}

/// One answer from the frame thread. The call was already made.
#[derive(Debug)]
pub struct Pending<T>(oneshot::Receiver<T>);

impl<T> Pending<T> {
    /// Await the answer. A frame that stopped first is [`TerrainError::Stopped`].
    pub async fn wait(self) -> Result<T, TerrainError> {
        self.0.await.map_err(|_| TerrainError::Stopped)
    }

    /// Block this thread for the answer. For a plain thread off the async
    /// runtime only (a delivery thread, a test): it panics on a tokio
    /// worker. A frame that stopped first is [`TerrainError::Stopped`].
    pub fn blocking_wait(self) -> Result<T, TerrainError> {
        self.0.blocking_recv().map_err(|_| TerrainError::Stopped)
    }
}

fn backup_channel() -> (
    tokio::sync::mpsc::Sender<crate::persist::QueuedBackup>,
    tokio::sync::mpsc::Receiver<crate::persist::QueuedBackup>,
) {
    // A concurrency guard for the one writer task, not a sized cache.
    tokio::sync::mpsc::channel(4)
}

fn take_channel() -> (
    tokio::sync::mpsc::Sender<crate::take::TakeJob>,
    tokio::sync::mpsc::Receiver<crate::take::TakeJob>,
) {
    // The same guard for the one copy worker, sized by [`TAKE_JOBS`].
    tokio::sync::mpsc::channel(TAKE_JOBS)
}

fn appearance_channel() -> (
    tokio::sync::mpsc::Sender<AppearanceSave>,
    tokio::sync::mpsc::Receiver<AppearanceSave>,
) {
    // The guard for the one save worker, sized by [`APPEARANCE_SAVE_JOBS`].
    tokio::sync::mpsc::channel(APPEARANCE_SAVE_JOBS)
}
fn cross_channel() -> (
    tokio::sync::mpsc::Sender<crate::crossing::CrossJob>,
    tokio::sync::mpsc::Receiver<crate::crossing::CrossJob>,
) {
    // The frame admits at most [`crate::crossing::CROSS_JOBS`] crossings in
    // transit, so the channel never holds more.
    tokio::sync::mpsc::channel(crate::crossing::CROSS_JOBS)
}

fn pending<T>() -> (oneshot::Sender<T>, Pending<T>) {
    let (tx, rx) = oneshot::channel();
    (tx, Pending(rx))
}

/// Tests only: what a root's `SetInertiaData` post left behind — the stored
/// override and every pair the hand-offs forwarded to the worker. The
/// worker's empty virtual (`PhysicsActor.cs` 643–645) leaves no trace of a
/// forward, so this is the observation that the store and the hand-off ran.
#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(crate) struct InertiaObservation {
    /// The root's stored override as its part carries it: parsed and as the
    /// exact cell text the backup writer persists. `None` is a hidden or
    /// unknown root; the inner `None`s a cleared override or one never set.
    pub(crate) stored: Option<(Option<crate::PhysicsInertia>, Option<String>)>,
    /// Every `(root, data)` pair [`submit_inertia`] has forwarded, in
    /// hand-off order.
    pub(crate) forwarded: Vec<(u32, ferroan_physics::InertiaData)>,
}

enum Request {
    CameraReply {
        agent: Uuid,
        viewer: u32,
        ray: ferroan_physics::CameraReply,
    },
    Height {
        x: f32,
        y: f32,
        reply: oneshot::Sender<f32>,
    },
    Layers {
        reply: oneshot::Sender<Vec<TerrainLayer>>,
    },
    Read {
        agent: Uuid,
        reply: oneshot::Sender<Option<Presence>>,
    },
    ViewerGod {
        agent: Uuid,
        reply: oneshot::Sender<Option<bool>>,
    },
    Motion {
        agent: Uuid,
        reply: oneshot::Sender<Option<Motion>>,
    },
    Frames {
        reply: oneshot::Sender<u64>,
    },
    /// The pose from the latest physics heartbeat. Empty until the first tick.
    #[cfg(test)]
    PhysicsPose {
        reply: oneshot::Sender<Pose>,
    },
    /// The console `physics` key. `bool.TryParse` on `token` sets the flag.
    SetPhysics {
        token: String,
        reply: oneshot::Sender<bool>,
    },
    /// The flag without changing it. The estate path reads this when the
    /// commands module is absent.
    PhysicsFlag {
        reply: oneshot::Sender<bool>,
    },
    /// One script ray for the next simulate. The answer waits for that step.
    QueueRay {
        reply: oneshot::Sender<Result<RayReply, Refusal>>,
    },
    /// One body inserted before the next simulate. The answer is the view
    /// after that step.
    QueueBody {
        placed: PlacedBody,
        reply: oneshot::Sender<Result<StepView, Refusal>>,
    },
    /// Count one ray that simulate has not taken. Tests only.
    #[cfg(test)]
    NotePendingRay {
        reply: oneshot::Sender<u32>,
    },
    /// The rays still waiting. Tests only.
    #[cfg(test)]
    PendingRays {
        reply: oneshot::Sender<u32>,
    },
    /// The pose of the last heartbeat that answered held work. Tests only.
    #[cfg(test)]
    HeldAnsweredPose {
        reply: oneshot::Sender<Option<Pose>>,
    },
    /// `Physics::sample` on the worker. Tests only. Skipping the heartbeat
    /// must not stop this reply.
    #[cfg(test)]
    SamplePhysics {
        reply: oneshot::Sender<Result<Pose, Refusal>>,
    },
    /// The water plane the worker's scene stores. Tests only: the region
    /// entry reads back what `SetWaterLevel` pushes (`JoltScene.cs` 3691-3695).
    #[cfg(test)]
    SceneWaterHeight {
        reply: oneshot::Sender<Result<f32, ferroan_physics::NativeError>>,
    },
    /// The height the worker's retained field reads at region XY. Tests only:
    /// the startup map is checked through the scene-owned field, as
    /// `TerrainHeightAt` reads it (`JoltScene.cs` 195-210). The terrain tick
    /// stores only until a caller runs it, and the tick's
    /// `PhysicsScene.SetTerrain` step (`TerrainModule.cs` 949-960) lands with
    /// that caller.
    #[cfg(test)]
    SceneTerrainHeight {
        x: f32,
        y: f32,
        reply: oneshot::Sender<Result<f32, ferroan_physics::NativeError>>,
    },
    /// `SceneObjectGroup.GetInertiaData` (`SceneObjectGroup.cs` 6547–6571)
    /// over the worker's readouts for the group's parts. Tests only: Q530's
    /// OSSL bodies are what call it in a region, as `SceneWaterHeight` waits
    /// for the region's read-back. `None` is an unknown or hidden part.
    #[cfg(test)]
    GetInertiaData {
        local_id: u32,
        reply: oneshot::Sender<Result<Option<crate::PhysicsInertia>, ferroan_physics::NativeError>>,
    },
    /// Tests only: the stored override at one root and the forwards the
    /// hand-offs have made, so a `SetInertiaData` post's store and forward
    /// are observed rather than inferred from the get's answer. The run loop
    /// answers it after it has drained every post made before the call and
    /// handed the queue to the worker.
    #[cfg(test)]
    InertiaState {
        root: u32,
        reply: oneshot::Sender<InertiaObservation>,
    },
    /// The serve ended. `owner` removes only that generation's presence.
    /// `None` removes whatever is seated.
    Remove {
        agent: Uuid,
        owner: Option<Uuid>,
        reply: oneshot::Sender<Option<Leaving>>,
    },
    /// A viewer's feed. The answer is the avatar's local id.
    Attach {
        agent: Uuid,
        link: ViewerLink,
        reply: oneshot::Sender<u32>,
    },
    /// Seat a login pose for chat. The actor waits for the arrival.
    /// An existing child agent keeps its pose. `owner` is the circuit generation.
    Pose {
        agent: Uuid,
        pose: Presence,
        owner: Uuid,
        reply: oneshot::Sender<Presence>,
    },
    /// Seat a neighbour view child at the posted start. No physics actor and
    /// no `made_child`: the first `SendInitialData` still runs.
    ViewChild {
        agent: Uuid,
        pose: Presence,
        owner: Uuid,
        reply: oneshot::Sender<Presence>,
    },
    /// `IncomingUpdateChildAgent(AgentPosition)` for a seated agent.
    /// `None` is a missing presence or a non-finite child position.
    ChildPosition {
        agent: Uuid,
        update: ChildViewUpdate,
        reply: oneshot::Sender<Option<ChildViewStored>>,
    },
    /// `MakeChildAgent`: child, no actor, and `made_child` when a viewer is
    /// attached. The position stays where it is.
    MakeChild {
        agent: Uuid,
        reply: oneshot::Sender<()>,
    },
    /// The stored pose and the child and actor flags.
    Seat {
        agent: Uuid,
        reply: oneshot::Sender<Option<Seat>>,
    },
    /// An arrival: the record with an actor at rest, or this pose when
    /// there is no record yet, turned to the look the arrival packet sends.
    Arrive {
        agent: Uuid,
        pose: Presence,
        look_at: [f32; 3],
        reply: oneshot::Sender<Presence>,
    },
    /// The parcel element after `AgentMovementComplete`.
    InitialLand {
        agent: Uuid,
        reply: oneshot::Sender<()>,
    },
    /// A hop away reached its destination.
    MovedAway {
        agent: Uuid,
        away: MovedAway,
        reply: oneshot::Sender<()>,
    },
    Places {
        agents: Vec<Uuid>,
        reply: oneshot::Sender<HashMap<Uuid, [f32; 3]>>,
    },
    /// The stored prim for one object say. The caller blocks on `reply`.
    ObjectSay {
        source: Uuid,
        reply: Sender<Option<([f32; 3], String, Uuid)>>,
    },
    Teleport {
        agent: Uuid,
        request: LocalTeleport,
        reply: oneshot::Sender<TeleportStored>,
    },
    Complete {
        agent: Uuid,
        hop: HopReturn,
        reply: oneshot::Sender<Presence>,
    },
    Departure {
        agent: Uuid,
        reply: oneshot::Sender<Option<Departure>>,
    },
    /// The crossing worker's answer for one crossing. `crossed` is a
    /// successful `CreateObject`.
    CrossDone {
        root: u32,
        crossed: bool,
    },
    /// The region finished one settle-bearing child pass.
    ChildSettled {
        agent: Uuid,
        epoch: u64,
        committed: bool,
    },
    /// The last enable saw at least one neighbour other than this region.
    ChildKnown {
        agent: Uuid,
        others: bool,
    },
    /// Install the sink that queues `ParcelProperties`.
    ParcelOut {
        send: ParcelSender,
        reply: oneshot::Sender<()>,
    },
    /// `RegionSettings.ObjectBonus`, `RegionInfo.ObjectCapacity`, the region
    /// flags and `EstateSettings.TaxFree` for every later element.
    /// `[Startup] enableflyslow`, checked by the region's config.
    FlySlow {
        fly_slow: bool,
        reply: oneshot::Sender<()>,
    },
    /// `Scene.m_useTrashOnDelete` (`Scene.cs` 272, `[Startup] UseTrashOnDelete`).
    UseTrashOnDelete {
        use_trash: bool,
        reply: oneshot::Sender<()>,
    },
    /// One copied item's `UpdateCreateInventoryItem` reply, posted by the
    /// region's copy worker after the item was added
    /// (`InventoryAccessModule.cs` 623–640). The frame resolves the recipient
    /// — the deleter when it owns the item, the item owner's presence
    /// otherwise — and seats the packet. No answer: the worker does not wait
    /// on the delivery.
    InventoryCreateUpdate {
        deleter: Uuid,
        item: crate::create_update::CreateUpdateItem,
    },
    /// The module's own refusal of an offered bucket, and a refused give's
    /// text: `SendAgentAlertMessage(text, false)` to the sender
    /// (`InventoryTransferModule.cs` 174, 221 and 234).
    GiveAlert {
        agent: Uuid,
        text: String,
    },
    /// One admitted offer's answer, posted by the region's give worker with the
    /// job it took. No answer: the worker does not wait on the delivery, as
    /// [`Self::inventory_create_update`] does not.
    GiveDone {
        job: inventory_transfer::GiveJob,
        outcome: inventory_transfer::GiveOutcome,
    },
    /// Install the sink a given copy's bulk-update element is queued through,
    /// beside [`Request::ParcelOut`].
    GiveOut {
        send: GiveSender,
        reply: oneshot::Sender<()>,
    },
    /// `RegionInfo.RegionSettings.RegionUUID` for an outgoing instant message,
    /// installed beside [`Request::ParcelRegion`].
    ImRegion {
        region_id: Uuid,
        reply: oneshot::Sender<()>,
    },
    /// Parsed interest settings. Culling is on only when the ini asks for it
    /// and the viewer object cache is off.
    Interest {
        settings: CullSettings,
        reply: oneshot::Sender<()>,
    },
    /// `RegionSettings.WaterHeight` for later rez placement. A missing row
    /// leaves [`rez::DEFAULT_WATER_HEIGHT`].
    WaterHeight {
        height: f32,
        reply: oneshot::Sender<()>,
    },
    /// `RegionInfo.RegionSettings.AllowDamage` (`RegionSettings.cs` 148–152),
    /// the region flag the script rows gate damage on (`LSLSystemAPI.cs` 13287,
    /// 20164 and 21741; `OSSL_Api.cs` 3840). `None` reads the stored value back.
    AllowDamage {
        allow_damage: Option<bool>,
        reply: oneshot::Sender<bool>,
    },
    /// The delivery the two script events go through (`EventManager.cs` 2513 and
    /// 2527, subscribed by `PhloxEngine.cs` 456–457). `None` removes it, which
    /// leaves the door with the pin's null-handler case.
    DamageListener {
        listener: Option<Arc<dyn DamageListener>>,
        reply: oneshot::Sender<()>,
    },
    /// `ScenePresence.Invulnerable` (598–609) for one presence. The pin's writer
    /// is `LandObject.cs` 492–495 and 1018–1045, which reads the region flag and
    /// the parcel's `AllowDamage`; Ferroan has no land module, so the region
    /// writes the flag through this and the parcel half is a gap
    /// (`docs/found/Q572.md`).
    Invulnerable {
        agent: Uuid,
        invulnerable: bool,
        reply: oneshot::Sender<()>,
    },
    /// `ScenePresence.ApplyDamage` for one presence (5818–5855), run on the frame
    /// thread beside the state it writes. The answer is what the viewer was told,
    /// or `None` when the guard, an empty batch or the bound took it.
    Damage {
        agent: Uuid,
        batch: DamageBatch,
        announce: bool,
        /// The thread that raised the damage, captured where the request is built
        /// and not on the frame thread that answers it (`PhloxEngine.cs` 1877's
        /// script-thread skip).
        caller: ThreadId,
        reply: oneshot::Sender<Option<DamageOutcome>>,
    },
    ParcelRegion {
        region: crate::parcels::ParcelRegion,
        reply: oneshot::Sender<()>,
    },
    /// The resolved `[Economy]` section, installed before logins (Q614).
    MoneyConfig {
        config: crate::money::MoneyModuleConfig,
        reply: oneshot::Sender<()>,
    },
    /// The resolved `[NPC]` section, installed before logins (Q627).
    NpcConfig {
        config: crate::npc::NpcModuleConfig,
        reply: oneshot::Sender<()>,
    },
    /// `Scene.AddNewAgent(npcAvatar, PresenceType.Npc)`: seat an NPC root
    /// presence with no viewer circuit (Q627). P5.41's `CreateNPC` drives it.
    /// The answer is `None` when the NPC module is off, which is the
    /// registration gate of `AddRegion` (`NPCModule.cs` 78–82): a region with
    /// no `[NPC]` section has no `INPCModule`, so no create path exists and
    /// nothing is seated.
    AddNpc {
        agent: Uuid,
        pose: Presence,
        reply: oneshot::Sender<Option<Presence>>,
    },
    /// `ParcelPropertiesRequest`. The answer follows the queued elements.
    ParcelProperties {
        agent: Uuid,
        query: crate::parcels::PropertiesRequest,
        reply: oneshot::Sender<()>,
    },
    /// `[Startup] UseSceneBackup` and the persistence window.
    InstallBackup {
        policy: crate::persist::BackupPolicy,
        reply: oneshot::Sender<()>,
    },
    /// `Backup(true)`. The batch is collected here. The region task writes it.
    ForcedBackup {
        reply: oneshot::Sender<crate::persist::BackupBatch>,
    },
    /// `RequestMultipleObjects`. The answer follows the queued full updates.
    Objects {
        agent: Uuid,
        ids: Vec<u32>,
        reply: oneshot::Sender<()>,
    },
    /// `RegionInfo.RegionLocX` and `RegionLocY` for the stats report.
    RegionLocation {
        location: [u32; 2],
        reply: oneshot::Sender<()>,
    },
    /// The pair the last frame posted to the script thread.
    ScriptClock {
        reply: oneshot::Sender<RegionClock>,
    },
    /// Rez a default script on the script thread. The reply is its say.
    /// The ticket holds one `script.rez-requests` slot until the frame
    /// hands the rez on.
    RezScript {
        id: u64,
        source: Vec<u8>,
        lsl: bool,
        routing: RezRouting,
        reply: oneshot::Sender<Result<HostSay, RezError>>,
        _ticket: RezTicket,
    },
    /// Rez from the agent's inventory once the worker has the item and the
    /// asset. The reply is whether the item is consumed.
    RezInventory {
        agent: Uuid,
        rez: Box<inventory_rez::RezFromInventory>,
        reply: oneshot::Sender<bool>,
    },
    /// Stop counting a rezzed script. The reply is whether it was counted.
    DerezScript {
        id: u64,
        reply: oneshot::Sender<bool>,
    },
    /// One loaded prim's LSL item at this fresh region start. `source` is
    /// the item's asset bytes, already fetched. `parcel_allows` is the
    /// parcel's answer: false pauses the script with its events queued, as
    /// `PauseForParcel` does at the pin. `sink` takes every drive's says.
    /// The reply is the outcome.
    StartRegionScript {
        item: RegionScriptItem,
        source: Vec<u8>,
        parcel_allows: bool,
        sink: RegionSink,
        layout: EngineLayout,
        reply: oneshot::Sender<RegionScriptOutcome>,
    },
    /// Hold the frame so the next heartbeat's gap is this long. Tests only.
    #[cfg(test)]
    Stall {
        duration: Duration,
        reply: oneshot::Sender<()>,
    },
    Wake,
    Stop,
    /// Tests hold the rez follow-up so a drain can see the first block alone.
    #[cfg(test)]
    HoldRezFollow {
        hold: bool,
        reply: oneshot::Sender<()>,
    },
    /// Tests schedule every owed rez follow-up now, and release the hold.
    #[cfg(test)]
    ScheduleRezFollow {
        reply: oneshot::Sender<()>,
    },
}

/// Posts with no answer. These share the bounded inbound queue.
enum Inbound {
    /// The avatar is away, or has come back, for the physics tick.
    Child {
        agent: Uuid,
        child: bool,
    },
    Agent {
        agent: Uuid,
        update: MotionUpdate,
    },
    /// `AgentAnimation`: each block's id and `StartAnim`, in packet order.
    Animations {
        agent: Uuid,
        changes: Vec<(Uuid, bool)>,
    },
    AlwaysRun {
        agent: Uuid,
        always_run: bool,
    },
    /// `AgentSetAppearance`: the visual parameters, baked texture entry and size
    /// the viewer asks for. Applied to the look, then the deferred broadcast and
    /// row write are queued.
    Appearance {
        agent: Uuid,
        input: SetAppearanceInput,
    },
    /// `RegionHandshakeReply`. `flags` is `RegionInfo.Flags`.
    HandshakeReply {
        agent: Uuid,
        flags: u32,
    },
    /// `RequestObjectPropertiesFamily`. The frame queues the root.
    PropertiesFamily {
        agent: Uuid,
        object_id: Uuid,
        request_flags: u32,
    },
    /// `ObjectSelect`. The frame queues a property reply for each live part.
    ObjectSelect {
        agent: Uuid,
        local_ids: Vec<u32>,
    },
    /// `DeRezObject` Delete. Owner, root, and not an attachment.
    /// `destination_id` is the packet's `DestinationID`, which a delete's
    /// folder decision reads twice (`CreateItemForObject` 813–818 and
    /// 869–871); a delete with no destination carries the zero uuid.
    DeRezDelete {
        agent: Uuid,
        destination_id: Uuid,
        local_ids: Vec<u32>,
    },
    /// `DeRezObject` Take or TakeCopy. `destination_id` is the packet's
    /// `DestinationID`; a take uses it as the item's folder when nonzero.
    DeRezTake {
        agent: Uuid,
        take_copy: bool,
        destination_id: Uuid,
        local_ids: Vec<u32>,
    },
    /// Replace `CanDeleteObject` inputs captured for this viewer.
    DeleteRights {
        agent: Uuid,
        rights: DeleteRights,
    },
    /// `ObjectAdd`. The frame places the prim and offers a full update.
    /// The next frame schedules one later full update for every viewer.
    ObjectAdd {
        agent: Uuid,
        request: RezRequest,
    },
    /// `ObjectName`. A later properties reply carries the text.
    ObjectName {
        agent: Uuid,
        edits: Vec<(u32, String)>,
    },
    /// `ObjectDescription`. A later properties reply carries the text.
    ObjectDescription {
        agent: Uuid,
        edits: Vec<(u32, String)>,
    },
    /// `ObjectSaleInfo`. Every block in packet order: the addressed local id,
    /// the sale type and the price. The frame writes the root's sale fields,
    /// marks `HasGroupChanged`, and sends the root's properties back to the
    /// client that asked. A refused block gets the alert instead.
    ObjectSaleInfo {
        agent: Uuid,
        blocks: Vec<(u32, u8, i32)>,
    },
    /// `ObjectDeselect`. A still prim sends no terse update.
    ObjectDeselect {
        local_ids: Vec<u32>,
    },
    /// `MultipleObjectUpdate`. One block is one edit.
    ObjectChange {
        agent: Uuid,
        edits: Vec<PrimEdit>,
    },
    /// Texture, shape, extra parameters, click action or material.
    PrimAppearance {
        agent: Uuid,
        edits: Vec<crate::AppearanceEdit>,
    },
    /// `ObjectFlagUpdate`. One object. Dynamics stay on the later physics row.
    PrimFlags {
        agent: Uuid,
        edit: crate::PrimFlagEdit,
    },
    /// `ObjectPermissions`. One post carries every block. A spoofed agent was dropped.
    PrimPermissions {
        agent: Uuid,
        edits: Vec<crate::PrimFlagEdit>,
    },
    /// `SceneObjectGroup.SetInertiaData` for one part (`SceneObjectGroup.cs`
    /// 6573–6590). The frame stores the override on the group's root and the
    /// next hand-off forwards it to the worker, where the Jolt module's empty
    /// virtual writes nothing. Tests only: Q530's OSSL bodies are what call
    /// it in a region.
    #[cfg(test)]
    SetInertiaData {
        local_id: u32,
        data: crate::PhysicsInertia,
    },
    /// `ObjectLink`. The parent part, then the child parts in packet order.
    ObjectLink {
        agent: Uuid,
        parent: u32,
        children: Vec<u32>,
    },
    /// `ObjectDelink`. The requested part ids in packet order.
    ObjectDelink {
        agent: Uuid,
        local_ids: Vec<u32>,
    },
    /// `ObjectDuplicate`. One post carries every block; `group_id` is the
    /// packet's raw group, folded through the membership cache here as
    /// `IsGroupMember` does in the client.
    ObjectDuplicate {
        agent: Uuid,
        group_id: Uuid,
        offset: [f32; 3],
        flags: u32,
        local_ids: Vec<u32>,
    },
    /// `EconomyDataRequest`. `HandleEconomyDataRequest`
    /// (`LLClientView.cs` 11432–11435) reads no field of the packet and fires
    /// the event with the client alone. The frame answers with `EconomyData`
    /// only while the region registered the money module (Q614).
    EconomyDataRequest {
        agent: Uuid,
    },
    /// `MoneyBalanceRequest` with the circuit's client session and the ids the
    /// packet claims. `HandleMoneyBalanceRequest` (11426–11430) passes the
    /// packet's `AgentData` and `TransactionID` on; `LLUDPServer` has already
    /// dropped a packet whose ids disagree with the circuit's
    /// (1327–1330, `NeedValidateIDs`), and the module still compares and
    /// alerts on a mismatch (`SampleMoneyModule.cs` 329–347) (Q614).
    MoneyBalanceRequest {
        agent: Uuid,
        client_session: Uuid,
        request_agent: Uuid,
        request_session: Uuid,
        transaction_id: Uuid,
    },
    /// `RequestPayPrice` with the packet's `ObjectData.ObjectID` — the part's
    /// full id, which the viewer writes as the object's own uuid
    /// (`HandleRequestPayPrice`, `LLClientView.cs` 11437–11441, fires the
    /// event with that field alone). The packet carries no agent ids and
    /// sets no `NeedValidateIDs` (libopenmetaverse `_Packets_.cs`
    /// 28597–28608), so the circuit's id check does not touch it.
    /// `requestPayPrice` (`SampleMoneyModule.cs` 667–680) answers with the
    /// root part's pay price, or nothing when the agent is not a live root
    /// here or the part is absent (Q615).
    RequestPayPrice {
        agent: Uuid,
        object_id: Uuid,
    },
}

/// `m_reprioritizationBusy` and the last position, draw and tick
/// `checkRePrioritization` compares (`ScenePresence.cs` 1226–1233).
struct Interest {
    busy: bool,
    last_position: [f32; 3],
    last_draw: f32,
    last_ms: i64,
}

/// `RegionHandshakeReply.Flags` bit 1 (value 2). `GetViewerCaps` treats it as
/// an empty object cache. The bot's `0x7` sets it. Clearing it asks for probes.
pub const CACHE_EMPTY: u32 = 2;

struct Avatar {
    pose: Presence,
    body: Body,
    /// `ScenePresence`'s health, heal rate and invulnerability (Q572): 391–393,
    /// 598 and 1316. The heal tick reads it every frame and the door writes it.
    health: AvatarHealth,
    gate: ChildGate,
    /// `ScenePresence.PresenceType` (`ScenePresence.cs` 130–137), whose setter
    /// sets `IsNPC`. `Avatar::new` leaves it at [`PresenceType::User`], which is
    /// every presence the admission, hop and view-child paths seat, and `AddNpc`
    /// is the only writer of [`PresenceType::Npc`] (Q627). An NPC has no viewer
    /// circuit, so no hop or child of it can carry the kind.
    presence: crate::npc::PresenceType,
    /// `ScenePresence.currentParcelUUID`. Stamped at `CompleteMovement`
    /// from the parcel under the avatar, and again when a land update or a
    /// move of more than half a metre names a different parcel. Absent when
    /// no land is loaded, the position has none, or `MakeChildAgent` has
    /// zeroed it.
    parcel: Option<Uuid>,
    /// `ScenePresence.m_currentParcelHide`, set with the parcel id.
    /// `ParcelHideThisAvatar` reads this and does not scan the land.
    parcel_hide: bool,
    /// `ScenePresence.posLastMove`. Starts at the pose this avatar was built with.
    last_move: [f32; 3],
    interest: Interest,
    /// Circuit generation that seated this presence. A later generation's
    /// remove leaves it in place.
    owner: Uuid,
}

/// An attached viewer, the terse state of its avatar, and its minimap state.
struct Viewer {
    camera: crate::avatars::CameraConstraint,
    local_id: u32,
    link: ViewerLink,
    initial: InitialData,
    last: LastSent,
    coarse: CoarseState,
    /// True before any reply, and while handshake bit 1 (value 2) is set.
    /// Pin8 starts `m_viewerHandShakeFlags` at 0. This starts set. The
    /// difference is not on the wire: `SendInitialData` waits for the first reply.
    cache_empty: bool,
}

/// A camera ray on the physics worker, and the viewer it was cast for.
struct CameraWait {
    agent: Uuid,
    viewer: u32,
    reply: mpsc::Receiver<ferroan_physics::CameraReply>,
}

/// The presences, the attached viewers and the board their blocks read.
struct Scene {
    presences: HashMap<Uuid, Avatar>,
    viewers: HashMap<Uuid, Viewer>,
    board: AvatarBoard,
    local_ids: Arc<LocalIds>,
    watch: Arc<ChildWatch>,
    parcels: Option<Arc<crate::parcels::ParcelMap>>,
    parcel_out: Option<ParcelSender>,
    parcel_region: crate::parcels::ParcelRegion,
    /// The sink a given copy's bulk-update element is queued through
    /// (`EventQueueGetModule.SendBulkUpdateInventoryItem`, 466-516). The region
    /// points it at the recipient's own event queue, as it does
    /// [`Self::parcel_out`]. A missing sink logs and drops the element.
    give_out: Option<GiveSender>,
    /// `RegionInfo.RegionSettings.RegionUUID`, which the pin's
    /// `GridInstantMessage` constructor reads off the scene
    /// (`GridInstantMessage.cs` 96-99). It starts at the nil value and the
    /// region installs it once, through `Request::ImRegion`, from the resolved
    /// settings, and nothing takes it back.
    ///
    /// Its neighbour is not the same shape and this comment does not cover it:
    /// the constructor's other read, `RegionInfo.EstateSettings.ParentEstateID`,
    /// is [`Self::im_parent_estate_id`], which starts at
    /// [`inventory_transfer::DEFAULT_PARENT_ESTATE_ID`] and nothing on the
    /// region side changes. Of the three fields named here only
    /// [`Self::parcel_region`] keeps a capture default until the region
    /// installs it, and `im_region_id` is the one the region installs.
    im_region_id: Uuid,
    /// [`inventory_transfer::DEFAULT_PARENT_ESTATE_ID`], which nothing on the
    /// region side changes.
    im_parent_estate_id: u32,
    /// The region's money module (`SampleMoneyModule`), installed from the
    /// resolved `[Economy]` section before logins. The default is the shipped
    /// region: the module registered with the Nini-default prices.
    money: crate::money::MoneyModule,
    /// The region's NPC module (`NPCModule`), installed from the resolved
    /// `[NPC]` section before logins (Q627). The default is the shipped
    /// region: the section exists with every key commented, so the module is
    /// enabled with the Nini-default flags and the cap at its field initial.
    npc: crate::npc::NpcModule,
    /// Groups admitted at startup. The prim tally reads this set and the rezzed prims.
    groups: Arc<Vec<ObjectGroup>>,
    /// `LandObject.m_lastSeqId` for each local id, shared by every client.
    parcel_seq: HashMap<i32, i32>,
    objects: Arc<StoredScene>,
    /// `Scene.m_useFlySlow`, `[Startup] enableflyslow`.
    fly_slow: bool,
    /// `Scene.m_useTrashOnDelete`, `[Startup] UseTrashOnDelete`, true by
    /// default (`Scene.cs` 272). A `Delete` joins the deleter queue with
    /// trash on, or when a god deletes another owner's object
    /// (`Scene.Inventory.cs` 2962); with the key off and neither holding,
    /// `DeleteSceneObject(g, false)` removes the group at once.
    use_trash_on_delete: bool,
    /// `[InterestManagement]`. Off unless the ini turns culling on.
    interest: CullSettings,
    /// `RegionInfo.RegionSettings.WaterHeight`. Twenty until a stored row is installed.
    water_height: f32,
    /// A water height a `WaterHeight` request stored that the worker has not
    /// taken yet. The hand-off pushes it, as `SetWaterLevel`
    /// (`JoltScene.cs` 3691-3695) pushes the backend.
    water_pending: Option<f32>,
    /// Inertia overrides a `SetInertiaData` post stored that the worker has
    /// not taken yet, as `(root, data)` pairs. The hand-off pushes them to
    /// `Physics::set_inertia_data`, where the Jolt module's empty virtual
    /// writes nothing. Q530's OSSL bodies feed this queue; until then only
    /// tests post to it.
    inertia_pending: Vec<(u32, ferroan_physics::InertiaData)>,
    /// Tests only: every `(root, data)` pair [`submit_inertia`] has forwarded
    /// to the worker, in hand-off order. The worker accepts each value and
    /// writes nothing, so this record is the only observation that the
    /// hand-off ran.
    #[cfg(test)]
    inertia_forwarded: Vec<(u32, ferroan_physics::InertiaData)>,
    /// `RegionInfo.RegionSettings.AllowDamage`. False until the region installs
    /// the stored row, as `RegionSettings.cs` 148–152 defaults it.
    allow_damage: bool,
    /// The installed damage delivery, or `None` for the pin's null-handler case.
    damage_listener: Option<Arc<dyn DamageListener>>,
    /// Rezzed prims whose one follow-up is not yet offered. The instant is
    /// the earliest frame that may send it, so the rez's own tick does not
    /// merge it into the block still waiting.
    rez_follow: Mutex<Vec<(u32, Instant)>>,
    /// While set, only an explicit schedule sends the follow-up.
    #[cfg(test)]
    rez_follow_hold: bool,
    /// `Scene.PhysicsEnabled`. The constructor default is true. The estate
    /// and console keys change it through [`console_physics`].
    physics_enabled: bool,
    /// Script rays waiting for the next simulate (`JoltScene.cs` 2802–2811).
    /// A disabled frame leaves them. A failed heartbeat puts them back.
    held_rays: Vec<oneshot::Sender<Result<RayReply, Refusal>>>,
    /// Bodies inserted before that simulate. The reply is the post-step view.
    held_bodies: Vec<(PlacedBody, oneshot::Sender<Result<StepView, Refusal>>)>,
    /// `PhysicsScene.SupportsRayCast()`, read from the worker when it starts.
    camera_supported: bool,
    /// Camera rays `checkCameraCollision` made since the last submit. Each
    /// viewer has at most one ray in flight (`m_doingCamRayCast`).
    camera_out: Vec<(Uuid, u32, ferroan_physics::CameraRay)>,
    /// Submitted camera rays the worker has not answered yet. At most
    /// [`ferroan_physics::CAMERA_RAY_BACKLOG`]: a ray the worker answers at
    /// once is delivered at once, and the worker queues no more than that.
    camera_waiting: Vec<CameraWait>,
    /// The prims placed in the worker's region scene, by root, as they were
    /// placed.
    physics_placed: HashMap<u32, Vec<ferroan_physics::ScenePrim>>,
    /// Stand-in rays waiting for simulate. A disabled frame leaves them. Only
    /// a successful heartbeat clears them. This is not a queued simulator ray.
    #[cfg(test)]
    pending_rays: u32,
    /// The pose of the last heartbeat that answered a held ray or body.
    /// A test reads which heartbeat answered without racing the next one.
    #[cfg(test)]
    held_answered_pose: Option<Pose>,
    /// `Scene.TimeDilation`. The physics window, shared with each viewer's feed.
    time_dilation: Arc<AtomicU32>,
    /// Installed by the region. Off until then, so a bare scene does not back up.
    backup: crate::persist::BackupPolicy,
    backup_tx: tokio::sync::mpsc::Sender<crate::persist::QueuedBackup>,
    /// Keeps the channel open when no region task has taken the receiver.
    /// The value is held for its drop, so nothing reads it.
    _backup_hold: Option<tokio::sync::mpsc::Receiver<crate::persist::QueuedBackup>>,
    /// Set by the shutdown backup so a later tick does not queue an older batch.
    backup_stopped: bool,
    /// Admitted Take and TakeCopy jobs bound for the region's copy worker.
    take_tx: tokio::sync::mpsc::Sender<crate::take::TakeJob>,
    /// Keeps the take channel open when no region task has taken the receiver.
    /// The value is held for its drop, so nothing reads it.
    _take_hold: Option<tokio::sync::mpsc::Receiver<crate::take::TakeJob>>,
    /// Take jobs accepted and not yet taken by the copy worker — the
    /// `region.take-jobs` count. A [`TakeSlot`] is reserved before the frame
    /// copies any group; [`crate::take::TakeInbox`] frees one as the worker
    /// takes the job.
    take_waiting: Arc<AtomicUsize>,
    /// `AvatarFactoryModule.m_sendqueue` and `m_savequeue`: one entry per agent
    /// with an `AgentSetAppearance` change still awaiting its deferred broadcast
    /// or row write. An entry leaves when both its instants have fired.
    appearance: HashMap<Uuid, AppearanceTiming>,
    /// Appearance save jobs bound for the region's save worker. `None` until the
    /// region installs it, so a bare scene queues the broadcast and drops the row.
    save_tx: Option<tokio::sync::mpsc::Sender<AppearanceSave>>,
    /// Crossings bound for the region's crossing worker.
    cross_tx: tokio::sync::mpsc::Sender<crate::crossing::CrossJob>,
    /// Keeps the crossing channel open when no region task has taken the
    /// receiver, so a crossing the frame cannot hand on stays here. The value
    /// is held for its drop, so nothing reads it.
    _cross_hold: Option<tokio::sync::mpsc::Receiver<crate::crossing::CrossJob>>,
    /// Crossings in transit, by root local id: the root uuid and every part's
    /// local id. At most [`crate::crossing::CROSS_JOBS`].
    crossings: HashMap<u32, (Uuid, Vec<u32>)>,
    /// The reporter's frame sums and the script thread they reach.
    script_clock: FrameScriptClock,
    /// `WindModule` for this region (`[Wind]` and `[Weather]`), built from the
    /// region ini at open and ticked with the frame. The frame thread owns it.
    wind: crate::wind::WindModule,
}

/// One agent's deferred appearance broadcast and row write
/// (`m_sendqueue` / `m_savequeue`). An instant of `None` has fired or was never
/// queued; `QueueAppearanceSend` overwrites `send`, `QueueAppearanceSave` sets
/// `save` only when something changed.
#[derive(Clone, Copy, Debug)]
struct AppearanceTiming {
    send: Option<Instant>,
    save: Option<Instant>,
}

/// Default-script rezzes the frame has accepted and not yet handed to the
/// script thread (`script.rez-requests`). The request channel itself has no
/// cap, so this bounds the sources it holds.
pub const REZ_REQUESTS: usize = 64;

/// Take jobs the frame has accepted and the region's copy worker has not
/// taken yet (`region.take-jobs`). One job is one admitted `DeRezObjects`
/// call; C#'s deleter queue is unbounded, so this is a Ferroan bound. A full
/// queue refuses the call before any group is copied and before any kill, and
/// the prims stay.
pub const TAKE_JOBS: usize = 16;

/// `region.inventory-rez-jobs`: `RezObject` requests waiting for the region's
/// rez worker. C# runs each on the packet's own handler thread, unqueued.
pub const INVENTORY_REZ_JOBS: usize = 16;

/// Offers waiting for the region's give worker (`region.give-jobs`). C# runs
/// `Scene.GiveInventoryItem` to completion on the packet's own handler thread
/// (`InventoryTransferModule.cs` 161-271), so this is a Ferroan bound: the
/// frame thread does no I/O and the inventory service calls need a worker.
pub const GIVE_JOBS: usize = 16;

/// One `script.rez-requests` slot. Dropping it, when the frame has handled
/// the request or the channel is gone, frees the slot.
struct RezTicket(Arc<AtomicUsize>);

impl RezTicket {
    /// Take a slot, or refuse and report when [`REZ_REQUESTS`] are waiting.
    fn take(waiting: &Arc<AtomicUsize>) -> Option<Self> {
        let held = waiting.fetch_add(1, Ordering::AcqRel);
        if held < REZ_REQUESTS {
            return Some(Self(Arc::clone(waiting)));
        }
        waiting.fetch_sub(1, Ordering::AcqRel);
        refuse(
            SCRIPT_REZ_REQUESTS,
            Kind::Hard,
            REZ_REQUESTS as u64,
            held as u64 + 1,
            "script rez",
        );
        None
    }
}

impl Drop for RezTicket {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One `region.take-jobs` slot. The frame reserves it before it snapshots any
/// admitted group, so a call the queue refuses allocates nothing. Dropping it
/// — the call sent nothing, or the queue dropped the job — frees the slot;
/// [`TakeSlot::keep`] hands it to the queued job, whose
/// [`crate::take::TakeInbox`] frees it when the copy worker takes the job.
struct TakeSlot(Option<Arc<AtomicUsize>>);

impl TakeSlot {
    /// Take a slot, or refuse and report when [`TAKE_JOBS`] jobs are already
    /// accepted and untaken.
    fn take(waiting: &Arc<AtomicUsize>) -> Option<Self> {
        let held = waiting.fetch_add(1, Ordering::AcqRel);
        if held < TAKE_JOBS {
            return Some(Self(Some(Arc::clone(waiting))));
        }
        waiting.fetch_sub(1, Ordering::AcqRel);
        refuse(
            REGION_TAKE_JOBS,
            Kind::Hard,
            TAKE_JOBS as u64,
            held as u64 + 1,
            "take",
        );
        None
    }

    /// Hand the slot to the queued job: the copy worker's inbox frees it on
    /// receipt, so the frame keeps nothing.
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for TakeSlot {
    fn drop(&mut self) {
        if let Some(waiting) = self.0.as_ref() {
            waiting.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// The script thread, the stats reporter's shared sums, and its timer.
/// `llGetRegionFPS` reads the unrounded FPS of the last closed interval, and
/// `llGetRegionTimeDilation` reads the physics dilation of the last frame.
/// The frame does not compute a second dilation.
struct FrameScriptClock {
    /// The reporter's timer. It holds its own handle on the script thread.
    reporter: Option<Reporter>,
    thread: Option<Arc<ScriptThread>>,
    stats: Arc<Mutex<StatsShared>>,
    /// `RegionInfo.RegionLocX` and `RegionLocY`, installed by the region.
    location: [u32; 2],
}

impl FrameScriptClock {
    fn idle() -> Self {
        Self {
            reporter: None,
            thread: None,
            stats: Arc::new(Mutex::new(StatsShared::new(
                statistics_fps_factor(true, FRAME_TIME),
                Instant::now(),
            ))),
            location: [0, 0],
        }
    }
}

/// Owns the heightmap and the login presences on `ferroan-scene`.
pub struct TerrainFrame {
    tx: Sender<Request>,
    inbound: SyncSender<Inbound>,
    /// Set by the first post after the frame last drained. Later posts do not
    /// send another wake until the frame clears it.
    wake: Arc<AtomicBool>,
    /// One object say blocks. A second call returns while this is set.
    say_in_flight: AtomicBool,
    thread: Option<JoinHandle<()>>,
    parcels: Option<Arc<crate::parcels::ParcelMap>>,
    has_map: bool,
    objects: Arc<StoredScene>,
    local_ids: Arc<LocalIds>,
    board: AvatarBoard,
    watch: Arc<ChildWatch>,
    /// Same atomic the frame thread stores after each heartbeat.
    time_dilation: Arc<AtomicU32>,
    backup_tx: tokio::sync::mpsc::Sender<crate::persist::QueuedBackup>,
    backup_rx: Mutex<Option<tokio::sync::mpsc::Receiver<crate::persist::QueuedBackup>>>,
    take_rx: Mutex<Option<tokio::sync::mpsc::Receiver<crate::take::TakeJob>>>,
    /// Appearance save jobs the frame has made due and the region's save worker
    /// has not taken. Handed out once by [`Self::appearance_inbox`].
    appearance_rx: Mutex<Option<tokio::sync::mpsc::Receiver<AppearanceSave>>>,
    cross_rx: Mutex<Option<tokio::sync::mpsc::Receiver<crate::crossing::CrossJob>>>,
    /// `RezObject` requests for the region's rez worker, bounded by
    /// [`INVENTORY_REZ_JOBS`].
    inventory_rez_tx: tokio::sync::mpsc::Sender<inventory_rez::RezObjectRequest>,
    inventory_rez_rx: Mutex<Option<tokio::sync::mpsc::Receiver<inventory_rez::RezObjectRequest>>>,
    /// Inventory offers the frame has admitted and the region's give worker
    /// has not taken yet, bounded by [`GIVE_JOBS`].
    give_tx: tokio::sync::mpsc::Sender<inventory_transfer::GiveJob>,
    give_rx: Mutex<Option<tokio::sync::mpsc::Receiver<inventory_transfer::GiveJob>>>,
    /// Take jobs the frame has accepted and the copy worker has not taken
    /// yet — the `region.take-jobs` count, shared with the frame's
    /// [`Scene::take_waiting`] and handed to [`Self::take_inbox`].
    take_waiting: Arc<AtomicUsize>,
    /// Rez requests sent and not yet handed to the script thread.
    rez_waiting: Arc<AtomicUsize>,
}

impl TerrainFrame {
    /// Precomputes land packets on the frame thread, then returns.
    pub fn start(map: Heightmap) -> Result<Self, TerrainError> {
        Self::start_region(Some(map), None)
    }

    /// Tick and store login poses when the region has no heightmap.
    pub fn start_without_map() -> Result<Self, TerrainError> {
        Self::start_region(None, None)
    }

    /// Start the frame with its immutable startup parcel map.
    pub fn start_region(
        map: Option<Heightmap>,
        parcels: Option<crate::parcels::ParcelMap>,
    ) -> Result<Self, TerrainError> {
        Self::with_object_settings(
            map,
            parcels,
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            default_jolt_config()?,
        )
    }

    /// Admit this region's restored groups before the first avatar can attach.
    pub fn with_objects(
        map: Option<Heightmap>,
        groups: Arc<Vec<ObjectGroup>>,
        limits: Option<PrimScaleLimits>,
    ) -> Result<Self, TerrainError> {
        Self::with_object_settings(
            map,
            None,
            groups,
            limits,
            PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            default_jolt_config()?,
        )
    }

    /// Use the region's configured scale limits, CollidablePrims setting,
    /// viewer-object cache and ini. `region_name` is the region's name for the
    /// wind module's console text and logs (`m_scene.Name`). `config` is
    /// passed to `Physics::start`, so `[Jolt]` keys and the warning for a
    /// `[Startup] physics` other than `Jolt` apply here.
    /// `viewer_objects_cache` is the region's already parsed
    /// `[ClientStack.LindenUDP] SupportViewerObjectsCache`. Absent means on.
    /// Ordinary startup does not place the stock drop box.
    #[allow(clippy::too_many_arguments)]
    pub fn with_object_settings(
        map: Option<Heightmap>,
        parcels: Option<crate::parcels::ParcelMap>,
        groups: Arc<Vec<ObjectGroup>>,
        limits: Option<PrimScaleLimits>,
        physics: PhysicsScaleLimits,
        collidable_prims: bool,
        viewer_objects_cache: bool,
        region_name: String,
        config: Config,
    ) -> Result<Self, TerrainError> {
        Self::open_scene(
            map,
            parcels,
            groups,
            limits,
            physics,
            collidable_prims,
            viewer_objects_cache,
            region_name,
            FramePhysics {
                config,
                stock_heartbeat: None,
            },
        )
    }

    /// The stock drop scenario. The frame's reply carries that box. Ordinary
    /// [`Self::start`] does not call this.
    #[cfg(test)]
    pub(crate) fn start_stock_drop(heartbeat_seconds: f32) -> Result<Self, TerrainError> {
        Self::open_scene(
            None,
            None,
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            FramePhysics {
                config: default_jolt_config()?,
                stock_heartbeat: Some(heartbeat_seconds),
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_scene(
        map: Option<Heightmap>,
        mut parcels: Option<crate::parcels::ParcelMap>,
        groups: Arc<Vec<ObjectGroup>>,
        limits: Option<PrimScaleLimits>,
        physics: PhysicsScaleLimits,
        collidable_prims: bool,
        viewer_objects_cache: bool,
        region_name: String,
        frame_physics: FramePhysics,
    ) -> Result<Self, TerrainError> {
        // `ForceUpdateLandInfo` stores the bounding box before the first encode.
        if let Some(parcels) = parcels.as_mut() {
            parcels.update_geometry(map.as_ref());
        }
        // The wind module reads the region ini while the scene opens, as
        // `WindModule.Initialise` and `AddRegion` run there: the gates, the
        // plugin discovery and the volume store come up before the first tick,
        // and the region name is the console and log text (`m_scene.Name`).
        let wind = crate::wind::WindModule::new(&frame_physics.config, region_name, None);
        let parcels = parcels.map(Arc::new);
        // `PhloxEngine.Initialise` (`PhloxEngine.cs` 248–251) reads the gate
        // from the region's config before anything runs; a value the gate
        // refuses throws out of the module's `Initialise`, and the region
        // does not start (`RegionModulesControllerPlugin.cs` 401, no catch).
        let ossl = OsslGate::new(&frame_physics.config)?;
        let has_map = map.is_some();
        let (tx, rx) = mpsc::channel();
        let (inbound, inbound_rx) = mpsc::sync_channel(SCENE_INBOUND);
        let (ready_tx, ready_rx) = mpsc::channel();
        let wake = Arc::new(AtomicBool::new(false));
        let frame_wake = Arc::clone(&wake);
        let board = AvatarBoard::default();
        let local_ids = Arc::new(LocalIds::default());
        let objects = Arc::new(StoredScene::admit(
            groups,
            limits,
            physics,
            collidable_prims,
            viewer_objects_cache,
            || local_ids.allocate(),
        ));
        let watch = Arc::new(ChildWatch::new());
        // Culling stays off until `set_interest`. The cache flag is the same
        // value admission already used, so a disabled region cache sends full
        // updates before the region replaces both settings.
        let interest = crate::culling::settings(
            false,
            viewer_objects_cache,
            crate::culling::DEFAULT_REPRIORITIZATION_INTERVAL_MS,
            crate::culling::MIN_REPRIORITIZATION_DISTANCE,
        );
        let time_dilation = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let (backup_tx, backup_rx) = backup_channel();
        let (take_tx, take_rx) = take_channel();
        let (inventory_rez_tx, inventory_rez_rx) = tokio::sync::mpsc::channel(INVENTORY_REZ_JOBS);
        let (give_tx, give_rx) = tokio::sync::mpsc::channel(GIVE_JOBS);
        let (save_tx, save_rx) = appearance_channel();
        let take_waiting = Arc::new(AtomicUsize::new(0));
        let (cross_tx, cross_rx) = cross_channel();
        let scene = Scene {
            presences: HashMap::new(),
            viewers: HashMap::new(),
            board: board.clone(),
            local_ids: Arc::clone(&local_ids),
            watch: Arc::clone(&watch),
            parcels: parcels.clone(),
            parcel_out: None,
            parcel_region: crate::parcels::ParcelRegion::default(),
            give_out: None,
            im_region_id: Uuid::nil(),
            im_parent_estate_id: inventory_transfer::DEFAULT_PARENT_ESTATE_ID,
            money: crate::money::MoneyModule::default(),
            npc: crate::npc::NpcModule::default(),
            groups: Arc::clone(&objects.groups),
            parcel_seq: HashMap::new(),
            objects: Arc::clone(&objects),
            fly_slow: false,
            use_trash_on_delete: true,
            interest,
            water_height: rez::DEFAULT_WATER_HEIGHT,
            water_pending: None,
            inertia_pending: Vec::new(),
            #[cfg(test)]
            inertia_forwarded: Vec::new(),
            allow_damage: false,
            damage_listener: None,
            rez_follow: Mutex::new(Vec::new()),
            #[cfg(test)]
            rez_follow_hold: false,
            physics_enabled: true,
            held_rays: Vec::new(),
            camera_supported: false,
            camera_out: Vec::new(),
            camera_waiting: Vec::new(),
            physics_placed: HashMap::new(),
            held_bodies: Vec::new(),
            #[cfg(test)]
            pending_rays: 0,
            #[cfg(test)]
            held_answered_pose: None,
            time_dilation: Arc::clone(&time_dilation),
            backup: crate::persist::BackupPolicy {
                use_backup: false,
                periodic: false,
                ..crate::persist::BackupPolicy::default()
            },
            backup_tx: backup_tx.clone(),
            _backup_hold: None,
            backup_stopped: false,
            take_tx: take_tx.clone(),
            _take_hold: None,
            take_waiting: Arc::clone(&take_waiting),
            appearance: HashMap::new(),
            save_tx: Some(save_tx.clone()),
            cross_tx,
            _cross_hold: None,
            crossings: HashMap::new(),
            script_clock: FrameScriptClock::idle(),
            wind,
        };
        // Start the packet clock before the first AgentUpdate can be stamped.
        clock_ms(Instant::now());
        let thread = std::thread::Builder::new()
            .name("ferroan-scene".to_owned())
            .spawn(move || {
                run(
                    map,
                    scene,
                    rx,
                    inbound_rx,
                    frame_wake,
                    ready_tx,
                    frame_physics,
                    ossl,
                )
            })
            .map_err(|_| TerrainError::Thread)?;
        ready_rx.recv().map_err(|_| TerrainError::Thread)?;
        Ok(Self {
            tx,
            inbound,
            wake,
            say_in_flight: AtomicBool::new(false),
            thread: Some(thread),
            has_map,
            parcels,
            objects,
            local_ids,
            board,
            watch,
            time_dilation,
            backup_tx,
            backup_rx: Mutex::new(Some(backup_rx)),
            take_rx: Mutex::new(Some(take_rx)),
            appearance_rx: Mutex::new(Some(save_rx)),
            cross_rx: Mutex::new(Some(cross_rx)),
            inventory_rez_tx,
            inventory_rez_rx: Mutex::new(Some(inventory_rez_rx)),
            give_tx,
            give_rx: Mutex::new(Some(give_rx)),
            take_waiting,
            rez_waiting: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// The region task takes this once and writes each queued batch.
    pub fn take_backup_inbox(
        &self,
    ) -> Option<tokio::sync::mpsc::Receiver<crate::persist::QueuedBackup>> {
        self.backup_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    /// A clone the region uses for the shutdown batch. The frame keeps its own.
    pub fn backup_sender(&self) -> tokio::sync::mpsc::Sender<crate::persist::QueuedBackup> {
        self.backup_tx.clone()
    }

    /// The region's copy worker takes this once and copies each admitted job.
    /// Every job the inbox takes back its `region.take-jobs` slot, so the
    /// frame's reservation keeps counting the jobs accepted and untaken.
    pub fn take_inbox(&self) -> Option<crate::take::TakeInbox> {
        self.take_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .map(|rx| crate::take::TakeInbox::new(rx, Arc::clone(&self.take_waiting)))
    }

    /// The region's save worker takes this once and drains the deferred
    /// `AgentSetAppearance` row writes. `None` when it was already taken.
    pub fn appearance_inbox(&self) -> Option<tokio::sync::mpsc::Receiver<AppearanceSave>> {
        self.appearance_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }
    /// The region's crossing worker takes this once and runs each crossing.
    pub fn cross_inbox(&self) -> Option<crate::crossing::CrossInbox> {
        self.cross_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .map(crate::crossing::CrossInbox::new)
    }

    /// The crossing worker's answer. `crossed` is a successful `CreateObject`:
    /// the group is deleted, silently and from the store. Anything else keeps
    /// it, put back inside the border with a full update.
    pub fn finish_crossing(&self, root: u32, crossed: bool) -> Result<(), TerrainError> {
        self.request(Request::CrossDone { root, crossed })
    }

    /// `UseSceneBackup`, `PeriodicBackup` and the persistence window.
    pub fn install_backup(
        &self,
        policy: crate::persist::BackupPolicy,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::InstallBackup { policy, reply })?;
        Ok(answer)
    }

    /// `Backup(true)` after circuits have drained. The returned batch is what
    /// the region task writes. Dirty groups are cleared as C# clears
    /// `HasGroupChanged` before `StoreObject`.
    pub fn force_backup(&self) -> Result<Pending<crate::persist::BackupBatch>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ForcedBackup { reply })?;
        Ok(answer)
    }

    /// Where child notices go. The scene thread never waits on this sender.
    pub fn watch_children(&self, tx: tokio::sync::mpsc::Sender<ChildNotice>) {
        let mut slot = self
            .watch
            .sender
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *slot = Some(tx);
    }

    /// The region's `MinRegionViewDistance` and `MaxRegionViewDistance`.
    pub fn set_view_limits(&self, min: f32, max: f32) {
        self.watch.view_min.store(min.to_bits(), Ordering::Relaxed);
        self.watch.view_max.store(max.to_bits(), Ordering::Relaxed);
    }

    /// `[InterestManagement]` interval, in milliseconds, and
    /// `RootReprioritizationDistance`. A distance below 32 m is raised to 32.
    pub fn set_reprioritize(&self, interval_ms: f32, distance: f32) {
        self.watch.set_reprioritize(interval_ms, distance);
    }

    /// The installed interval, in milliseconds, and the clamped distance.
    /// Region startup tests read this back. Those tests compile this crate
    /// as a dependency, so `cfg(test)` would hide the method.
    #[doc(hidden)]
    pub fn reprioritize_settings(&self) -> (f32, f32) {
        self.watch.reprioritize()
    }

    /// The child pass finished. A pass that did not commit restores the
    /// ranges it had snapshotted. An arrival sample does not call this.
    pub fn settle_child(
        &self,
        agent: Uuid,
        epoch: u64,
        committed: bool,
    ) -> Result<(), TerrainError> {
        self.request(Request::ChildSettled {
            agent,
            epoch,
            committed,
        })
    }

    /// `KnownRegionHandles` had a neighbour other than this region.
    pub fn note_child_neighbours(&self, agent: Uuid, others: bool) -> Result<(), TerrainError> {
        self.request(Request::ChildKnown { agent, others })
    }

    pub fn parcels(&self) -> Option<&crate::parcels::ParcelMap> {
        self.parcels.as_deref()
    }

    /// Install the sink `SendLandUpdateToClient` writes through. The region
    /// points it at one agent's event queue before logins are enabled. A
    /// missing sink still records which parcel the avatar is on.
    pub fn set_parcel_sender(&self, send: ParcelSender) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ParcelOut { send, reply })?;
        Ok(answer)
    }

    /// `Scene.m_useFlySlow`: `startupConfig.GetBoolean("enableflyslow", false)`
    /// (`Scene.cs` line 1002), as `RegionConfig` checked it. Flying with a
    /// direction then plays `FLYSLOW` in place of `FLY`. The region calls this
    /// once at startup, before logins; it is false until then.
    pub fn set_fly_slow(&self, fly_slow: bool) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::FlySlow { fly_slow, reply })?;
        Ok(answer)
    }

    /// `Scene.m_useTrashOnDelete`: `startupConfig.GetBoolean("UseTrashOnDelete",
    /// true)` (`Scene.cs` 1069), as `RegionConfig` checked it. With it, a
    /// `Delete` joins the deleter queue; without it, only a god deleting
    /// another owner's object does, and every other delete removes at once.
    /// True until the region calls this; the region calls it once at startup,
    /// before logins.
    pub fn set_use_trash_on_delete(&self, use_trash: bool) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::UseTrashOnDelete { use_trash, reply })?;
        Ok(answer)
    }

    /// One copied item's `UpdateCreateInventoryItem` reply, posted by the
    /// region's copy worker after the item was added. The frame resolves the
    /// recipient and seats the packet; the worker does not wait
    /// (docs/found/Q213.md). A stopped frame refuses the post.
    pub fn inventory_create_update(
        &self,
        deleter: Uuid,
        item: crate::create_update::CreateUpdateItem,
    ) -> Result<(), TerrainError> {
        self.request(Request::InventoryCreateUpdate { deleter, item })
    }

    /// `Scene.PhysicalPrims`: `[Startup] physical_prim`, default true
    /// (`Scene.cs` 1010), as `RegionConfig` checked it. Off, a flag edit
    /// that sets physics leaves the active part count alone. The region
    /// calls this once at startup, before logins.
    pub fn set_physical_prims(&self, enabled: bool) {
        self.objects.set_physical_prims(enabled);
    }

    /// `Scene.m_linksetCapacity`: `[Startup] LinksetPrims`, default 0
    /// (`Scene.cs` 1048), replaced by the region's own `LinksetPrims` when
    /// that reads positive (`RegionInfo.cs` 683, `Scene.cs` 1049–1051), as
    /// `RegionConfig` read it. The region calls this once at startup, before
    /// logins; zero leaves the D42 hard cap as the only bound a link runs
    /// into, and a value above the cap is clamped to it where the bound is
    /// applied (`link.rs`'s `effective_capacity`), because every store-side
    /// bound refuses a linkset past the cap: the backup's `check_counts`,
    /// the load's `enforce` and the physics compound cook (Q71).
    pub fn set_linkset_capacity(&self, capacity: u32) {
        self.objects.set_linkset_capacity(capacity);
    }

    /// `Permissions.PropagatePermissions()` for a duplicate's inventory: the
    /// region's resolved `propagate_permissions` value — the config key under
    /// enforcement, false under bypass, true without the permissions module
    /// (`Scene.Permissions.cs` 236–248). The region calls this once at
    /// startup, before logins (Q71).
    pub fn set_propagate_permissions(&self, propagate: bool) {
        self.objects.set_propagate_permissions(propagate);
    }

    /// `[InterestManagement]` and the viewer-object cache, already parsed.
    /// The region calls this once at startup, before logins. Culling stays
    /// off while `SupportViewerObjectsCache` is on.
    pub fn set_interest(
        &self,
        objects_culling: bool,
        viewer_cache: bool,
        interval_ms: f32,
        distance: f32,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Interest {
            settings: crate::culling::settings(
                objects_culling,
                viewer_cache,
                interval_ms,
                distance,
            ),
            reply,
        })?;
        Ok(answer)
    }

    /// `GetNewRezLocation` reads `RegionInfo.RegionSettings.WaterHeight`.
    /// The region calls this when a settings row was loaded. A missing row
    /// leaves the 20 m default.
    pub fn set_water_height(&self, height: f32) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::WaterHeight { height, reply })?;
        Ok(answer)
    }

    /// `RegionInfo.RegionSettings.AllowDamage` (`RegionSettings.cs` 148–152),
    /// the region flag the script rows gate damage on. The region calls this when
    /// a settings row was loaded, as it does for the water height; `None` reads
    /// the stored value back.
    pub fn allow_damage(&self, allow_damage: Option<bool>) -> Result<Pending<bool>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::AllowDamage {
            allow_damage,
            reply,
        })?;
        Ok(answer)
    }

    /// Install the delivery the two script events go through
    /// (`EventManager.cs` 2513 and 2527, subscribed by `PhloxEngine.cs`
    /// 456–457). `None` removes it. Nothing installs one until the attachments
    /// rows (P2.13a–g) and the script-event bus exist, and the door then runs
    /// with the pin's null-handler case (`docs/found/Q572.md`).
    pub fn set_damage_listener(
        &self,
        listener: Option<Arc<dyn DamageListener>>,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::DamageListener { listener, reply })?;
        Ok(answer)
    }

    /// `ScenePresence.Invulnerable` (598–609) for one presence: the flag both
    /// damage guards read, and the one the pin's land module writes from the
    /// region and parcel `AllowDamage` bits. Setting it true heals a presence
    /// whose health is not already 100 (604–605). A missing presence is left
    /// alone, as every other per-presence request here is.
    pub fn set_invulnerable(
        &self,
        agent: Uuid,
        invulnerable: bool,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Invulnerable {
            agent,
            invulnerable,
            reply,
        })?;
        Ok(answer)
    }

    /// `ScenePresence.ApplyDamage` for one presence (5818–5855), on the frame
    /// thread beside the state it writes: the guard, `on_damage` with its bounded
    /// wait and its script-thread skip, the adjusted amounts, the clamps,
    /// `final_damage`, the death with `TriggerAvatarKill` once, the announce rule
    /// and the `HealthMessage` send. A delivery that throws is caught, logged and
    /// carried on at each of the three raises, as the pin's triggers catch a
    /// delegate that failed (`EventManager.cs` 2519–2523, 2534–2538,
    /// 2552–2557), so the landing completes whatever the listener does. The
    /// answer is what the viewer was told, or `None` when the guard, an empty
    /// batch or the bound took it.
    ///
    /// The script bodies that call the door are P4.G8.11 (Q474) and P4.G18.3
    /// (Q532); the collision batch is fed by the Phase 3 collision rows.
    pub fn apply_damage(
        &self,
        agent: Uuid,
        batch: DamageBatch,
        announce: bool,
    ) -> Result<Pending<Option<DamageOutcome>>, TerrainError> {
        let (reply, answer) = pending();
        // Captured here, on the caller's thread: the frame thread answers this
        // request and is never the script thread, so reading the current thread
        // where the door runs could not answer the question.
        let caller = std::thread::current().id();
        self.request(Request::Damage {
            agent,
            batch,
            announce,
            caller,
            reply,
        })?;
        Ok(answer)
    }

    /// Install the region values `SendLandProperties` reads. The region calls
    /// this after settings and the estate are loaded, before logins.
    pub fn set_parcel_region(
        &self,
        region: crate::parcels::ParcelRegion,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ParcelRegion { region, reply })?;
        Ok(answer)
    }

    /// Install the region's money module from the resolved `[Economy]`
    /// section. The region calls this once at startup, before logins (Q614).
    /// The default until then is the shipped region: the module registered
    /// with the Nini-default prices.
    pub fn set_money_config(
        &self,
        config: crate::money::MoneyModuleConfig,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::MoneyConfig { config, reply })?;
        Ok(answer)
    }

    /// Install the region's NPC module from the resolved `[NPC]` section. The
    /// region calls this once at startup, before logins, as the pin's
    /// `Initialise` runs before the first client (Q627). The default until
    /// then is the shipped region: the section exists with every key
    /// commented, so the module is enabled with the Nini-default flags and
    /// the cap at its field initial, 40.
    pub fn set_npc_config(
        &self,
        config: crate::npc::NpcModuleConfig,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::NpcConfig { config, reply })?;
        Ok(answer)
    }

    /// `EconomyDataRequest`: the frame queues the money module's
    /// `EconomyData` when the region registered it, and nothing when it did
    /// not (`SampleMoneyModule.OnNewClient` subscribes only the registered
    /// module).
    pub fn economy_data_request(&self, agent: Uuid) -> Result<(), TerrainError> {
        self.push(Inbound::EconomyDataRequest { agent })
    }

    /// `MoneyBalanceRequest`: the frame queues the module's reply or its
    /// mismatch alert. `agent` is the seated client's agent; `client_session`
    /// is the circuit's session; the rest are the packet's ids.
    pub fn money_balance_request(
        &self,
        agent: Uuid,
        client_session: Uuid,
        request_agent: Uuid,
        request_session: Uuid,
        transaction_id: Uuid,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::MoneyBalanceRequest {
            agent,
            client_session,
            request_agent,
            request_session,
            transaction_id,
        })
    }

    /// `RequestPayPrice`: the frame answers with the root part's pay price,
    /// or nothing. `agent` is the seated client's agent; `object_id` is the
    /// packet's `ObjectData.ObjectID`, the part's full id (Q615).
    pub fn request_pay_price(&self, agent: Uuid, object_id: Uuid) -> Result<(), TerrainError> {
        self.push(Inbound::RequestPayPrice { agent, object_id })
    }

    /// `ParcelPropertiesRequest`. The elements are queued before the answer.
    pub fn parcel_request(
        &self,
        agent: Uuid,
        query: crate::parcels::PropertiesRequest,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ParcelProperties {
            agent,
            query,
            reply,
        })?;
        Ok(answer)
    }

    /// Draw from the frame's single region-wide counter (`SceneBase.AllocateLocalId`).
    pub fn allocate_local_id(&self) -> u32 {
        self.local_ids.allocate()
    }

    /// The admitted groups retained by the simulation service.
    pub fn stored_groups(&self) -> Arc<Vec<ObjectGroup>> {
        Arc::clone(&self.objects.groups)
    }

    /// A feed for one viewer, reading this frame's board.
    pub fn new_feed(&self) -> Arc<ViewerFeed> {
        Arc::new(ViewerFeed::sharing(
            self.board.clone(),
            Arc::clone(&self.objects),
            Arc::clone(&self.time_dilation),
        ))
    }

    /// Attach one viewer before its login pose. The answer is the avatar's
    /// local id, which the full update and every terse block carry. A
    /// second attach for the agent replaces the first and keeps its id.
    pub fn attach(&self, agent: Uuid, link: ViewerLink) -> Result<Pending<u32>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Attach { agent, link, reply })?;
        Ok(answer)
    }

    /// One `RegionHandshakeReply`. A missing viewer is left alone. One
    /// inbound slot, no answer. `flags` updates the empty-cache bit on every
    /// reply. Only the first reply starts `SendInitialData`'s wait.
    pub fn handshake_reply(&self, agent: Uuid, flags: u32) -> Result<(), TerrainError> {
        self.push(Inbound::HandshakeReply { agent, flags })
    }

    /// `RequestMultipleObjects`. Known parts are queued before the answer.
    /// Unknown local ids are skipped. At most 255 ids are read.
    pub fn request_objects(&self, agent: Uuid, ids: Vec<u32>) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Objects { agent, ids, reply })?;
        Ok(answer)
    }

    /// `RequestObjectPropertiesFamily`. A missing part is left alone.
    pub fn properties_family(
        &self,
        agent: Uuid,
        object_id: Uuid,
        request_flags: u32,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::PropertiesFamily {
            agent,
            object_id,
            request_flags,
        })
    }

    /// `ObjectSelect`. The part is marked selected when the viewer may change it.
    pub fn object_select(&self, agent: Uuid, local_ids: Vec<u32>) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectSelect { agent, local_ids })
    }

    /// `DeRezObject` Delete for roots this agent may delete. With trash the
    /// admitted groups join the copy queue and their store rows go with the
    /// copy; without it they are removed and their rows deleted at once.
    /// `destination_id` is the packet's `DestinationID`. It rides into the
    /// copy job because a delete reads it: the second Trash lookup at
    /// `CreateItemForObject` 813–818 fires only when it is zero, and the
    /// folder at 869–871 is it when the type lookup finds nothing. A caller
    /// with no destination passes [`Uuid::nil`].
    pub fn derez_delete(
        &self,
        agent: Uuid,
        destination_id: Uuid,
        local_ids: Vec<u32>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::DeRezDelete {
            agent,
            destination_id,
            local_ids,
        })
    }

    /// `DeRezObject` with destination Take or TakeCopy. One inbound slot, no
    /// answer. The admitted copies reach the region's take worker.
    pub fn derez_take(
        &self,
        agent: Uuid,
        take_copy: bool,
        destination_id: Uuid,
        local_ids: Vec<u32>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::DeRezTake {
            agent,
            take_copy,
            destination_id,
            local_ids,
        })
    }

    /// `CanDeleteObject` inputs from the login membership map, god level and
    /// friend grants. A missing viewer keeps the empty default.
    pub fn set_delete_rights(&self, agent: Uuid, rights: DeleteRights) -> Result<(), TerrainError> {
        self.push(Inbound::DeleteRights { agent, rights })
    }

    /// `ObjectAdd`. A denied rez sends `You cannot create objects here.`
    /// One inbound slot, no answer.
    pub fn object_add(&self, agent: Uuid, request: RezRequest) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectAdd { agent, request })
    }

    /// `RezObject` with `FromTaskID` zero. The request goes to the region's
    /// rez worker, which reads the item and its asset and then calls
    /// [`Self::rez_from_inventory`]. A full queue refuses and reports
    /// [`ferroan_diag::REGION_INVENTORY_REZ_JOBS`]; a closed one, with no
    /// worker, drops the request with a log line. Either way nothing is
    /// rezzed and the item stays.
    pub fn rez_object(&self, request: inventory_rez::RezObjectRequest) -> Result<(), TerrainError> {
        match self.inventory_rez_tx.try_send(request) {
            Ok(()) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                refuse(
                    REGION_INVENTORY_REZ_JOBS,
                    Kind::Hard,
                    INVENTORY_REZ_JOBS as u64,
                    INVENTORY_REZ_JOBS as u64 + 1,
                    "inventory rez",
                );
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(request)) => {
                log::warn!(
                    "ferroan-scene: no rez worker; item {} was not rezzed",
                    request.item_id
                );
            }
        }
        Ok(())
    }

    /// The region's rez worker takes this once.
    pub fn inventory_rez_inbox(
        &self,
    ) -> Option<tokio::sync::mpsc::Receiver<inventory_rez::RezObjectRequest>> {
        self.inventory_rez_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    /// An `ImprovedInstantMessage` whose dialog is `InventoryOffered`
    /// (`InventoryTransferModule.cs` 161-271), as the circuit decoded it. The
    /// bucket's decision is the frame's and needs no I/O: a bucket shorter than
    /// 17 bytes returns and sends nothing, a link and a zero item id get the
    /// module's own alert to the sender, and a folder bucket is P5.33 (Q626)
    /// and sends nothing here. An item goes to the region's give worker, which
    /// reads it, copies it, stores it and posts the answer back through
    /// [`Self::give_done`]. A full queue refuses the offer and reports
    /// [`ferroan_diag::REGION_GIVE_JOBS`]; a closed one, with no worker, drops
    /// it with a log line. Either way nothing is copied, the sender is not
    /// alerted and the recipient is not told.
    pub fn offer_item(
        &self,
        agent: Uuid,
        packet: inventory_transfer::OfferPacket,
    ) -> Result<(), TerrainError> {
        let inventory_transfer::OfferPacket {
            recipient,
            from_name,
            message,
            position,
            from_group,
            bucket,
        } = packet;
        let offer = inventory_transfer::InventoryOffer {
            sender: agent,
            recipient,
            from_name,
            message,
            position,
            from_group,
            bucket,
        };
        match crate::inventory_transfer::plan_offer(&offer.bucket) {
            inventory_transfer::Offer::Short | inventory_transfer::Offer::Folder => {}
            inventory_transfer::Offer::Link => {
                self.request(Request::GiveAlert {
                    agent: offer.sender,
                    text: inventory_transfer::REFUSE_LINK.to_owned(),
                })?;
            }
            inventory_transfer::Offer::ZeroItem => {
                self.request(Request::GiveAlert {
                    agent: offer.sender,
                    text: inventory_transfer::REFUSE_NO_ITEM.to_owned(),
                })?;
            }
            inventory_transfer::Offer::Item(item_id) => {
                // `GridInstantMessage`'s `addTimestamp` stamp
                // (`GridInstantMessage.cs` 101-102): the packet's own timestamp
                // is never read, so the second this offer is admitted is the
                // one the recipient's message carries.
                let timestamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as u32;
                // 251: `(byte)assetType`, read here and not in
                // `inventory_transfer::instant_message`, because `plan_offer`
                // admits `Offer::Item` only for a bucket of at least
                // `BUCKET_REWRITTEN` bytes and this is the one place that
                // guarantee holds.
                let asset_type = offer.bucket[0];
                let job = inventory_transfer::GiveJob {
                    asset_type,
                    offer,
                    item_id,
                    timestamp,
                };
                match self.give_tx.try_send(job) {
                    Ok(()) => {}
                    Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                        refuse(
                            REGION_GIVE_JOBS,
                            Kind::Hard,
                            GIVE_JOBS as u64,
                            GIVE_JOBS as u64 + 1,
                            "give",
                        );
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(job)) => {
                        log::warn!(
                            "ferroan-scene: no give worker; item {} was not given to {}",
                            job.item_id,
                            job.offer.recipient
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// The region's give worker takes this once.
    pub fn give_inbox(&self) -> Option<tokio::sync::mpsc::Receiver<inventory_transfer::GiveJob>> {
        self.give_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    /// One admitted offer's answer, posted by the region's give worker with the
    /// job it took. The frame resolves the recipient and seats the bulk-update
    /// element and the instant message; the worker does not wait. A stopped
    /// frame refuses the post.
    pub fn give_done(
        &self,
        job: inventory_transfer::GiveJob,
        outcome: inventory_transfer::GiveOutcome,
    ) -> Result<(), TerrainError> {
        self.request(Request::GiveDone { job, outcome })
    }

    /// Install the sink a given copy's bulk-update element is queued through.
    /// The region points it at one agent's event queue before logins are
    /// enabled. A missing sink logs and drops the element.
    pub fn set_give_sender(&self, send: GiveSender) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::GiveOut { send, reply })?;
        Ok(answer)
    }

    /// `RegionInfo.RegionSettings.RegionUUID`, the second region value an
    /// outgoing instant message carries. The region calls this once at startup,
    /// before logins, beside [`Self::set_parcel_region`].
    ///
    /// The other, `RegionInfo.EstateSettings.ParentEstateID`, is not a
    /// parameter: nothing on the region side assigns it, so it stays at
    /// [`inventory_transfer::DEFAULT_PARENT_ESTATE_ID`] and the frame holds
    /// that value for the life of the scene.
    pub fn set_im_region(&self, region_id: Uuid) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ImRegion { region_id, reply })?;
        Ok(answer)
    }

    /// Place, check and add what the item's asset holds. The answer is
    /// whether `DoPostRezWhenFromItem` deletes the item.
    pub fn rez_from_inventory(
        &self,
        agent: Uuid,
        rez: inventory_rez::RezFromInventory,
    ) -> Result<Pending<bool>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::RezInventory {
            agent,
            rez: Box::new(rez),
            reply,
        })?;
        Ok(answer)
    }

    /// `ObjectName`. One inbound slot, no answer.
    pub fn object_name(&self, agent: Uuid, edits: Vec<(u32, String)>) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectName { agent, edits })
    }

    /// `ObjectDescription`. One inbound slot, no answer.
    pub fn object_description(
        &self,
        agent: Uuid,
        edits: Vec<(u32, String)>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectDescription { agent, edits })
    }

    /// `ObjectSaleInfo`. One inbound slot, no answer. Every block travels in
    /// packet order; a refused post is lost, as the other object edits are.
    pub fn object_sale_info(
        &self,
        agent: Uuid,
        blocks: Vec<(u32, u8, i32)>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectSaleInfo { agent, blocks })
    }

    /// `ObjectDeselect`. One inbound slot, no answer.
    pub fn object_deselect(&self, local_ids: Vec<u32>) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectDeselect { local_ids })
    }

    /// Keep the rez follow-up off the next frames until
    /// [`Self::schedule_rez_follow_ups`].
    #[cfg(test)]
    pub(crate) fn hold_rez_follow_ups(&self, hold: bool) -> Result<(), TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::HoldRezFollow { hold, reply })?;
        answer.blocking_wait()
    }

    /// Offer every owed rez follow-up now, including one whose frame has not
    /// come, and let later frames schedule again.
    #[cfg(test)]
    pub(crate) fn schedule_rez_follow_ups(&self) -> Result<(), TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ScheduleRezFollow { reply })?;
        answer.blocking_wait()
    }

    /// `MultipleObjectUpdate`. One inbound slot, no answer. A refused post is lost.
    pub fn object_change(&self, agent: Uuid, edits: Vec<PrimEdit>) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectChange { agent, edits })
    }

    /// `ObjectImage`, `ObjectShape`, `ObjectExtraParams`, `ObjectClickAction`
    /// or `ObjectMaterial`. One inbound slot, no answer. A refused post is lost.
    pub fn prim_appearance(
        &self,
        agent: Uuid,
        edits: Vec<crate::AppearanceEdit>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::PrimAppearance { agent, edits })
    }

    /// `ObjectFlagUpdate`. One inbound slot, no answer. A refused post is lost.
    pub fn prim_flags(&self, agent: Uuid, edit: crate::PrimFlagEdit) -> Result<(), TerrainError> {
        self.push(Inbound::PrimFlags { agent, edit })
    }

    /// `ObjectPermissions`. One inbound slot, no answer. A refused post is lost.
    pub fn prim_permissions(
        &self,
        agent: Uuid,
        edits: Vec<crate::PrimFlagEdit>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::PrimPermissions { agent, edits })
    }

    /// `ObjectLink`. One inbound slot, no answer. A refused post is lost.
    pub fn object_link(
        &self,
        agent: Uuid,
        parent: u32,
        children: Vec<u32>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectLink {
            agent,
            parent,
            children,
        })
    }

    /// `ObjectDelink`. One inbound slot, no answer. A refused post is lost.
    pub fn object_delink(&self, agent: Uuid, local_ids: Vec<u32>) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectDelink { agent, local_ids })
    }

    /// `ObjectDuplicate`. One inbound slot, no answer. A refused post is lost.
    pub fn object_duplicate(
        &self,
        agent: Uuid,
        group_id: Uuid,
        offset: [f32; 3],
        flags: u32,
        local_ids: Vec<u32>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::ObjectDuplicate {
            agent,
            group_id,
            offset,
            flags,
            local_ids,
        })
    }

    pub fn has_map(&self) -> bool {
        self.has_map
    }

    pub fn ground(&self, x: f32, y: f32) -> Result<Pending<f32>, TerrainError> {
        if !self.has_map {
            return Err(TerrainError::NoMap);
        }
        let (reply, answer) = pending();
        self.request(Request::Height { x, y, reply })?;
        Ok(answer)
    }

    pub fn layers(&self) -> Result<Pending<Vec<TerrainLayer>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Layers { reply })?;
        Ok(answer)
    }

    /// Seat one login pose so chat can read it. The actor waits for the
    /// arrival. The answer is the record the frame thread kept. An existing
    /// child agent is left where it is. `owner` is the circuit generation.
    pub fn post_login(
        &self,
        agent: Uuid,
        pose: Presence,
        owner: Uuid,
    ) -> Result<Pending<Presence>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Pose {
            agent,
            pose,
            owner,
            reply,
        })?;
        Ok(answer)
    }

    /// Seat an NPC presence at `pose` with no viewer circuit (Q627).
    ///
    /// `Scene.AddNewAgent(npcAvatar, PresenceType.Npc)` (`NPCModule.cs` 228).
    /// The answer is the record the frame thread kept, or `None` when the NPC
    /// module is off: `AddRegion` registers `INPCModule` only while `Enabled`
    /// (78–82), so a region with no `[NPC]` section, or one with
    /// `Enabled = false`, has no create path and seats nothing.
    ///
    /// The presence has no `viewers` entry, so it has no UDP session and no
    /// caps, and the grid presence and grid-user reports never see it; the two
    /// detectors that would report a root presence both return on `sp.IsNPC`
    /// first (`PresenceDetector.cs` 66–67, `ActivityDetector.cs` 69–70).
    /// P5.41's `CreateNPC` drives this and adds the owner, the group title, the
    /// appearance, the attachments, the in-memory circuit and the cap refusal
    /// (`NPCModule.cs` 162–166, [`crate::npc::NpcModule::cap_allows`]).
    pub fn add_npc(
        &self,
        agent: Uuid,
        pose: Presence,
    ) -> Result<Pending<Option<Presence>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::AddNpc { agent, pose, reply })?;
        Ok(answer)
    }

    /// Seat a neighbour view child at `pose` before `CreateAgent` returns.
    /// The child flag is set and the physics actor is not. `SendInitialData`
    /// is not suppressed.
    pub fn seat_view_child(
        &self,
        agent: Uuid,
        pose: Presence,
        owner: Uuid,
    ) -> Result<Pending<Presence>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ViewChild {
            agent,
            pose,
            owner,
            reply,
        })?;
        Ok(answer)
    }

    /// Shifted child `AgentPosition`. A missing presence or a non-finite
    /// position answers `None`. A seated root answers success and does not move.
    pub fn place_child_view(
        &self,
        agent: Uuid,
        update: ChildViewUpdate,
    ) -> Result<Pending<Option<ChildViewStored>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ChildPosition {
            agent,
            update,
            reply,
        })?;
        Ok(answer)
    }

    /// `MakeChildAgent` for a stale root on the same session. The position
    /// stays. A missing presence is left alone.
    pub fn make_child(&self, agent: Uuid) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::MakeChild { agent, reply })?;
        Ok(answer)
    }

    /// The pose and the child and actor flags, or `None` when the agent is absent.
    pub fn seated(&self, agent: Uuid) -> Result<Pending<Option<Seat>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Seat { agent, reply })?;
        Ok(answer)
    }

    /// An arrival. An existing record keeps its position and gets a physics
    /// actor at rest. With no record, `pose` is stored with an actor. Either
    /// way the actor exists after this one call.
    pub fn arrive(
        &self,
        agent: Uuid,
        pose: Presence,
        look_at: [f32; 3],
    ) -> Result<Pending<Presence>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Arrive {
            agent,
            pose,
            look_at,
            reply,
        })?;
        Ok(answer)
    }

    /// The parcel element `sendClientInitialLandInfo` queues after
    /// `AgentMovementComplete` (`ScenePresence.cs` 2441, then 2475). A child,
    /// or no parcel, queues nothing.
    pub fn initial_land(&self, agent: Uuid) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::InitialLand { agent, reply })?;
        Ok(answer)
    }

    /// A hop away reached its destination: the kills C# sends then. The
    /// child flag was already set before the update. A missing viewer is
    /// left alone.
    pub fn moved_away(&self, agent: Uuid, away: MovedAway) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::MovedAway { agent, away, reply })?;
        Ok(answer)
    }

    /// A forwarded same-region `TeleportLocationRequest`.
    pub fn teleport_local(
        &self,
        agent: Uuid,
        request: LocalTeleport,
    ) -> Result<Pending<TeleportStored>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Teleport {
            agent,
            request,
            reply,
        })?;
        Ok(answer)
    }

    /// A hop completion: the returning `UpdateAgent` as `CopyFrom` stores it,
    /// then the new root at rest facing the look. Its actor waits for the
    /// next `arrive`, so the position stays the one this answer carries.
    pub fn complete_hop(
        &self,
        agent: Uuid,
        hop: HopReturn,
    ) -> Result<Pending<Presence>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Complete { agent, hop, reply })?;
        Ok(answer)
    }

    /// The departing avatar's flight and pose, after every post already
    /// queued. A missing avatar is `None`.
    pub fn departure(&self, agent: Uuid) -> Result<Pending<Option<Departure>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Departure { agent, reply })?;
        Ok(answer)
    }

    /// Skip the physics tick while the avatar is a child. A missing avatar
    /// is left alone. One inbound slot, no answer.
    pub fn set_child(&self, agent: Uuid, child: bool) -> Result<(), TerrainError> {
        self.push(Inbound::Child { agent, child })
    }

    /// Deliver a completed camera query to the viewer for which it was issued.
    pub fn camera_ray_reply(
        &self,
        agent: Uuid,
        viewer: u32,
        ray: ferroan_physics::CameraReply,
    ) -> Result<(), TerrainError> {
        self.request(Request::CameraReply { agent, viewer, ray })
    }

    /// One forwarded `AgentUpdate`. A missing avatar is dropped. One inbound
    /// slot, no answer.
    pub fn agent_update(&self, agent: Uuid, update: MotionUpdate) -> Result<(), TerrainError> {
        self.push(Inbound::Agent { agent, update })
    }

    /// One forwarded `AgentAnimation`: each block's id and `StartAnim`. A
    /// missing avatar, or a child, is left alone (`avnChangeAnim`). One
    /// inbound slot, no answer.
    pub fn agent_animation(
        &self,
        agent: Uuid,
        changes: Vec<(Uuid, bool)>,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::Animations { agent, changes })
    }

    /// One forwarded `SetAlwaysRun`. A missing avatar is left alone. One
    /// inbound slot, no answer.
    pub fn set_always_run(&self, agent: Uuid, always_run: bool) -> Result<(), TerrainError> {
        self.push(Inbound::AlwaysRun { agent, always_run })
    }

    /// One forwarded `AgentSetAppearance` (`Client_OnSetAppearance`). A missing
    /// viewer is left alone, as C# logs and skips. One inbound slot, no answer.
    pub fn set_appearance(
        &self,
        agent: Uuid,
        input: SetAppearanceInput,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::Appearance { agent, input })
    }

    /// `RegionInfo.RegionLocX` and `RegionLocY`, in region units, for the
    /// `SimStats` region block. A fresh frame reports 0 and 0.
    pub fn set_region_location(&self, location: [u32; 2]) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::RegionLocation { location, reply })?;
        Ok(answer)
    }

    /// The sim FPS and dilation the last frame posted to the script thread.
    pub fn script_clock(&self) -> Result<Pending<RegionClock>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ScriptClock { reply })?;
        Ok(answer)
    }

    /// Rez one default script on the region's script thread. Its
    /// `state_entry` runs there, and `ActiveScripts` counts `id` until
    /// [`Self::derez_script`]. The frame does not wait for the script. The
    /// answer is the say the script made, or why it was not kept.
    ///
    /// A source over `script.chunk-bytes`, or a rez while
    /// [`REZ_REQUESTS`] are already waiting for the frame, is answered at
    /// once with [`ExecError::Chunk`] or [`ExecError::Backlog`]. Neither
    /// copies the source. A refusal from the script thread's own queue
    /// reaches the answer too.
    ///
    /// `routing` carries the object that owns the script item, the item's
    /// flags and the region's engine layout. When the compile refuses a
    /// script the region routes to YEngine, the answer is
    /// [`RezError::Refused`]: the report named the object, the item and the
    /// reason once under `script.yengine-only`, and the script is not
    /// started (D125). Every other failure is an ordinary error.
    ///
    /// The region's own fresh start of loaded prims goes through
    /// [`Self::start_region_script`], which makes the same refusal from the
    /// stored item's flags and the region's engine layout.
    pub fn rez_script(
        &self,
        id: u64,
        source: &[u8],
        lsl: bool,
        routing: RezRouting,
    ) -> Result<Pending<Result<HostSay, RezError>>, TerrainError> {
        let (reply, answer) = pending();
        if let Err(error) = ferroan_scripting::admit_source_len(source.len()) {
            let _ = reply.send(Err(RezError::Exec(error)));
            return Ok(answer);
        }
        let Some(ticket) = RezTicket::take(&self.rez_waiting) else {
            let _ = reply.send(Err(RezError::Exec(ExecError::Backlog)));
            return Ok(answer);
        };
        self.request(Request::RezScript {
            id,
            source: source.to_vec(),
            lsl,
            routing,
            reply,
            _ticket: ticket,
        })?;
        Ok(answer)
    }

    /// Stop counting `id`. False when it was not rezzed.
    pub fn derez_script(&self, id: u64) -> Result<Pending<bool>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::DerezScript { id, reply })?;
        Ok(answer)
    }

    /// Start one loaded prim's LSL item at this fresh region start, on the
    /// region's script thread. `source` is the item's asset bytes. Its
    /// `state_entry` runs there, then `changed(CHANGED_REGION_START)` only
    /// when the state has `changed()`. There is no `on_rez`: the pin posts
    /// it only with `PostOnRez`, which a region start does not set.
    ///
    /// `parcel_allows` is the parcel's answer. False pauses the script with
    /// those events queued, as `PauseForParcel` does at the pin, and the
    /// script thread never drives it; true runs it. Until Phase 5 supplies
    /// parcel script rules the region passes true.
    ///
    /// `sink` takes every drive's says, once, on the script thread: the
    /// start's own and those of the drives the script thread's scheduler
    /// loop runs later (a sleep's resume, the rest of a long start), and a
    /// fault such a drive meets. It runs while the frame waits for the
    /// script thread, so it must hand the note to a bounded queue and
    /// return, never call back into the frame.
    ///
    /// The frame answers [`RegionScriptOutcome::Stopped`] when the item's
    /// `ScriptRunning` flag is off or the item is no longer stored, and
    /// [`RegionScriptOutcome::MissingAsset`] when `source` is empty. A
    /// source over `script.chunk-bytes` is answered at once with
    /// [`RegionScriptOutcome::Refused`]; it is not copied and does not
    /// reach the frame.
    ///
    /// `layout` is the region's engine layout (`[Startup]
    /// DefaultScriptEngine` and the engines its ini loads). The frame reads
    /// the stored item's flags, and with the source and `layout` routes the
    /// item as the pin's `ResolveScriptEngine` does at each start
    /// (`SceneObjectPartInventory.cs` 551-553). When the compile refuses a
    /// script that routes to YEngine, the answer is
    /// [`RegionScriptOutcome::YEngineOnly`]: the script is not started, and
    /// the report named the part, the item and the reason once under
    /// `script.yengine-only` (D125). Every other refusal stays
    /// [`RegionScriptOutcome::Refused`].
    pub fn start_region_script(
        &self,
        item: RegionScriptItem,
        source: &[u8],
        parcel_allows: bool,
        sink: RegionSink,
        layout: EngineLayout,
    ) -> Result<Pending<RegionScriptOutcome>, TerrainError> {
        let (reply, answer) = pending();
        if let Err(error) = ferroan_scripting::admit_source_len(source.len()) {
            let _ = reply.send(RegionScriptOutcome::Refused(error.to_string()));
            return Ok(answer);
        }
        self.request(Request::StartRegionScript {
            item,
            source: source.to_vec(),
            parcel_allows,
            sink,
            layout,
            reply,
        })?;
        Ok(answer)
    }

    /// Block the frame thread. The next heartbeat measures the gap this leaves.
    #[cfg(test)]
    pub fn stall(&self, duration: Duration) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Stall { duration, reply })?;
        Ok(answer)
    }

    /// One object say on channel 0. The caller blocks until the frame returns
    /// the stored prim's name, owner and world position. A missing prim is
    /// `Ok(None)`. Any channel other than 0 is `Ok(None)` and is not a viewer
    /// packet. A second call while one is blocked is [`TerrainError::SayInFlight`].
    /// Do not call this from the frame thread: the reply would wait for the
    /// thread that is blocked in the call. Queuing the packet on a viewer is
    /// the client chat seat (`client.chat-queue` stays 64). This function does
    /// not open a circuit.
    pub fn object_say(
        &self,
        source: Uuid,
        channel: i32,
        message: &str,
    ) -> Result<Option<ChatFromSimulator>, TerrainError> {
        if channel != 0 {
            return Ok(None);
        }
        if self
            .say_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(TerrainError::SayInFlight);
        }
        let _guard = SayFlight(&self.say_in_flight);
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(Request::ObjectSay {
                source,
                reply: reply_tx,
            })
            .map_err(|_| TerrainError::Stopped)?;
        let Some((position, name, owner)) = reply_rx.recv().map_err(|_| TerrainError::Stopped)?
        else {
            return Ok(None);
        };
        let text = cap_object_say(message);
        let mut packet = ChatFromSimulator::default();
        packet.chat_data.from_name = name_field(&name, OBJECT_SAY_NAME);
        packet.chat_data.source_id = source;
        packet.chat_data.owner_id = owner;
        packet.chat_data.source_type = SOURCE_OBJECT;
        packet.chat_data.chat_type = CHAT_SAY;
        packet.chat_data.audible = AUDIBLE_FULLY;
        packet.chat_data.position = Vec3::from_array(position);
        packet.chat_data.message = message_field(text, OBJECT_SAY_FIELD);
        Ok(Some(packet))
    }

    /// Positions for one forwarded `ChatFromViewer`. Missing agents are omitted.
    pub fn chat_positions(
        &self,
        agents: &[Uuid],
    ) -> Result<Pending<HashMap<Uuid, [f32; 3]>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Places {
            agents: agents.to_vec(),
            reply,
        })?;
        Ok(answer)
    }

    /// The serve for this agent ended. Every post already queued applies
    /// first, then the presence and its viewer go. The answer is where the
    /// presence was and its look, or `None` when there was none. A full
    /// inbound queue cannot keep a ghost.
    pub fn remove(&self, agent: Uuid) -> Result<Pending<Option<Leaving>>, TerrainError> {
        self.remove_if(agent, None)
    }

    /// Remove the presence only when `owner` still seated it. A replacement
    /// generation's view child stays.
    pub fn remove_owned(
        &self,
        agent: Uuid,
        owner: Uuid,
    ) -> Result<Pending<Option<Leaving>>, TerrainError> {
        self.remove_if(agent, Some(owner))
    }

    fn remove_if(
        &self,
        agent: Uuid,
        owner: Option<Uuid>,
    ) -> Result<Pending<Option<Leaving>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Remove {
            agent,
            owner,
            reply,
        })?;
        Ok(answer)
    }

    /// The movement intent. This does not take an inbound slot.
    pub fn motion(&self, agent: Uuid) -> Result<Pending<Option<Motion>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Motion { agent, reply })?;
        Ok(answer)
    }

    /// The stored pose. This does not take an inbound slot.
    pub fn presence(&self, agent: Uuid) -> Result<Pending<Option<Presence>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Read { agent, reply })?;
        Ok(answer)
    }

    /// `ScenePresence.IsViewerUIGod` as the attach path stored it on the
    /// viewer's link; the frame's hide checks read the same flag
    /// (`viewer_is_god`). `None` when no viewer carries that agent. This
    /// does not take an inbound slot.
    pub fn viewer_god(&self, agent: Uuid) -> Result<Pending<Option<bool>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ViewerGod { agent, reply })?;
        Ok(answer)
    }

    pub fn frames(&self) -> Result<Pending<u64>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::Frames { reply })?;
        Ok(answer)
    }

    /// The pose the last heartbeat reply stored. Crate-internal: a cached
    /// position read must not call [`Physics::sample`].
    #[cfg(test)]
    pub(crate) fn last_physics_pose(&self) -> Result<Pending<Pose>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::PhysicsPose { reply })?;
        Ok(answer)
    }

    /// The console `physics` key. A token `bool.TryParse` accepts sets the
    /// flag. Any other token leaves it. Returns the flag after the key.
    pub fn set_physics(&self, token: &str) -> Result<Pending<bool>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::SetPhysics {
            token: token.to_owned(),
            reply,
        })?;
        Ok(answer)
    }

    /// The estate debug request (`EstateManagementModule.cs` 1633–1657).
    ///
    /// The stored disable flag is the caller's. `PhysicsEnabled` changes only
    /// when the commands module is present, through the physics key
    /// `(!disablePhysics).ToString()` (`SceneCommandsModule.cs` 195–199).
    /// Without that module the worker's flag stays. The viewer packet that
    /// delivers this request is not decoded here.
    pub fn estate_debug(
        &self,
        commands_present: bool,
        disable_physics: bool,
    ) -> Result<Pending<bool>, TerrainError> {
        if commands_present {
            let token = if disable_physics { "False" } else { "True" };
            self.set_physics(token)
        } else {
            let (reply, answer) = pending();
            self.request(Request::PhysicsFlag { reply })?;
            Ok(answer)
        }
    }

    /// Queue one script ray for the next simulate (`JoltScene.cs` 2802–2811).
    ///
    /// A disabled interval leaves it queued. The reply arrives on the first
    /// successful heartbeat, which answers before the step. This owner does
    /// not cast, so the ray misses. Past [`REQUEST_QUEUE`] held rays and
    /// bodies, the reply is [`Refusal::Full`] and the ray is not stored.
    pub fn queue_script_ray(&self) -> Result<Pending<Result<RayReply, Refusal>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::QueueRay { reply })?;
        Ok(answer)
    }

    /// Queue one body for the next simulate. It is inserted before the step,
    /// and the reply is the view after that step. A disabled interval leaves
    /// it queued. A failed heartbeat puts it back. Past [`REQUEST_QUEUE`]
    /// held rays and bodies, the reply is [`Refusal::Full`].
    pub fn queue_body(
        &self,
        placed: PlacedBody,
    ) -> Result<Pending<Result<StepView, Refusal>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::QueueBody { placed, reply })?;
        Ok(answer)
    }

    /// Note one stand-in ray that the next enabled heartbeat clears. The
    /// disabled frame leaves it. This counter is not a queued simulator ray.
    #[cfg(test)]
    pub(crate) fn note_pending_ray(&self) -> Result<Pending<u32>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::NotePendingRay { reply })?;
        Ok(answer)
    }

    /// The pose of the last heartbeat that answered a held ray or body.
    #[cfg(test)]
    pub(crate) fn held_answered_pose(&self) -> Result<Pending<Option<Pose>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::HeldAnsweredPose { reply })?;
        Ok(answer)
    }

    /// Rays still waiting for simulate.
    #[cfg(test)]
    pub(crate) fn pending_rays(&self) -> Result<Pending<u32>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::PendingRays { reply })?;
        Ok(answer)
    }

    /// Ask the physics worker for its pose. This waits on the worker, so a
    /// disabled interval must still answer it.
    #[cfg(test)]
    pub(crate) fn sample_physics(&self) -> Result<Pending<Result<Pose, Refusal>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::SamplePhysics { reply })?;
        Ok(answer)
    }

    /// The water plane the worker's scene stores. Tests only: the region
    /// entry reads back what a `set_water_height` pushed to the worker, as
    /// the recording reads the backend's `_waterHeight`.
    #[cfg(test)]
    pub(crate) fn scene_water_height(
        &self,
    ) -> Result<Pending<Result<f32, ferroan_physics::NativeError>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::SceneWaterHeight { reply })?;
        Ok(answer)
    }

    /// The bilinear height the worker's retained field reads at region XY.
    /// Tests only: the startup map reads back this way, as `TerrainHeightAt`
    /// reads the scene's `_terrainField`. The terrain tick stores only until
    /// a caller runs it, and the tick's `PhysicsScene.SetTerrain` step
    /// (`TerrainModule.cs` 949-960) lands with that caller.
    #[cfg(test)]
    pub(crate) fn scene_terrain_height(
        &self,
        x: f32,
        y: f32,
    ) -> Result<Pending<Result<f32, ferroan_physics::NativeError>>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::SceneTerrainHeight { x, y, reply })?;
        Ok(answer)
    }

    /// `SceneObjectGroup.SetInertiaData` (`SceneObjectGroup.cs` 6573–6590)
    /// for one part: the frame stores the override on the group's root and
    /// the next hand-off forwards it to the worker, where the Jolt module's
    /// empty virtual writes nothing — the body's mass, centre of mass and
    /// inertia stay the ones it was created with. A negative mass clears the
    /// stored override, as the C# method nulls it. Tests only: Q530's OSSL
    /// bodies are what call it in a region.
    #[cfg(test)]
    pub(crate) fn set_inertia_data(
        &self,
        local_id: u32,
        data: &crate::PhysicsInertia,
    ) -> Result<(), TerrainError> {
        self.push(Inbound::SetInertiaData {
            local_id,
            data: data.clone(),
        })
    }

    /// `SceneObjectGroup.GetInertiaData` (6547–6571) over the worker's
    /// readouts for the group's parts: a physical root's actor base data, a
    /// non-physical part's computed data. `None` is an unknown or hidden
    /// part. Tests only, as above.
    #[cfg(test)]
    pub(crate) fn get_inertia_data(
        &self,
        local_id: u32,
    ) -> Result<
        Pending<Result<Option<crate::PhysicsInertia>, ferroan_physics::NativeError>>,
        TerrainError,
    > {
        let (reply, answer) = pending();
        self.request(Request::GetInertiaData { local_id, reply })?;
        Ok(answer)
    }

    /// Tests only: one root's stored override and every pair the hand-offs
    /// have forwarded to the worker. The run loop answers the request after
    /// it has drained every post made before the call and handed the queue
    /// to the worker, so the answer observes the post's store and forward.
    #[cfg(test)]
    pub(crate) fn inertia_observation(
        &self,
        root: u32,
    ) -> Result<Pending<InertiaObservation>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::InertiaState { root, reply })?;
        Ok(answer)
    }

    fn request(&self, request: Request) -> Result<(), TerrainError> {
        self.tx.send(request).map_err(|_| TerrainError::Stopped)
    }

    fn push(&self, post: Inbound) -> Result<(), TerrainError> {
        push_inbound(&self.inbound, post)?;
        // Wake the tick wait so the post is applied before the next frame.
        // One wake covers every post until the frame drains again.
        if !self.wake.swap(true, Ordering::AcqRel) {
            let _ = self.tx.send(Request::Wake);
        }
        Ok(())
    }
}

impl Drop for TerrainFrame {
    fn drop(&mut self) {
        let _ = self.tx.send(Request::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn no_friend_grant(_: Uuid, _: Uuid) -> bool {
    false
}

fn push_inbound(tx: &SyncSender<Inbound>, post: Inbound) -> Result<(), TerrainError> {
    match tx.try_send(post) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_)) => {
            refuse(
                REGION_SCENE_INBOUND,
                Kind::Hard,
                SCENE_INBOUND as u64,
                SCENE_INBOUND as u64 + 1,
                "scene-inbound",
            );
            Err(TerrainError::InboundFull)
        }
        Err(TrySendError::Disconnected(_)) => Err(TerrainError::Stopped),
    }
}

fn frame_wait() -> Duration {
    Duration::from_secs_f32(FRAME_TIME)
}

/// The next tick is one frame after the last one was due, as `Scene.Update`
/// sleeps for what is left of `FrameTime`. A tick that started more than a
/// frame late runs the next one at once and does not try to catch up further.
fn next_tick(due: Instant, started: Instant) -> Instant {
    let next = due + frame_wait();
    if next < started { started } else { next }
}

fn drain_inbound(rx: &Receiver<Inbound>, wake: &AtomicBool, scene: &mut Scene) {
    scene.note_occupancy();
    // Clear before draining. A post that still finds the flag set relies on
    // a wake already sent, and every request drains again on receipt.
    wake.swap(false, Ordering::AcqRel);
    while let Ok(post) = rx.try_recv() {
        apply(post, scene);
        // C# sends the pack from the packet handler that changed the set.
        scene.send_animation_packs();
    }
}

fn apply(post: Inbound, scene: &mut Scene) {
    let presences = &mut scene.presences;
    match post {
        Inbound::Child { agent, child } => {
            // Provisional `IsChildAgent` (`EntityTransferModule.cs` 1418).
            // The parcel stays: `HasMovedAway` still reads it (1461), and a
            // failed hop restores the flag (1435). `MakeChildAgent` is what
            // zeroes it (`ScenePresence.cs` 1787–1790), after that check.
            if let Some(avatar) = presences.get_mut(&agent) {
                avatar.body.set_child(child);
            }
            if child && let Some(viewer) = scene.viewers.get_mut(&agent) {
                viewer.initial.made_child();
            }
        }
        Inbound::HandshakeReply { agent, flags } => {
            if let Some(viewer) = scene.viewers.get_mut(&agent) {
                viewer.cache_empty = flags & CACHE_EMPTY != 0;
                // `HandlerRegionHandshakeReply` (`LLClientView.cs`
                // 9311–9323): the viewer keeps the region's flags only while
                // the region object cache is on, and reads 0 otherwise.
                let handshake = if scene.interest.viewer_cache {
                    flags
                } else {
                    0
                };
                viewer.link.feed.set_handshake_flags(handshake);
                viewer.initial.handshake_reply();
            }
        }
        Inbound::Agent { agent, update } => {
            let applied = presences
                .get_mut(&agent)
                .map(|avatar| avatar.body.apply(&update, &mut avatar.pose));
            // `HandleAgentUpdate` (2842–2843) checks when only the movement
            // half was kept, and `HandleAgentCameraUpdate` (3053–3054) when
            // the camera half was: `NeedsCameraCollision` is set on both
            // (`LLClientView.cs` 8879 and 8892). Neither half reaches either
            // handler for a child or an agent in transit.
            if applied.is_some_and(|applied| applied.movement || applied.camera) {
                scene.check_camera_collision(agent);
            }
        }
        Inbound::Animations { agent, changes } => {
            if let Some(avatar) = presences.get_mut(&agent) {
                avatar.body.viewer_animations(&changes);
            }
        }
        Inbound::AlwaysRun { agent, always_run } => {
            if let Some(avatar) = presences.get_mut(&agent) {
                avatar.body.set_always_run(always_run);
            }
        }
        Inbound::Appearance { agent, input } => scene.set_appearance(agent, input, Instant::now()),
        Inbound::PropertiesFamily {
            agent,
            object_id,
            request_flags,
        } => scene.enqueue_family(agent, object_id, request_flags),
        Inbound::ObjectSelect { agent, local_ids } => scene.enqueue_selected(&agent, &local_ids),
        Inbound::DeRezDelete {
            agent,
            destination_id,
            local_ids,
        } => scene.derez_objects(
            agent,
            crate::take::DerezAction::Delete,
            destination_id,
            &local_ids,
        ),
        Inbound::DeRezTake {
            agent,
            take_copy,
            destination_id,
            local_ids,
        } => {
            let action = if take_copy {
                crate::take::DerezAction::TakeCopy
            } else {
                crate::take::DerezAction::Take
            };
            scene.derez_objects(agent, action, destination_id, &local_ids)
        }
        Inbound::DeleteRights { agent, rights } => {
            if let Some(viewer) = scene.viewers.get_mut(&agent) {
                viewer.link.rights = rights;
            }
        }
        Inbound::ObjectAdd { agent, request } => scene.add_prim(agent, &request),
        Inbound::ObjectName { agent, edits } => scene.rename_parts(agent, &edits),
        Inbound::ObjectDescription { agent, edits } => scene.describe_parts(agent, &edits),
        Inbound::ObjectSaleInfo { agent, blocks } => scene.set_sale_info(agent, &blocks),
        Inbound::ObjectDeselect { local_ids } => scene.deselect_prims(&local_ids),
        Inbound::ObjectChange { agent, edits } => scene.change_objects(agent, &edits),
        Inbound::PrimAppearance { agent, edits } => scene.apply_appearances(agent, &edits),
        Inbound::PrimFlags { agent, edit } => scene.apply_flag_packet(agent, &edit),
        Inbound::PrimPermissions { agent, edits } => scene.apply_permission_packet(agent, &edits),
        #[cfg(test)]
        Inbound::SetInertiaData { local_id, data } => {
            // `SetInertiaData` writes the root's stored override and forwards
            // the value to the worker's actor at the next hand-off. It does
            // not dirty the group: the C# method leaves `HasGroupChanged`
            // false (the probe in `fixtures/regionstore/inertia.json`), so
            // the stored value reaches a backup only after another edit.
            if let Some(root) = scene.objects.set_inertia_data(local_id, &data) {
                scene.inertia_pending.push((
                    root,
                    ferroan_physics::InertiaData {
                        mass: data.mass,
                        center: data.center,
                        inertia: data.inertia,
                        rotation: data.rotation,
                    },
                ));
            }
        }
        Inbound::ObjectLink {
            agent,
            parent,
            children,
        } => scene.link_objects(agent, parent, &children),
        Inbound::ObjectDelink { agent, local_ids } => scene.delink_objects(agent, &local_ids),
        Inbound::ObjectDuplicate {
            agent,
            group_id,
            offset,
            flags,
            local_ids,
        } => scene.duplicate_objects(agent, group_id, offset, flags, &local_ids),
        Inbound::EconomyDataRequest { agent } => {
            // `EconomyDataRequestHandler` (698–706) reads the module's fields
            // and `RegionInfo.ObjectCapacity`. An unregistered module left no
            // subscriber (`OnNewClient` 295–305 runs only inside `AddRegion`'s
            // guard), so nothing goes out.
            if let Some(data) = scene
                .money
                .economy_data(scene.parcel_region.object_capacity)
            {
                scene.send(&agent, AvatarPacket::EconomyData(data));
            }
        }
        Inbound::MoneyBalanceRequest {
            agent,
            client_session,
            request_agent,
            request_session,
            transaction_id,
        } => match scene.money.send_money_balance(
            agent,
            client_session,
            request_agent,
            request_session,
            transaction_id,
        ) {
            MoneyAction::Reply(reply) => {
                scene.send(&agent, AvatarPacket::MoneyBalanceReply(reply));
            }
            MoneyAction::Alert(text) => {
                scene.send(&agent, AvatarPacket::Alert(text.to_owned()));
            }
            MoneyAction::None => {}
        },
        Inbound::RequestPayPrice { agent, object_id } => {
            // `LocateSceneClientIn` (615–627): the answer comes from the
            // scene where the agent is a live root presence — not deleted,
            // not a child. A departure removes the presence, so membership
            // is the liveness half; the frame is the agent's scene here,
            // the circuit's own region, so the search collapses to this.
            let rooted = presences
                .get(&agent)
                .is_some_and(|avatar| !avatar.body.is_child());
            // `GetSceneObjectPart(objectID)` (Scene.cs 5894) matches the
            // part by its full id and drops a deleted group (SceneGraph.cs
            // 1316–1334). `root_of_uuid` resolves the root whichever part
            // was asked, as `enqueue_family` does for the properties
            // family, and `parts_of` hides a removed one the same way.
            if rooted
                && let Some(root) = scene
                    .objects
                    .root_of_uuid(object_id)
                    .and_then(|root| scene.objects.parts_of(root).map(|(_, root)| root))
            {
                match scene.money.request_pay_price(object_id, root.pay_price) {
                    PayPriceAction::Reply(reply) => {
                        scene.send(&agent, AvatarPacket::PayPriceReply(reply));
                    }
                    PayPriceAction::None => {}
                }
            }
        }
    }
}

/// One answered call. Returns false for `Stop`.
fn answer(
    request: Request,
    scene: &mut Scene,
    map: Option<&Heightmap>,
    layers: &[TerrainLayer],
    frames: u64,
    physics_pose: Pose,
) -> bool {
    let fly_slow = scene.fly_slow;
    let culling_on = scene.interest.enabled;
    #[cfg(not(test))]
    let _ = physics_pose;
    let said = match &request {
        Request::ObjectSay { source, .. } => Some(scene.objects.speaker(*source)),
        _ => None,
    };
    let presences = &mut scene.presences;
    match request {
        Request::CameraReply { agent, viewer, ray } => scene.camera_reply(agent, viewer, ray),
        Request::Height { x, y, reply } => {
            let height = map.map(|map| map.height_at(x, y)).unwrap_or(0.0);
            let _ = reply.send(height);
        }
        Request::Layers { reply } => {
            let _ = reply.send(layers.to_vec());
        }
        Request::Read { agent, reply } => {
            let _ = reply.send(presences.get(&agent).map(|avatar| avatar.pose));
        }
        Request::ViewerGod { agent, reply } => {
            let _ = reply.send(
                scene
                    .viewers
                    .get(&agent)
                    .map(|viewer| viewer.link.viewer_god),
            );
        }
        Request::Motion { agent, reply } => {
            let _ = reply.send(presences.get(&agent).map(|avatar| avatar.body.view()));
        }
        Request::Frames { reply } => {
            let _ = reply.send(frames);
        }
        #[cfg(test)]
        Request::PhysicsPose { reply } => {
            let _ = reply.send(physics_pose);
        }
        Request::SetPhysics { token, reply } => {
            scene.physics_enabled = console_physics(scene.physics_enabled, &token);
            let _ = reply.send(scene.physics_enabled);
        }
        Request::PhysicsFlag { reply } => {
            let _ = reply.send(scene.physics_enabled);
        }
        Request::QueueRay { reply } => {
            if held_len(scene) >= REQUEST_QUEUE {
                refuse_held(scene);
                let _ = reply.send(Err(Refusal::Full));
            } else {
                scene.held_rays.push(reply);
            }
        }
        Request::QueueBody { placed, reply } => {
            if held_len(scene) >= REQUEST_QUEUE {
                refuse_held(scene);
                let _ = reply.send(Err(Refusal::Full));
            } else {
                scene.held_bodies.push((placed, reply));
            }
        }
        #[cfg(test)]
        Request::NotePendingRay { reply } => {
            scene.pending_rays = scene.pending_rays.saturating_add(1);
            let _ = reply.send(scene.pending_rays);
        }
        #[cfg(test)]
        Request::PendingRays { reply } => {
            let _ = reply.send(scene.pending_rays);
        }
        #[cfg(test)]
        Request::HeldAnsweredPose { reply } => {
            let _ = reply.send(scene.held_answered_pose);
        }
        #[cfg(test)]
        Request::SamplePhysics { reply } => {
            // The frame loop answers this with the worker. A direct call has
            // no worker to ask.
            let _ = reply.send(Err(Refusal::Stopped));
        }
        #[cfg(test)]
        Request::SceneWaterHeight { reply } | Request::SceneTerrainHeight { reply, .. } => {
            // The frame loop answers these with the worker. A direct call has
            // no worker to ask.
            let _ = reply.send(Err(ferroan_physics::NativeError::Refused(Refusal::Stopped)));
        }
        #[cfg(test)]
        Request::GetInertiaData { reply, .. } => {
            // The frame loop answers this with the worker. A direct call has
            // no worker to ask.
            let _ = reply.send(Err(ferroan_physics::NativeError::Refused(Refusal::Stopped)));
        }
        #[cfg(test)]
        Request::InertiaState { root, reply } => {
            // The frame loop answers this after the drain and the hand-off.
            // A direct call answers with what the scene holds then.
            let _ = reply.send(inertia_observation_for_test(scene, root));
        }
        Request::Remove {
            agent,
            owner,
            reply,
        } => {
            if owner.is_some_and(|owner| {
                presences
                    .get(&agent)
                    .is_some_and(|avatar| avatar.owner != owner)
            }) {
                let _ = reply.send(None);
                return true;
            }
            let root = presences
                .get(&agent)
                .is_some_and(|avatar| !avatar.body.is_child());
            // `FlushAppearanceSaveOnClose` (`OnRemovePresence`, raised at
            // `Scene.cs` 3866 while the presence is still in the graph): a
            // pending row write is made now, before the viewer and look go.
            scene.flush_appearance_save(agent);
            if let Some(viewer) = scene.viewers.remove(&agent) {
                scene.board.remove(viewer.local_id);
                // `RemoveClient` kills a root on every client.
                if root {
                    scene.kill_everywhere(viewer.local_id);
                }
            }
            scene.appearance.remove(&agent);
            let presences = &mut scene.presences;
            let leaving = presences.remove(&agent).map(|avatar| Leaving {
                position: avatar.pose.position,
                look_at: look_at(avatar.body.camera_at_axis()),
            });
            let _ = reply.send(leaving);
        }
        Request::Attach { agent, link, reply } => {
            let local_id = match scene.viewers.get(&agent) {
                Some(viewer) => viewer.local_id,
                None => scene.local_ids.allocate(),
            };
            link.feed.configure_culling(scene.interest);
            link.feed.set_viewer(agent);
            scene.viewers.insert(
                agent,
                Viewer {
                    camera: Default::default(),
                    local_id,
                    link,
                    initial: InitialData::default(),
                    last: LastSent::default(),
                    coarse: CoarseState::default(),
                    // Set before any reply. Pin8's flags start at 0; see `Viewer`.
                    cache_empty: true,
                },
            );
            let _ = reply.send(local_id);
        }
        Request::Pose {
            agent,
            pose,
            owner,
            reply,
        } => {
            if let Some(avatar) = presences.get(&agent)
                && avatar.body.child_agent()
                && avatar.owner == owner
            {
                // A view child this generation seated stays. Chat must not
                // replace it with a login hold, or the neighbour enable
                // treats it as a root. Another generation's pose replaces it.
                let _ = reply.send(avatar.pose);
            } else {
                let mut pose = pose;
                // `ScenePresence` constructor: a login `StartFar` is not above 32,
                // so culling stores `DefaultDrawDistance` (16) instead of 255.
                if culling_on {
                    pose.draw_distance = crate::culling::DEFAULT_CULLING_DRAW_DISTANCE;
                }
                let mut avatar = Avatar::new(agent, pose, fly_slow);
                // Chat can read this pose immediately. The actor waits until
                // the arrival packet samples it, or a tick would change the
                // position that packet and GridUser still report.
                avatar.body.set_actor(false);
                avatar.owner = owner;
                let pose = avatar.pose;
                presences.insert(agent, avatar);
                let _ = reply.send(pose);
            }
        }
        Request::ViewChild {
            agent,
            mut pose,
            owner,
            reply,
        } => {
            // `RemoveClient` kills only a root (`Scene.cs` 3983–3993).
            // Replacing another generation's child drops the board entry
            // and does not send `KillObject`. The viewer entry stays so
            // the new attach keeps the local id. A same generation re-seat
            // of a view child does not kill.
            let existing = scene.presences.get(&agent);
            let kill_root = existing.is_some_and(|existing| !existing.body.is_child());
            if existing.is_some()
                && let Some(local_id) = scene.viewers.get(&agent).map(|viewer| viewer.local_id)
            {
                scene.board.remove(local_id);
                if kill_root {
                    for (other, _) in scene.viewer_order() {
                        if other != agent && scene.is_open(&other) {
                            scene.send(&other, AvatarPacket::Kill(vec![local_id]));
                        }
                    }
                }
            }
            // `ScenePresence` constructor (`ScenePresence.cs` 1190–1197) while
            // culling is on. A `far` above 32 is kept. Anything else, including
            // a missing CreateAgent key stored as −1, is the 16 m default.
            // A hop uses the setter in `Complete`, not this rule.
            if culling_on {
                pose.draw_distance = crate::culling::kept_far(pose.draw_distance);
            }
            let mut avatar = Avatar::new(agent, pose, fly_slow);
            avatar.body.set_draw_distance(pose.draw_distance);
            avatar.body.set_child(true);
            avatar.body.set_actor(false);
            avatar.owner = owner;
            let stored = avatar.pose;
            scene.presences.insert(agent, avatar);
            let _ = reply.send(stored);
        }
        Request::ChildPosition {
            agent,
            update,
            reply,
        } => {
            let (interval_ms, distance) = scene.watch.reprioritize();
            let settings = scene.interest;
            let stored = place_child_position(
                presences,
                &scene.viewers,
                agent,
                update,
                InterestGate {
                    interval_ms,
                    distance,
                    culling: settings.enabled,
                    region_x: settings.region_x,
                    region_y: settings.region_y,
                },
            );
            let _ = reply.send(stored);
        }
        Request::MakeChild { agent, reply } => {
            if let Some(avatar) = presences.get_mut(&agent) {
                avatar.body.set_child(true);
                avatar.body.set_actor(false);
                // `MakeChildAgent` zeroes the parcel id and the hide
                // (`ScenePresence.cs` 1787–1790).
                avatar.parcel = None;
                avatar.parcel_hide = false;
            }
            if let Some(viewer) = scene.viewers.get_mut(&agent) {
                viewer.initial.made_child();
            }
            let _ = reply.send(());
        }
        Request::Seat { agent, reply } => {
            let seat = presences.get(&agent).map(|avatar| Seat {
                pose: avatar.pose,
                child: avatar.body.child_agent(),
                actor: avatar.body.has_actor(),
                camera: avatar.body.view().camera_center,
            });
            let _ = reply.send(seat);
        }
        Request::Arrive {
            agent,
            pose,
            look_at,
            reply,
        } => {
            let avatar = presences
                .entry(agent)
                .or_insert_with(|| Avatar::new(agent, pose, fly_slow));
            arrive_at_rest(avatar);
            // `CompleteMovement` turns a non-crossing arrival to the look it
            // sends in `AgentMovementComplete` (`RotateToLookAt`).
            avatar
                .body
                .turn_to(look_rotation(look_at), &mut avatar.pose);
            let pose = avatar.pose;
            // The fields, not the property: no parcel-cross check. The sends
            // below read the parcel (`ScenePresence.cs` 2407–2422, then 2482).
            scene.stamp_arrival_parcel(agent);
            scene.announce(agent);
            // The parcel element follows `AgentMovementComplete`. The circuit
            // posts `InitialLand` after that datagram (`ScenePresence.cs` 2441,
            // then 2475).
            let _ = reply.send(pose);
        }
        Request::InitialLand { agent, reply } => {
            scene.send_parcel_at(agent);
            let _ = reply.send(());
        }
        Request::MovedAway { agent, away, reply } => {
            // `MakeChildAgent` resets the animations.
            if let Some(avatar) = presences.get_mut(&agent) {
                avatar.body.reset_animations();
            }
            scene.moved_away(agent, &away);
            let _ = reply.send(());
        }
        Request::Places { agents, reply } => {
            let mut found = HashMap::new();
            for agent in agents {
                if let Some(avatar) = presences.get(&agent) {
                    found.insert(agent, avatar.pose.position);
                }
            }
            let _ = reply.send(found);
        }
        Request::ObjectSay { reply, .. } => {
            let _ = reply.send(said.flatten());
        }
        Request::Teleport {
            agent,
            request,
            reply,
        } => {
            let position = place_teleport(map, &request);
            let look_at = flatten_look(request.look_at);
            let avatar = presences
                .entry(agent)
                .or_insert_with(|| Avatar::new(agent, fresh(position, culling_on), fly_slow));
            let mut flags = request.flags;
            if avatar.body.flying() {
                flags |= TELEPORT_IS_FLYING;
            }
            // `TeleportWithMomentum` stands a sitter up first (`StandUp(false)`).
            if avatar.body.is_sitting() {
                avatar.body.stand_up();
            }
            avatar.pose.position = position;
            avatar
                .body
                .turn_to(look_rotation(look_at), &mut avatar.pose);
            avatar.pose.velocity = [0.0, 0.0, 0.0];
            avatar.body.halt_command();
            avatar.body.clear_contact();
            // C# sends a terse update here without the thresholds
            // (`ScenePresence.cs` line 1880). Ferroan leaves it to the next
            // frame's test, so a landing under 0.05 m away sends nothing.
            let _ = reply.send(TeleportStored {
                pose: avatar.pose,
                look_at,
                flags,
            });
        }
        Request::Complete { agent, hop, reply } => {
            let landed = hop.position;
            let avatar = presences
                .entry(agent)
                .or_insert_with(|| Avatar::new(agent, fresh(landed, culling_on), fly_slow));
            avatar.pose.position = hop.position;
            // `CopyFrom` sets `DrawDistance = cAgent.Far` through the setter,
            // which floors at 32 (`ScenePresence.cs` 5323 and 721).
            // `apply_return` is that setter. The constructor's 16 m default
            // does not replace it.
            avatar.body.apply_return(&hop.data, &mut avatar.pose);
            // CompleteMovement's RotateToLookAt replaces the copied body rotation.
            avatar
                .body
                .turn_to(look_rotation(hop.look_at), &mut avatar.pose);
            hold_for_arrival(avatar);
            // A teleport sets CrossingFlags to 0, so this is not the
            // border-crossing child pass (ScenePresence.cs 2573–2584).
            let _ = reply.send(avatar.pose);
        }
        Request::CrossDone { root, crossed } => scene.finish_crossing(root, crossed),
        Request::ChildSettled {
            agent,
            epoch,
            committed,
        } => {
            if let Some(avatar) = presences.get_mut(&agent) {
                settle_gate(&mut avatar.gate, epoch, committed, scene_now_ms());
            }
        }
        Request::ChildKnown { agent, others } => {
            if let Some(avatar) = presences.get_mut(&agent) {
                avatar.gate.known_other = others;
            }
        }
        Request::Departure { agent, reply } => {
            let departure = presences.get(&agent).map(|avatar| {
                let view = avatar.body.view();
                Departure {
                    always_run: view.always_run,
                    flying: avatar.body.flying(),
                    animations: avatar.body.animator().transfer(),
                    camera_center: view.camera_center,
                    head_rotation: view.head_rotation,
                    body_rotation: view.body_rotation,
                }
            });
            let _ = reply.send(departure);
        }
        Request::ParcelOut { send, reply } => {
            scene.parcel_out = Some(send);
            let _ = reply.send(());
        }
        Request::ParcelRegion { region, reply } => {
            scene.parcel_region = region;
            let _ = reply.send(());
        }
        Request::MoneyConfig { config, reply } => {
            scene.money = crate::money::MoneyModule::new(config);
            let _ = reply.send(());
        }
        Request::NpcConfig { config, reply } => {
            scene.npc = crate::npc::NpcModule::new(config);
            let _ = reply.send(());
        }
        Request::AddNpc { agent, pose, reply } => {
            // `AddRegion` registers `INPCModule` only while `Enabled`
            // (`NPCModule.cs` 78–82), so a region whose `[NPC]` section is
            // missing or false has no create path and nothing to seat. The
            // refusal is not a bound, so it reports no limit id: the module is
            // simply not there, as a disabled money module registers no
            // handler (Q614).
            if scene.npc.enabled() {
                // `Scene.AddNewAgent(npcAvatar, PresenceType.Npc)`
                // (`NPCModule.cs` 228): a presence with no viewer circuit.
                // There is no `viewers` entry, so the presence has no UDP
                // session and no caps, and neither grid detector reports it —
                // both return on `sp.IsNPC` before they report
                // (`PresenceDetector.cs` 66–67, `ActivityDetector.cs` 69–70).
                // The cap is the module's gate on the create that drives this
                // (`NPCModule.cs` 162–166), P5.41; the presence itself carries
                // no owner, group, appearance or attachments until then.
                let mut avatar = Avatar::new(agent, pose, scene.fly_slow);
                avatar.presence = crate::npc::PresenceType::Npc;
                // `AddNewAgent` creates the presence through
                // `CreateAndAddChildScenePresence` (`Scene.cs` 3436) and
                // `CompleteMovement` — which P5.41's `CreateNPC` calls, with the
                // in-memory circuit — is what makes it root. So the seat holds
                // the actor exactly as a login pose does (`Request::Pose`), and
                // an NPC walk is the Phase 3 character's (P5.42).
                avatar.body.set_actor(false);
                let stored = avatar.pose;
                scene.presences.insert(agent, avatar);
                let _ = reply.send(Some(stored));
            } else {
                let _ = reply.send(None);
            }
        }
        Request::FlySlow { fly_slow, reply } => {
            scene.fly_slow = fly_slow;
            for avatar in scene.presences.values_mut() {
                avatar.body.set_fly_slow(fly_slow);
            }
            let _ = reply.send(());
        }
        Request::UseTrashOnDelete { use_trash, reply } => {
            scene.use_trash_on_delete = use_trash;
            let _ = reply.send(());
        }
        Request::InventoryCreateUpdate { deleter, item } => {
            scene.deliver_create_update(deleter, &item);
        }
        Request::GiveAlert { agent, text } => {
            scene.send(&agent, AvatarPacket::AgentAlert(text));
        }
        Request::GiveDone { job, outcome } => {
            scene.deliver_give(job, outcome);
        }
        Request::GiveOut { send, reply } => {
            scene.give_out = Some(send);
            let _ = reply.send(());
        }
        Request::ImRegion { region_id, reply } => {
            scene.im_region_id = region_id;
            let _ = reply.send(());
        }
        Request::Interest { settings, reply } => {
            scene.interest = settings;
            let _ = reply.send(());
        }
        Request::WaterHeight { height, reply } => {
            scene.water_height = height;
            // `JoltScene.SetWaterLevel` (`JoltScene.cs` 3691-3695) stores the
            // scene copy and pushes the backend. The push to the worker goes
            // out with the next hand-off; the answer does not wait on it, as
            // the C# scene-level store is unconditional and a backend refusal
            // is counted there, not answered here.
            scene.water_pending = Some(height);
            let _ = reply.send(());
        }
        Request::AllowDamage {
            allow_damage,
            reply,
        } => {
            if let Some(value) = allow_damage {
                scene.allow_damage = value;
            }
            let _ = reply.send(scene.allow_damage);
        }
        Request::DamageListener { listener, reply } => {
            scene.damage_listener = listener;
            let _ = reply.send(());
        }
        Request::Invulnerable {
            agent,
            invulnerable,
            reply,
        } => {
            if let Some(avatar) = scene.presences.get_mut(&agent) {
                avatar.health.set_invulnerable(invulnerable);
            }
            let _ = reply.send(());
        }
        Request::Damage {
            agent,
            batch,
            announce,
            caller,
            reply,
        } => {
            let outcome = scene.apply_damage(agent, batch, announce, caller);
            let _ = reply.send(outcome);
        }
        Request::ParcelProperties {
            agent,
            query,
            reply,
        } => {
            scene.answer_parcel(agent, query);
            let _ = reply.send(());
        }
        Request::InstallBackup { policy, reply } => {
            scene
                .objects
                .set_persist_window(policy.min_ticks, policy.max_ticks);
            scene.backup = policy;
            let _ = reply.send(());
        }
        Request::ForcedBackup { reply } => {
            scene.backup_stopped = true;
            scene.note_occupancy();
            let mut clock = crate::viewer_cache::utc_ticks;
            let prepared = scene.objects.collect_backup(
                crate::viewer_cache::utc_ticks(),
                &scene.backup,
                true,
                true,
                &mut clock,
            );
            for id in &prepared.full {
                scene.offer_edit(&[Offer::Full(*id)]);
            }
            scene.objects.commit_backup(&prepared.roots);
            let _ = reply.send(prepared.batch);
        }
        Request::Objects { agent, ids, reply } => {
            scene.request_objects(agent, &ids);
            let _ = reply.send(());
        }
        Request::RegionLocation { location, reply } => {
            scene.script_clock.location = location;
            let _ = reply.send(());
        }
        Request::ScriptClock { reply } => {
            let clock = match scene.script_clock.thread.as_ref() {
                Some(thread) => RegionClock {
                    sim_fps: thread.region_fps().unwrap_or(0.0),
                    time_dilation: thread.region_time_dilation().unwrap_or(0.0),
                },
                None => RegionClock {
                    sim_fps: 0.0,
                    time_dilation: 0.0,
                },
            };
            let _ = reply.send(clock);
        }
        Request::RezScript {
            id,
            source,
            lsl,
            routing,
            reply,
            _ticket,
        } => match scene.script_clock.thread.as_ref() {
            Some(thread) => {
                // The script thread's completion answers a rez it admitted.
                // A refused admission drops that completion, so the frame
                // keeps a second hold on the reply and answers with the
                // refusal itself.
                let held = Arc::new(Mutex::new(Some(reply)));
                let done = Arc::clone(&held);
                let sent = thread.rez_script(
                    id,
                    &source,
                    lsl,
                    routing,
                    |_say| {},
                    move |result| {
                        if let Some(reply) = take_reply(&done) {
                            let _ = reply.send(result);
                        }
                    },
                );
                if let Err(error) = sent {
                    log::warn!("ferroan-scene: rez script {id}: {error}");
                    if let Some(reply) = take_reply(&held) {
                        let _ = reply.send(Err(RezError::Exec(error)));
                    }
                }
            }
            None => {
                let _ = reply.send(Err(RezError::Exec(ExecError::Open)));
            }
        },
        Request::RezInventory { agent, rez, reply } => {
            let consumed = scene.rez_inventory(agent, *rez);
            let _ = reply.send(consumed);
        }
        Request::DerezScript { id, reply } => {
            let removed = scene
                .script_clock
                .thread
                .as_ref()
                .is_some_and(|thread| thread.derez(id).unwrap_or(false));
            let _ = reply.send(removed);
        }
        Request::StartRegionScript {
            item,
            source,
            parcel_allows,
            sink,
            layout,
            reply,
        } => {
            // The frame re-reads the item: the region walked the stored
            // groups before the fetch, and the part or item may have moved
            // on since. A stopped or gone item is not started, and an empty
            // source is the pin's missing asset.
            let outcome = match scene.script_clock.thread.as_ref() {
                Some(thread) => {
                    match stored_item(&scene.objects.groups, item.part_id, item.item_id) {
                        None => RegionScriptOutcome::Stopped,
                        Some(stored) if !stored.running => RegionScriptOutcome::Stopped,
                        Some(_) if source.is_empty() => RegionScriptOutcome::MissingAsset,
                        // The stored item's flags carry its saved engine
                        // choice, read with the source and the layout.
                        Some(stored) => decide(
                            thread,
                            item,
                            &source,
                            parcel_allows,
                            sink,
                            stored.flags,
                            layout,
                        ),
                    }
                }
                None => RegionScriptOutcome::Refused(
                    "the region's script thread is not open".to_owned(),
                ),
            };
            let _ = reply.send(outcome);
        }
        #[cfg(test)]
        Request::Stall { duration, reply } => {
            std::thread::sleep(duration.min(Duration::from_secs(2)));
            let _ = reply.send(());
        }
        Request::Wake => {}
        Request::Stop => return false,
        #[cfg(test)]
        Request::HoldRezFollow { hold, reply } => {
            scene.rez_follow_hold = hold;
            let _ = reply.send(());
        }
        #[cfg(test)]
        Request::ScheduleRezFollow { reply } => {
            scene.rez_follow_hold = false;
            scene.schedule_rez_follow_ups(true);
            let _ = reply.send(());
        }
    }
    true
}

impl Avatar {
    fn new(agent: Uuid, pose: Presence, fly_slow: bool) -> Self {
        let mut body = Body::new(&pose);
        body.set_agent(agent);
        body.set_fly_slow(fly_slow);
        let interest = Interest {
            busy: true,
            last_position: pose.position,
            last_draw: -1000.0,
            last_ms: 0,
        };
        Self {
            body,
            pose,
            // 1243: the constructor's `HealRate = 0.5f`, with the frame's own
            // `FrameTime` as `Scene.FrameTime` (1047–1048).
            health: AvatarHealth::new(FRAME_TIME),
            gate: ChildGate::default(),
            presence: crate::npc::PresenceType::default(),
            parcel: None,
            parcel_hide: false,
            last_move: pose.position,
            interest,
            owner: Uuid::nil(),
        }
    }
}

/// `UpdateChildAgent(AgentPosition)` on the frame: store the shifted pose,
/// then `checkRePrioritization`. A root presence does not move. God state
/// and the throttle scale are outside this call.
fn place_child_position(
    presences: &mut HashMap<Uuid, Avatar>,
    viewers: &HashMap<Uuid, Viewer>,
    agent: Uuid,
    update: ChildViewUpdate,
    gate: InterestGate,
) -> Option<ChildViewStored> {
    let applied = {
        let avatar = presences.get_mut(&agent)?;
        if !avatar.body.child_agent() {
            return Some(ChildViewStored {
                applied: false,
                pose: avatar.pose,
                camera: avatar.body.view().camera_center,
                reprioritized: false,
            });
        }
        avatar
            .body
            .place_child_view(update.position, update.camera, update.far, &mut avatar.pose)
    };
    if !applied {
        return None;
    }
    let reprioritized = reprioritize_interest(presences, viewers, agent, gate);
    let avatar = presences.get(&agent)?;
    Some(ChildViewStored {
        applied: true,
        pose: avatar.pose,
        camera: avatar.body.view().camera_center,
        reprioritized,
    })
}

/// The interval, distance and culling flag one `checkRePrioritization` uses.
struct InterestGate {
    interval_ms: f32,
    distance: f32,
    culling: bool,
    region_x: u32,
    region_y: u32,
}

/// The sample `checkRePrioritization` reads. Culling is the scene flag.
struct InterestSample {
    now_ms: i64,
    deleted: bool,
    active: bool,
    busy: bool,
    culling: bool,
    region_x: f32,
    region_y: f32,
    position: [f32; 3],
    draw: f32,
    last_ms: i64,
    last_position: [f32; 3],
    last_draw: f32,
    /// `Scene.ReprioritizationInterval`, milliseconds, compared as a float.
    interval_ms: f32,
    /// `Scene.ReprioritizationDistance`, already at least 32 m.
    distance: f32,
}

/// `ScenePresence.checkRePrioritization` (`ScenePresence.cs` 4679–4721).
/// True when the client should `ReprioritizeUpdates`.
fn reprioritize_due(sample: &InterestSample) -> bool {
    if sample.deleted || !sample.active || sample.busy {
        return false;
    }
    let by_draw = sample.culling
        && crate::culling::draw_change_forces(
            sample.draw,
            sample.last_draw,
            sample.distance,
            sample.region_x as u32,
            sample.region_y as u32,
        );
    let elapsed = child_elapsed_ms(sample.now_ms, sample.last_ms) as f32;
    crate::culling::reprioritize_due(
        by_draw,
        elapsed,
        sample.interval_ms,
        length_sq(sample.position, sample.last_position),
        sample.distance,
    )
}

/// Run `checkRePrioritization` and, when it fires, `ReprioritizeUpdates`.
/// With culling on that is `CheckGroupsInView`, which also reassigns queue
/// priorities. With culling off only the queue is reassigned. The call is
/// synchronous: the frame thread is the C# fire-and-forget, and the busy
/// flag does not span a request. The stamp is `Avatar.interest`.
fn reprioritize_interest(
    presences: &mut HashMap<Uuid, Avatar>,
    viewers: &HashMap<Uuid, Viewer>,
    agent: Uuid,
    gate: InterestGate,
) -> bool {
    let Some(avatar) = presences.get(&agent) else {
        return false;
    };
    let active = viewers
        .get(&agent)
        .is_some_and(|viewer| viewer.link.circuit_open.load(Ordering::Acquire));
    let sample = InterestSample {
        now_ms: scene_now_ms(),
        deleted: false,
        active,
        busy: avatar.interest.busy,
        culling: gate.culling,
        region_x: gate.region_x as f32,
        region_y: gate.region_y as f32,
        position: avatar.pose.position,
        draw: avatar.pose.draw_distance,
        last_ms: avatar.interest.last_ms,
        last_position: avatar.interest.last_position,
        last_draw: avatar.interest.last_draw,
        interval_ms: gate.interval_ms,
        distance: gate.distance,
    };
    if !reprioritize_due(&sample) {
        return false;
    }
    let position = sample.position;
    let draw = sample.draw;
    if let Some(avatar) = presences.get_mut(&agent) {
        avatar.interest.busy = true;
        avatar.interest.last_position = position;
        avatar.interest.last_draw = draw;
    }
    if let Some(viewer) = viewers.get(&agent) {
        let looker = PriorityViewer {
            agent_id: agent,
            position: Some(position),
            sitting_on: None,
        };
        if gate.culling {
            viewer
                .link
                .feed
                .check_groups_in_view(&looker, viewer.local_id, draw);
        } else {
            let avatars = viewers
                .iter()
                .map(|(id, viewer)| (viewer.local_id, *id))
                .collect();
            viewer.link.feed.reprioritize(&looker, &avatars);
        }
    }
    if let Some(avatar) = presences.get_mut(&agent) {
        avatar.interest.last_ms = scene_now_ms();
        avatar.interest.busy = false;
    }
    true
}

/// A new physics actor on arrival: `MakeRootAgent` adds one at rest
/// for a teleport. The record stays; the command does not. The tick may run
/// after this returns.
fn arrive_at_rest(avatar: &mut Avatar) {
    avatar.pose.velocity = [0.0, 0.0, 0.0];
    avatar.body.halt_command();
    avatar.body.set_child(false);
    avatar.body.new_actor();
}

/// A hop completion: root and at rest, as `arrive_at_rest`, but the actor
/// waits for the arrival packet's sample (`Request::Arrive`), as a login
/// pose does. The circuit reports this position to GridUser and Presence
/// before it sends `AgentMovementComplete`. A tick in between would move
/// the avatar, and the packet would not carry the landing GridUser got.
fn hold_for_arrival(avatar: &mut Avatar) {
    avatar.pose.velocity = [0.0, 0.0, 0.0];
    avatar.body.halt_command();
    avatar.body.set_child(false);
    avatar.body.set_actor(false);
}

fn fresh(position: [f32; 3], culling_on: bool) -> Presence {
    Presence {
        position,
        rotation: [0.0, 0.0, 0.0, 1.0],
        velocity: [0.0, 0.0, 0.0],
        control_flags: 0,
        draw_distance: if culling_on {
            crate::culling::DEFAULT_CULLING_DRAW_DISTANCE
        } else {
            255.0
        },
    }
}

/// `TeleportAgentWithinRegion` after the circuit has kept the offset inside
/// this region. Ground height is this frame's map, or the flat default.
/// This is the only copy of the landing rule.
fn place_teleport(map: Option<&Heightmap>, request: &LocalTeleport) -> [f32; 3] {
    let mut position = request.position;
    if !(position[0] >= 0.0
        && position[0] < request.size_x
        && position[1] >= 0.0
        && position[1] < request.size_y)
    {
        position = EMERGENCY;
    }
    if position[0] == 128.0 && position[1] == 128.0 && position[2] == 22.5 {
        position = request.default_landing;
    }
    let ground = map
        .map(|map| map.height_at(position[0], position[1]))
        .unwrap_or(DEFAULT_HEIGHT);
    let limit = ground + request.half_height + 0.1;
    if position[2] < limit && limit.is_finite() {
        position[2] = limit;
    }
    // NaN stays NaN. The bounds are finite and ordered.
    position[2] = position[2].clamp(MIN_HEIGHT, MAX_HEIGHT);
    position
}

fn flatten_look(mut look_at: [f32; 3]) -> [f32; 3] {
    look_at[2] = 0.0;
    if look_at[0].abs() < 0.01 && look_at[1].abs() < 0.01 {
        look_at[0] = 1.0;
        look_at[1] = 0.0;
    }
    look_at
}

/// `RotateToLookAt` when the avatar is not seated. A level heading becomes
/// that yaw. A heading with no horizontal length stays the identity.
fn look_rotation(look_at: [f32; 3]) -> [f32; 4] {
    let horizontal = look_at[0] * look_at[0] + look_at[1] * look_at[1];
    if horizontal < 0.0001 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let cosine = (look_at[0] / horizontal.sqrt()).clamp(-1.0, 1.0);
    let half = cosine.acos() * 0.5;
    let sine = if look_at[1] >= 0.0 {
        half.sin()
    } else {
        -half.sin()
    };
    [0.0, 0.0, sine, half.cos()]
}

fn scene_now_ms() -> i64 {
    i64::try_from(clock_ms(Instant::now())).unwrap_or(i64::MAX)
}

/// `ScenePresence.RegionViewDistance`: draw + 64, clamped to the region limits.
/// A zero result is the child half's early return.
fn region_view(draw: f32, min: f32, max: f32) -> f32 {
    let (low, high) = if min <= max { (min, max) } else { (max, min) };
    if !low.is_finite() || !high.is_finite() {
        return 0.0;
    }
    (draw + 64.0).clamp(low, high)
}

fn length_sq(left: [f32; 3], right: [f32; 3]) -> f32 {
    let dx = left[0] - right[0];
    let dy = left[1] - right[1];
    let dz = left[2] - right[2];
    dx * dx + dy * dy + dz * dz
}

/// `Util.EnvironmentTickCountSubtract` (`Util.cs` 3620). TickCount is masked
/// to 30 bits. A negative difference adds the modulus, so arrival's
/// `now + 10000` and `SendInitialData`'s `now + 15000` look older than their
/// gates and do not hold them (TB155, D113).
fn child_elapsed_ms(now_ms: i64, last_ms: i64) -> i64 {
    let diff = now_ms.wrapping_sub(last_ms);
    if diff >= 0 {
        diff
    } else {
        diff.saturating_add(CHILD_TICK_MODULUS)
    }
}

/// The child half of `CheckForSignificantMovement` (lines 4750–4828).
/// The 16 m trigger is not here: a move whose square is 256 enables nothing
/// and, once a neighbour is known, sends `AgentPosition`.
fn due(gate: &ChildGate, sample: &ChildSample) -> ChildDue {
    if sample.child || !gate.armed || gate.busy || sample.view == 0.0 {
        return ChildDue::None;
    }
    if child_elapsed_ms(sample.now_ms, gate.last_ms) < CHILD_UPDATES_MS {
        return ChildDue::None;
    }
    let view_changed = (sample.view - gate.last_view).abs() > CHILD_RANGE_CHANGE;
    let dx = sample.position[0] - gate.check_position[0];
    let dy = sample.position[1] - gate.check_position[1];
    if view_changed || dx * dx + dy * dy > CHILD_CHECK_DISTANCE_SQ {
        return ChildDue::Enable;
    }
    if !gate.known_other {
        return ChildDue::None;
    }
    let draw_changed = (sample.draw - gate.last_draw).abs() > CHILD_RANGE_CHANGE;
    let moved = length_sq(sample.position, gate.update_position) > CHILD_UPDATE_DISTANCE_SQ;
    if sample.god != gate.last_god || draw_changed || moved {
        ChildDue::Position
    } else {
        ChildDue::None
    }
}

fn child_notice(
    presences: &HashMap<Uuid, Avatar>,
    viewers: &HashMap<Uuid, Viewer>,
    agent: Uuid,
    pass: ChildPass,
    settle: bool,
    epoch: u64,
) -> Option<ChildNotice> {
    let avatar = presences.get(&agent)?;
    let height = viewers
        .get(&agent)
        .map(|viewer| viewer.link.look.height)
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or(CHILD_DEFAULT_HEIGHT);
    Some(ChildNotice {
        agent,
        pass,
        position: avatar.pose.position,
        velocity: avatar.pose.velocity,
        camera: avatar.body.view().camera_center,
        draw_distance: avatar.pose.draw_distance,
        height,
        god: false,
        settle,
        epoch,
    })
}

fn offer_child(watch: &ChildWatch, notice: ChildNotice) -> bool {
    let slot = match watch.sender.try_lock() {
        Ok(slot) => slot,
        Err(std::sync::TryLockError::Poisoned(poison)) => poison.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return false,
    };
    let Some(sender) = slot.as_ref() else {
        return false;
    };
    match sender.try_send(notice) {
        Ok(()) => true,
        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
            let configured = sender.max_capacity() as u64;
            refuse(
                REGION_CHILD_NOTICES,
                Kind::Soft,
                configured,
                configured.saturating_add(1),
                "child-notice",
            );
            false
        }
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => false,
    }
}

fn snap_of(gate: &ChildGate) -> ChildSnap {
    ChildSnap {
        update_position: gate.update_position,
        check_position: gate.check_position,
        draw: gate.last_draw,
        view: gate.last_view,
        god: gate.last_god,
    }
}

fn restore_snap(gate: &mut ChildGate, saved: ChildSnap) {
    gate.update_position = saved.update_position;
    gate.check_position = saved.check_position;
    gate.last_draw = saved.draw;
    gate.last_view = saved.view;
    gate.last_god = saved.god;
}

fn stamp_arrival(gate: &mut ChildGate, pose: &Presence, view: f32, now_ms: i64) {
    gate.last_ms = now_ms.saturating_add(CHILD_ARRIVAL_STAMP_MS);
    gate.update_position = pose.position;
    gate.check_position = pose.position;
    gate.last_draw = pose.draw_distance;
    gate.last_view = view;
    gate.last_god = false;
    gate.busy = false;
    gate.armed = true;
    gate.arrival_pending = false;
    gate.saved = None;
    // Drop any pass that has not settled yet. Its later settle must not
    // replace this stamp.
    gate.epoch = gate.epoch.wrapping_add(1);
    gate.inflight = 0;
}

fn advance_enable(gate: &mut ChildGate, pose: &Presence, view: f32, epoch: u64) {
    gate.saved = Some(snap_of(gate));
    gate.check_position = pose.position;
    gate.update_position = pose.position;
    gate.last_draw = pose.draw_distance;
    gate.last_view = view;
    gate.last_god = false;
    gate.busy = true;
    gate.epoch = epoch;
    gate.inflight = epoch;
}

fn advance_position(gate: &mut ChildGate, pose: &Presence, epoch: u64) {
    gate.saved = Some(snap_of(gate));
    gate.update_position = pose.position;
    gate.last_draw = pose.draw_distance;
    gate.last_god = false;
    gate.busy = true;
    gate.epoch = epoch;
    gate.inflight = epoch;
}

fn rollback_gate(gate: &mut ChildGate) {
    gate.busy = false;
    gate.inflight = 0;
    if let Some(saved) = gate.saved.take() {
        restore_snap(gate, saved);
    }
}

fn settle_gate(gate: &mut ChildGate, epoch: u64, committed: bool, now_ms: i64) {
    if epoch == 0 || gate.inflight != epoch {
        return;
    }
    gate.busy = false;
    gate.inflight = 0;
    gate.last_ms = now_ms;
    if committed {
        gate.saved = None;
    } else if let Some(saved) = gate.saved.take() {
        restore_snap(gate, saved);
    }
}

/// Arrival's `EnableChildAgents`. A full channel leaves the pass pending
/// and does not stamp the arrival time.
fn schedule_arrival(scene: &mut Scene, agent: Uuid, now_ms: i64) {
    let away = scene
        .presences
        .get(&agent)
        .is_none_or(|avatar| avatar.body.child_agent());
    if away {
        return;
    }
    let (min, max) = scene.watch.limits();
    let Some(notice) = child_notice(
        &scene.presences,
        &scene.viewers,
        agent,
        ChildPass::Enable,
        false,
        0,
    ) else {
        return;
    };
    if offer_child(&scene.watch, notice) {
        if let Some(avatar) = scene.presences.get_mut(&agent) {
            let view = region_view(avatar.pose.draw_distance, min, max);
            stamp_arrival(&mut avatar.gate, &avatar.pose, view, now_ms);
        }
    } else if let Some(avatar) = scene.presences.get_mut(&agent) {
        avatar.gate.arrival_pending = true;
    }
}

fn consider_children(scene: &mut Scene, now_ms: i64) {
    let agents: Vec<Uuid> = scene.presences.keys().copied().collect();
    for agent in agents {
        consider_child(scene, agent, now_ms);
    }
}

fn consider_child(scene: &mut Scene, agent: Uuid, now_ms: i64) {
    let away = scene
        .presences
        .get(&agent)
        .is_none_or(|avatar| avatar.body.child_agent());
    if away {
        if let Some(avatar) = scene.presences.get_mut(&agent) {
            avatar.gate.arrival_pending = false;
        }
        return;
    }
    if scene
        .presences
        .get(&agent)
        .is_some_and(|avatar| avatar.gate.arrival_pending)
    {
        schedule_arrival(scene, agent, now_ms);
        return;
    }
    let (min, max) = scene.watch.limits();
    let Some(avatar) = scene.presences.get(&agent) else {
        return;
    };
    let view = region_view(avatar.pose.draw_distance, min, max);
    let sample = ChildSample {
        now_ms,
        child: false,
        position: avatar.pose.position,
        draw: avatar.pose.draw_distance,
        view,
        god: false,
    };
    let decision = due(&avatar.gate, &sample);
    let pass = match decision {
        ChildDue::None => return,
        ChildDue::Enable => ChildPass::Enable,
        ChildDue::Position => ChildPass::Position,
    };
    let epoch = avatar.gate.epoch.wrapping_add(1);
    let Some(notice) = child_notice(&scene.presences, &scene.viewers, agent, pass, true, epoch)
    else {
        return;
    };
    let Some(avatar) = scene.presences.get_mut(&agent) else {
        return;
    };
    match decision {
        ChildDue::Enable => advance_enable(&mut avatar.gate, &avatar.pose, view, epoch),
        ChildDue::Position => advance_position(&mut avatar.gate, &avatar.pose, epoch),
        ChildDue::None => return,
    }
    if !offer_child(&scene.watch, notice)
        && let Some(avatar) = scene.presences.get_mut(&agent)
    {
        rollback_gate(&mut avatar.gate);
    }
}

/// `[Startup] physics = Jolt` and no `[Jolt]` keys. Callers that have the
/// region's ini pass that to [`TerrainFrame::with_object_settings`] instead.
fn default_jolt_config() -> Result<Config, TerrainError> {
    Config::parse("[Startup]\nphysics = Jolt\n").map_err(|_| TerrainError::Thread)
}

struct HeldSlot<T> {
    inbox: mpsc::Receiver<Result<T, Refusal>>,
    reply: oneshot::Sender<Result<T, Refusal>>,
}

fn held_len(scene: &Scene) -> usize {
    scene
        .held_rays
        .len()
        .saturating_add(scene.held_bodies.len())
}

fn refuse_held(scene: &Scene) {
    refuse(
        PHYSICS_REQUEST_QUEUE,
        Kind::Hard,
        REQUEST_QUEUE as u64,
        u64::try_from(held_len(scene).saturating_add(1)).unwrap_or(u64::MAX),
        "physics",
    );
}

/// Post one heartbeat with the rays and bodies the frame is holding.
///
/// Success forwards each reply and, in tests, clears the stand-in counter.
/// A post that does not reach the worker puts the list back. A worker that
/// already took the list answers whatever it sent and closes the rest.
fn take_physics_heartbeat(physics: &Physics, scene: &mut Scene) -> Result<Pose, Refusal> {
    let rays = std::mem::take(&mut scene.held_rays);
    let bodies = std::mem::take(&mut scene.held_bodies);
    let mut held = Vec::with_capacity(rays.len().saturating_add(bodies.len()));
    let mut ray_wait = Vec::with_capacity(rays.len());
    for reply in rays {
        let (tx, rx) = mpsc::channel();
        held.push(HeldWork::Ray(tx));
        ray_wait.push(HeldSlot { inbox: rx, reply });
    }
    let mut body_wait = Vec::with_capacity(bodies.len());
    for (placed, reply) in bodies {
        let (tx, rx) = mpsc::channel();
        held.push(HeldWork::Body { placed, reply: tx });
        body_wait.push(HeldSlot { inbox: rx, reply });
    }
    match physics.frame_tick_held(f64::from(FRAME_TIME), held) {
        Ok(pose) => {
            #[cfg(test)]
            {
                if !ray_wait.is_empty() || !body_wait.is_empty() {
                    scene.held_answered_pose = Some(pose);
                }
                scene.pending_rays = 0;
            }
            finish_held(ray_wait);
            finish_held(body_wait);
            Ok(pose)
        }
        Err((refusal, returned)) => {
            if returned.is_empty() {
                finish_held(ray_wait);
                finish_held(body_wait);
            } else {
                restore_held(scene, returned, ray_wait, body_wait);
            }
            Err(refusal)
        }
    }
}

/// `RaycastWorld` for each ray `checkCameraCollision` made. The worker queues
/// it and the next heartbeat casts it (`JoltScene.cs` 2681–2705). A ray the
/// worker answers at once, a miss past `physics.camera-ray-backlog`, runs its
/// callback now, so a paused region does not keep it. The frame never holds
/// more unanswered rays than the worker can queue; a ray past that is the
/// same miss.
fn submit_camera_rays(physics: &Physics, scene: &mut Scene) {
    for (agent, viewer, ray) in std::mem::take(&mut scene.camera_out) {
        if scene.camera_waiting.len() >= ferroan_physics::CAMERA_RAY_BACKLOG {
            deliver_camera_replies(scene);
        }
        if scene.camera_waiting.len() >= ferroan_physics::CAMERA_RAY_BACKLOG {
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_CAMERA_RAY_BACKLOG,
                ferroan_diag::Kind::Hard,
                ferroan_physics::CAMERA_RAY_BACKLOG as u64,
                scene.camera_waiting.len() as u64 + 1,
                "scene.camera",
            );
            scene.camera_reply(agent, viewer, ferroan_physics::queue_miss());
            continue;
        }
        let reply = physics.camera_ray(ray);
        match reply.try_recv() {
            Ok(answer) => scene.camera_reply(agent, viewer, answer),
            Err(mpsc::TryRecvError::Disconnected) => {
                scene.camera_reply(agent, viewer, ferroan_physics::queue_miss());
            }
            Err(mpsc::TryRecvError::Empty) => scene.camera_waiting.push(CameraWait {
                agent,
                viewer,
                reply,
            }),
        }
    }
}

/// `AddPrimShape` and `RemovePrim` for the restored and rezzed groups that
/// changed since the last call, or for every live group when `all` is set.
/// The worker's region scene is what the camera ray casts against. A root
/// whose parts would make the bodies it already has keeps them: an edit that
/// does not touch the actor (a name or a description,
/// `SceneObjectPart.cs` 1152–1157) leaves a falling body where it has
/// fallen. A root whose parts changed only friction or restitution gives the
/// bodies the new material in place (`JoltPrim.cs` 1382–1432). A root whose
/// parts changed only their size or shape re-cooks them where they are
/// (`JoltPrim.cs` 1141–1168): a lone part keeps its body and its handle, a
/// welded part keeps its place in its root's compound, and the old shape's
/// contacts go with the swap. Any other changed root loses the bodies it had
/// and gets the ones its parts make now.
fn sync_prim_bodies(physics: &Physics, scene: &mut Scene, all: bool) {
    let roots = if all {
        scene.objects.physics_roots()
    } else {
        scene.objects.take_physics_dirty()
    };
    if roots.is_empty() {
        return;
    }
    let mut remove = Vec::new();
    let mut place = Vec::new();
    let mut materials = Vec::new();
    let mut recook = Vec::new();
    for root in roots {
        let prims = scene.objects.physics_prims(root);
        if let Some(old) = scene.physics_placed.remove(&root) {
            if old == prims {
                scene.physics_placed.insert(root, old);
                continue;
            }
            if material_only(&old, &prims) {
                materials.extend(
                    old.iter()
                        .zip(&prims)
                        .filter(|(was, now)| was != now)
                        .map(|(_, now)| (now.local, now.friction, now.restitution)),
                );
                scene.physics_placed.insert(root, prims);
                continue;
            }
            if shape_only(&old, &prims) {
                // `JoltPrim.Size` and `Shape` (`JoltPrim.cs` 1141–1168) re-cook
                // the part where it is: a lone part keeps its body and its
                // handle, and a welded part keeps its place in its root's
                // compound, whose rebuild replaces the root's body. The old
                // shape's contacts go with the swap, so what the old geometry
                // was touching is reported no more.
                recook.extend(
                    old.iter()
                        .zip(&prims)
                        .filter(|(was, now)| was.shape != now.shape)
                        .map(|(_, now)| *now),
                );
                scene.physics_placed.insert(root, prims);
                continue;
            }
            remove.extend(old.iter().map(|prim| prim.local));
        }
        if !prims.is_empty() {
            scene.physics_placed.insert(root, prims.clone());
        }
        place.extend(prims);
    }
    if !materials.is_empty()
        && let Err(error) = physics.set_scene_prim_materials(materials)
    {
        log::error!("ferroan-scene: physics materials: {error}");
    }
    if !recook.is_empty() {
        // The re-cook's own count is the readout for a part the guard refused:
        // `JoltPrim.Size` returns before the assignment, so that part keeps the
        // geometry the worker placed it with while `physics_placed` above already
        // carries the new shape. The warning is what the placement below makes for
        // the same shortfall, so a refused re-cook is not silent.
        let wanted = recook.len();
        match physics.recook_scene_prims(recook) {
            Ok(applied) if applied < wanted => log::warn!(
                "ferroan-scene: {applied} of {wanted} prims re-cooked in place; \
                 the rest keep the geometry the physics scene placed them with"
            ),
            Ok(_) => {}
            Err(error) => log::error!("ferroan-scene: physics re-cook: {error}"),
        }
    }
    if remove.is_empty() && place.is_empty() {
        return;
    }
    let wanted = place.len();
    match physics.sync_scene_prims(remove, place) {
        Ok(placed) if placed < wanted => {
            log::warn!("ferroan-scene: {placed} of {wanted} prims are in the physics scene")
        }
        Ok(_) => {}
        Err(error) => log::error!("ferroan-scene: physics prims: {error}"),
    }
}

/// Whether `now` is `was` with only parts' friction or restitution changed.
fn material_only(was: &[ferroan_physics::ScenePrim], now: &[ferroan_physics::ScenePrim]) -> bool {
    was.len() == now.len()
        && was.iter().zip(now).all(|(was, now)| {
            ferroan_physics::ScenePrim {
                friction: now.friction,
                restitution: now.restitution,
                ..*was
            } == *now
        })
}

/// Whether `now` is `was` with the same parts in the same order, every part
/// carrying the same pose, flags, material and dynamics, and at least one
/// part's shape changed: its size or its profile, which is what
/// `JoltPrim.Size` and `JoltPrim.Shape` (`JoltPrim.cs` 1141–1168) set. Such a
/// root re-cooks where it is instead of losing the bodies it has.
fn shape_only(was: &[ferroan_physics::ScenePrim], now: &[ferroan_physics::ScenePrim]) -> bool {
    was.len() == now.len()
        && now.iter().any(|now| {
            was.iter()
                .any(|was| was.local == now.local && was.shape != now.shape)
        })
        && was.iter().zip(now).all(|(was, now)| {
            was.local == now.local
                && ferroan_physics::ScenePrim {
                    shape: now.shape,
                    ..*was
                } == *now
        })
}

/// Bring the worker's prims up to date, then hand it the new camera rays.
fn hand_to_physics(physics: &Physics, scene: &mut Scene) {
    sync_prim_bodies(physics, scene, false);
    submit_camera_rays(physics, scene);
    submit_scene_water(physics, scene);
    submit_inertia(physics, scene);
}

/// Push the inertia overrides a `SetInertiaData` post stored to the worker,
/// as the group's `pa?.SetInertiaData` does (`SceneObjectGroup.cs` 6589). The
/// Jolt module does not override the actor's empty virtual
/// (`PhysicsActor.cs` 643–645), so the worker accepts each value and writes
/// nothing; a refusal is logged, as the water push logs one.
fn submit_inertia(physics: &Physics, scene: &mut Scene) {
    for (local, data) in scene.inertia_pending.drain(..) {
        if let Err(error) = physics.set_inertia_data(local, &data) {
            log::error!("ferroan-scene: the inertia override did not reach the worker: {error}");
        }
        // The worker accepts the pair and writes nothing, so the tests
        // observe the forward here: every drained pair, in hand-off order,
        // refused ones included — a refusal is logged above, as the water
        // push logs one.
        #[cfg(test)]
        scene.inertia_forwarded.push((local, data));
    }
}

/// Tests only: one root's stored override and every pair the hand-offs have
/// forwarded to the worker — the observation behind [`Request::InertiaState`],
/// shared by the frame loop's arm and `answer`'s fallback arm.
#[cfg(test)]
fn inertia_observation_for_test(scene: &Scene, root: u32) -> InertiaObservation {
    InertiaObservation {
        stored: scene.objects.inertia_stored_for_test(root),
        forwarded: scene.inertia_forwarded.clone(),
    }
}

/// Push the water height a `WaterHeight` request stored to the worker, as
/// `JoltScene.SetWaterLevel` pushes the backend (`JoltScene.cs` 3691-3695).
/// The worker refuses a non-finite height and keeps its own; the frame's copy
/// keeps the value, as the scene copy does, and the refusal is logged.
fn submit_scene_water(physics: &Physics, scene: &mut Scene) {
    if let Some(height) = scene.water_pending.take()
        && let Err(error) = physics.set_scene_water(height)
    {
        log::error!("ferroan-scene: the water height did not reach the worker: {error}");
    }
}

/// Run the callback for every camera ray the worker has answered. A ray the
/// budget left queued stays for a later heartbeat. A worker that dropped a
/// ray unanswered is the teardown miss (3721–3724), so the viewer's cast is
/// not left in flight.
fn deliver_camera_replies(scene: &mut Scene) {
    let mut answered = Vec::new();
    scene
        .camera_waiting
        .retain(|wait| match wait.reply.try_recv() {
            Ok(reply) => {
                answered.push((wait.agent, wait.viewer, reply));
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => {
                answered.push((wait.agent, wait.viewer, ferroan_physics::queue_miss()));
                false
            }
        });
    for (agent, viewer, reply) in answered {
        scene.camera_reply(agent, viewer, reply);
    }
}

fn finish_held<T>(wait: Vec<HeldSlot<T>>) {
    for slot in wait {
        let answer = match slot.inbox.recv() {
            Ok(answer) => answer,
            Err(_) => Err(Refusal::Stopped),
        };
        let _ = slot.reply.send(answer);
    }
}

fn restore_held(
    scene: &mut Scene,
    returned: Vec<HeldWork>,
    ray_wait: Vec<HeldSlot<RayReply>>,
    body_wait: Vec<HeldSlot<StepView>>,
) {
    let mut rays = ray_wait.into_iter();
    let mut bodies = body_wait.into_iter();
    for work in returned {
        match work {
            HeldWork::Ray(_) => {
                if let Some(slot) = rays.next() {
                    scene.held_rays.push(slot.reply);
                }
            }
            HeldWork::Body { placed, .. } => {
                if let Some(slot) = bodies.next() {
                    scene.held_bodies.push((placed, slot.reply));
                }
            }
        }
    }
    for slot in rays {
        let answer = slot.inbox.try_recv().unwrap_or(Err(Refusal::Stopped));
        let _ = slot.reply.send(answer);
    }
    for slot in bodies {
        let answer = slot.inbox.try_recv().unwrap_or(Err(Refusal::Stopped));
        let _ = slot.reply.send(answer);
    }
}

/// Put the region's OSSL gate in front of the script thread before any
/// script starts on it (Q418, D167): the pin's engine holds the gate it read
/// at `Initialise` and every `os*` call meets it. The thread is fresh and
/// the denial text is the gate's own, so the only refusals left are a
/// stopped thread or a full command queue, neither possible before the first
/// command; either is logged.
fn install_ossl_gate(thread: &ScriptThread, gate: &OsslGate) {
    if let Err(error) = thread.set_ossl_gate(gate) {
        log::error!("ferroan-scene: the OSSL gate did not reach the script thread: {error}");
    }
}

/// The region's ini, plus the stock drop when a test opts into that box.
struct FramePhysics {
    config: Config,
    stock_heartbeat: Option<f32>,
}

#[allow(clippy::too_many_arguments)]
fn run(
    map: Option<Heightmap>,
    mut scene: Scene,
    rx: Receiver<Request>,
    inbound: Receiver<Inbound>,
    wake: Arc<AtomicBool>,
    ready: Sender<()>,
    frame_physics: FramePhysics,
    ossl: OsslGate,
) {
    let layers = map.as_ref().map(compress::land_layers).unwrap_or_default();
    // The frame's own period, not `[Startup] FrameTime`. The region's ini
    // supplies `[Jolt]` and `[Startup] physics`. Drop detaches this thread;
    // the frame does not join it. Ordinary startup leaves `stock_heartbeat`
    // empty, so the drop box is not placed.
    let started = if let Some(heartbeat) = frame_physics.stock_heartbeat {
        Physics::for_stock_drop(heartbeat)
    } else {
        Physics::start(&frame_physics.config, FRAME_TIME)
    };
    let Ok(physics) = started else {
        return;
    };
    scene.camera_supported = physics.supports_camera_ray();
    // `PhysicsScene.Initialise` (`PhysicsScene.cs` 118-122): the region's
    // field and water are on the physics scene before the first request, so
    // the scene never steps without them. A map the worker refuses — not the
    // 256 m cell count, or a non-finite cell — leaves the region without a
    // field and is logged, as the C# module logs the refused terrain body.
    if let Some(map) = map.as_ref()
        && let Err(error) = physics.set_scene_terrain(map.cells())
    {
        log::error!("ferroan-scene: the startup terrain did not reach the worker: {error}");
    }
    if let Err(error) = physics.set_scene_water(scene.water_height) {
        log::error!("ferroan-scene: the startup water did not reach the worker: {error}");
    }
    // `ApplyPhysics` for each restored group as it joins the scene, before
    // the first viewer can attach.
    sync_prim_bodies(&physics, &mut scene, true);
    // `[Startup] Normalized55FPS` defaults to true (`Scene.cs` 1148).
    let normalized = frame_physics
        .config
        .get("Startup", "Normalized55FPS")
        .is_none_or(|raw| !raw.trim().eq_ignore_ascii_case("false"));
    let factor = statistics_fps_factor(normalized, FRAME_TIME);
    *crate::sim_stats::lock(&scene.script_clock.stats) = StatsShared::new(factor, Instant::now());
    match ScriptThread::start() {
        Ok(thread) => {
            install_ossl_gate(&thread, &ossl);
            let thread = Arc::new(thread);
            // The reporter's own timer (`SimStatsReporter.cs` 185–189).
            match Reporter::start(
                Arc::clone(&scene.script_clock.stats),
                Arc::clone(&thread),
                STATS_INTERVAL,
            ) {
                Ok(reporter) => scene.script_clock.reporter = Some(reporter),
                Err(error) => log::error!("ferroan-scene: sim stats reporter: {error}"),
            }
            scene.script_clock.thread = Some(thread);
        }
        Err(error) => log::error!("ferroan-scene: script thread: {error}"),
    }
    if ready.send(()).is_err() {
        return;
    }
    let mut frames = 0u64;
    let mut physics_pose = Pose {
        ready: false,
        last_count: 0,
        total_steps: 0,
        time_dilation_bits: 1.0f32.to_bits(),
        stock_box: None,
    };
    let mut next = Instant::now() + frame_wait();
    loop {
        drain_inbound(&inbound, &wake, &mut scene);
        hand_to_physics(&physics, &mut scene);
        let now = Instant::now();
        let wait = next.saturating_duration_since(now);
        if wait.is_zero() {
            // Pose after the reply, then the stand-in. The reply carries the
            // stock drop box only when that scenario is running. An ordinary
            // region leaves it absent. P3.76 is what removes the stand-in. A refused
            // heartbeat is logged and leaves the queued ray and body in place.
            // The time is not dropped without a trace. Physics off skips the
            // worker and keeps the last dilation word. Objects and presences
            // still run. The next successful heartbeat answers the queued ray
            // and inserts the queued body before the step.
            if scene.physics_enabled {
                match take_physics_heartbeat(&physics, &mut scene) {
                    Ok(pose) => {
                        scene
                            .time_dilation
                            .store(pose.time_dilation_bits, Ordering::Release);
                        physics_pose = pose;
                    }
                    Err(error) => log::error!("ferroan-scene: physics heartbeat: {error}"),
                }
            }
            // `DrainCameraRays` answers before the step, inside `Simulate`.
            // Physics off answers nothing queued, but a worker that has gone
            // is still a miss here, so no reply waits on a paused region.
            deliver_camera_replies(&mut scene);
            frames = tick(&mut scene, map.as_ref(), frames);
            note_script_frame(&mut scene);
            next = next_tick(next, now);
            continue;
        }
        let request = match rx.recv_timeout(wait) {
            Ok(request) => request,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // A call sees every post its caller made before it.
        drain_inbound(&inbound, &wake, &mut scene);
        hand_to_physics(&physics, &mut scene);
        // A sample goes to the worker even when the heartbeat is skipped.
        #[cfg(test)]
        let request = match request {
            Request::SamplePhysics { reply } => {
                let _ = reply.send(physics.sample());
                continue;
            }
            Request::SceneWaterHeight { reply } => {
                let _ = reply.send(physics.scene_water_height());
                continue;
            }
            Request::SceneTerrainHeight { x, y, reply } => {
                let _ = reply.send(physics.scene_terrain_height_at(x, y));
                continue;
            }
            Request::GetInertiaData { local_id, reply } => {
                let _ = reply.send(scene.inertia_answer(&physics, local_id));
                continue;
            }
            Request::InertiaState { root, reply } => {
                let _ = reply.send(inertia_observation_for_test(&scene, root));
                continue;
            }
            other => other,
        };
        if !answer(
            request,
            &mut scene,
            map.as_ref(),
            &layers,
            frames,
            physics_pose,
        ) {
            break;
        }
        // An edit, rez or delete the request made reaches the worker now.
        hand_to_physics(&physics, &mut scene);
        // A local teleport stands a sitter up (`StandUp`), which sends.
        scene.send_animation_packs();
    }
}

/// The scene inputs one inventory rez reads, on the frame thread.
struct FrameRez<'a> {
    scene: &'a Scene,
    agent: Uuid,
    ray_start: [f32; 3],
    ray_end: [f32; 3],
    ray_target: Uuid,
    ray_end_is_intersection: u8,
}

impl inventory_rez::RezScene for FrameRez<'_> {
    fn place(&mut self, scale: [f32; 3]) -> [f32; 3] {
        self.scene.rez_location(
            self.ray_start,
            self.ray_end,
            self.ray_target,
            self.ray_end_is_intersection,
            scale,
        )
    }

    fn can_rez(&mut self, count: usize, position: [f32; 3]) -> bool {
        self.scene.can_rez_at(self.agent, position) && self.scene.objects.room_for_parts(count)
    }

    fn parcel_name(&self, position: [f32; 3]) -> Option<String> {
        self.scene
            .parcels
            .as_ref()?
            .at_metres(position[0], position[1])
            .map(|parcel| parcel.name.clone())
    }
}

/// The one rez answer, whichever of the frame or the script thread sends it.
fn take_reply<T>(slot: &Mutex<Option<oneshot::Sender<T>>>) -> Option<oneshot::Sender<T>> {
    slot.lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take()
}

/// End one script frame: `AddFrameStats` on the reporter's shared sums, and
/// the scene part its next report reads. The stored physics dilation
/// (`Scene.TimeDilation`) goes to the script thread without waiting for it.
/// The reporter's own timer publishes the report and alone sets the FPS
/// `llGetRegionFPS` reads (`LSL_Api.cs` 7869–7871), so a frame that queues
/// after a newer report cannot restore an older FPS.
fn note_script_frame(scene: &mut Scene) {
    let dilation = f32::from_bits(scene.time_dilation.load(Ordering::Acquire));
    let live = scene.live_stats();
    {
        let mut stats = crate::sim_stats::lock(&scene.script_clock.stats);
        stats.add_frame(Instant::now(), dilation);
        stats.set_live(live);
    }
    let Some(thread) = scene.script_clock.thread.as_ref() else {
        return;
    };
    if let Err(error) = thread.end_scene_frame(dilation) {
        log::error!("ferroan-scene: script frame: {error}");
    }
}

/// One frame: step every avatar, run `ScenePresence.Update` on each, count
/// the frame, and send the minimap dots on every 50th. Returns the count.
fn tick(scene: &mut Scene, map: Option<&Heightmap>, frames: u64) -> u64 {
    scene.schedule_rez_follow_ups(false);
    step_avatars(&mut scene.presences, map);
    consider_children(scene, scene_now_ms());
    // The delayed stop's `AddNewMovement` can change the movement state.
    scene.send_animation_packs();
    // `EventManagerOnClientMovement` after the avatar has moved. A teleport
    // only stores the new position; this is the send on the next tick.
    note_parcel_crossings(scene);
    update_presences(scene);
    heartbeat_end(scene);
    scene.send_animation_packs();
    // `HandleAppearanceUpdateTimer`: a due `AgentSetAppearance` broadcast and
    // row write. C#'s timer is a separate 500 ms loop; the frame's tick stands
    // in for it, so each fires at the first tick past its deadline.
    scene.appearance_due(Instant::now());
    // `Scene.Update` counts the frame first, then tests it.
    let frames = frames.saturating_add(1);
    if frames.is_multiple_of(COARSE_EVERY_FRAMES) {
        scene.send_coarse_locations();
    }
    // The frame's OnFrame (`Scene.cs` 1871–1878), which `WindModule.WindUpdate`
    // subscribes to: the rate gate, the prune, the generation and the packet
    // every open viewer gets.
    scene.send_wind();
    scene.note_occupancy();
    if !scene.backup_stopped {
        scene.maybe_backup(frames);
    }
    frames
}

/// `Scene.AllocateLocalId` starts at a random value below a quarter of the
/// range (`Scene.cs` line 869). The clock stands in for the random source.
fn first_local_id() -> u32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    nanos % (u32::MAX / 4)
}

/// One id space for the region, including its frame and outbound avatar packets.
#[derive(Debug)]
struct LocalIds(AtomicU32);

impl Default for LocalIds {
    fn default() -> Self {
        Self(AtomicU32::new(first_local_id()))
    }
}

impl LocalIds {
    /// SceneBase.AllocateLocalId, Pin8 c401bceecd. Skip zero on wrap.
    fn allocate(&self) -> u32 {
        loop {
            let id = self.0.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            if id != 0 {
                return id;
            }
        }
    }
}

/// What `CreateAvatartImprovedTerseBlock` and the thresholds read from one
/// presence. The stand-in never sits on an object and sets no collision plane.
fn terse_of(local_id: u32, avatar: &Avatar) -> AvatarTerse {
    let view = avatar.body.view();
    AvatarTerse {
        local_id,
        state: view.state,
        collision_plane: UNIT_W,
        position: avatar.pose.position,
        velocity: avatar.pose.velocity,
        rotation: avatar.pose.rotation,
        angular_velocity: view.angular_velocity,
        full_rotation: avatar.body.flying(),
    }
}

/// `ScenePresence.Update` for each attached viewer's avatar, after the tick:
/// the board gets the live values, and a due update goes to every attached
/// viewer (`SendTerseUpdateToAllClients`), the avatar's own included. A
/// viewer whose wait ends on this frame runs `SendInitialData` instead. A
/// child, and a login or return the arrival has not sampled, is not tested.
/// The other side's priority is `BestAvatarResponsiveness`.
fn update_presences(scene: &mut Scene) {
    let mut due = Vec::new();
    let mut initial = Vec::new();
    for (agent, viewer) in &mut scene.viewers {
        let avatar = scene.presences.get(agent);
        if let Some(avatar) = avatar {
            scene.board.write(terse_of(viewer.local_id, avatar));
        }
        let seeds = viewer.link.seeds_sent.load(Ordering::Acquire);
        match viewer.initial.frame(seeds) {
            InitialStep::Wait => continue,
            InitialStep::Send => {
                initial.push(*agent);
                continue;
            }
            InitialStep::Test => {}
        }
        let Some(avatar) = avatar else {
            continue;
        };
        if avatar.body.is_child() {
            continue;
        }
        let now = terse_of(viewer.local_id, avatar);
        if viewer.last.due(&now) {
            viewer.last.store(&now);
            due.push((*agent, viewer.local_id));
        }
    }
    for agent in initial {
        scene.send_initial_data(agent);
    }
    let mut recipients = 0_usize;
    for (avatar_agent, local_id) in due {
        for (viewer_agent, viewer) in &scene.viewers {
            // `SendTerseUpdateToAgent` returns for a client that is not
            // active (C# has none before `UseCircuitCode`) and when the
            // avatar is hidden, and otherwise counts one agent update
            // (`ScenePresence.cs` 4189–4206).
            if !viewer.link.circuit_open.load(Ordering::Acquire)
                || scene.hides_from(avatar_agent, *viewer_agent)
            {
                continue;
            }
            recipients = recipients.saturating_add(1);
            let looker = PriorityViewer {
                agent_id: *viewer_agent,
                position: scene
                    .presences
                    .get(viewer_agent)
                    .map(|avatar| avatar.pose.position),
                sitting_on: None,
            };
            let entity = PriorityEntity::Avatar { id: avatar_agent };
            let priority = best_avatar_responsiveness(&looker, &entity);
            viewer.link.feed.offer_terse(priority, local_id);
        }
    }
    scene.count_agent_updates(recipients);
    consider_culling(scene);
}

/// `checkRePrioritization` for every open viewer. The pose is published even
/// when the time and distance gates say to wait, so the update loop measures
/// from where the avatar is. The stamp moves only when the check runs.
fn consider_culling(scene: &mut Scene) {
    if !scene.interest.enabled {
        return;
    }
    let settings = scene.interest;
    let agents: Vec<Uuid> = scene.viewers.keys().copied().collect();
    for agent in agents {
        let publish = {
            let Some(viewer) = scene.viewers.get(&agent) else {
                continue;
            };
            if !viewer.link.circuit_open.load(Ordering::Acquire) {
                continue;
            }
            let Some(avatar) = scene.presences.get(&agent) else {
                continue;
            };
            // `ScenePresence.Update` returns for a child before the movement
            // check. InTransit is not represented. A child `AgentPosition`
            // runs the same check from `place_child_position`.
            if avatar.body.is_child() {
                continue;
            }
            Some((
                Arc::clone(&viewer.link.feed),
                avatar.pose.position,
                avatar.pose.draw_distance,
            ))
        };
        let Some((feed, position, draw)) = publish else {
            continue;
        };
        feed.publish_pose(position, draw);
        // Busy stays set until `SendInitialData`. That is the stamp.
        reprioritize_interest(
            &mut scene.presences,
            &scene.viewers,
            agent,
            InterestGate {
                interval_ms: settings.interval_ms,
                distance: settings.distance,
                culling: true,
                region_x: settings.region_x,
                region_y: settings.region_y,
            },
        );
    }
}

/// `PhloxEngine.cs` 1877: the bounded wait after `on_damage` is skipped when the
/// thread that raised the damage IS the script thread, because a handler posted to
/// that thread could never run while the door waits for it. `script` is the script
/// thread's id when one is installed and `None` otherwise, in which case there is
/// no delivery that could post a handler either, so the door waits.
///
/// The comparison takes the caller's id rather than reading the current thread:
/// the frame thread answers the request, and reading `std::thread::current()`
/// there could never answer the question.
fn may_wait_for(caller: ThreadId, script: Option<ThreadId>) -> bool {
    script.is_none_or(|thread| caller != thread)
}

impl Scene {
    /// `ScenePresence.checkCameraCollision` (`ScenePresence.cs` 2640–2685)
    /// for one root agent after an `AgentUpdate`. A reset goes straight to
    /// the viewer. A ray waits in `camera_out` for the run loop to hand it to
    /// the physics worker, which casts it on the next heartbeat. The frame has
    /// no object seats, so `ParentID` is 0.
    fn check_camera_collision(&mut self, agent: Uuid) {
        let Some(avatar) = self.presences.get(&agent) else {
            return;
        };
        let Some(viewer) = self.viewers.get_mut(&agent) else {
            return;
        };
        let motion = avatar.body.view();
        match viewer.camera.check(
            self.camera_supported,
            motion.mouse_look,
            false,
            avatar.pose.position,
            motion.camera_center,
        ) {
            crate::avatars::CameraCheck::Idle => {}
            crate::avatars::CameraCheck::Plane(plane) => viewer
                .link
                .feed
                .send_avatar_packet(AvatarPacket::CameraConstraint(plane)),
            crate::avatars::CameraCheck::Cast(ray) => {
                self.camera_out.push((agent, viewer.local_id, ray));
            }
        }
    }

    /// `RayCastCameraCallback` (`ScenePresence.cs` 2697–2742) for the viewer
    /// the ray was cast for. A viewer that has gone, or come back with
    /// another avatar, drops the reply.
    fn camera_reply(&mut self, agent: Uuid, viewer: u32, ray: ferroan_physics::CameraReply) {
        let Some(to) = self.viewers.get_mut(&agent) else {
            return;
        };
        if to.local_id != viewer {
            return;
        }
        let solid = self.objects.parts_of(ray.id).is_some_and(|(part, _)| {
            !part.volume_detect && part.flags & crate::stored_scene::VOLUME_DETECT == 0
        });
        if let Some(plane) = to.camera.callback(ray, viewer, solid) {
            to.link
                .feed
                .send_avatar_packet(AvatarPacket::CameraConstraint(plane));
        }
    }

    /// Attached viewers in local id order, which is the order they attached.
    fn viewer_order(&self) -> Vec<(Uuid, u32)> {
        let mut order: Vec<_> = self
            .viewers
            .iter()
            .map(|(agent, viewer)| (*agent, viewer.local_id))
            .collect();
        order.sort_by_key(|(_, local_id)| *local_id);
        order
    }

    /// The scene part of the next stats report: `RecalculateStats`' root and
    /// child counts, every part, the physical parts, the region words, and
    /// the open root viewers `ForEachRootClient` reaches.
    fn live_stats(&self) -> LiveScene {
        let (mut root_agents, mut child_agents) = (0_i32, 0_i32);
        for avatar in self.presences.values() {
            if avatar.body.is_child() {
                child_agents = child_agents.saturating_add(1);
            } else {
                root_agents = root_agents.saturating_add(1);
            }
        }
        let feeds = self
            .viewers
            .iter()
            .filter(|(agent, viewer)| {
                self.is_root(agent) && viewer.link.circuit_open.load(Ordering::Acquire)
            })
            .map(|(_, viewer)| Arc::clone(&viewer.link.feed))
            .collect();
        LiveScene {
            region_x: self.script_clock.location[0],
            region_y: self.script_clock.location[1],
            region_flags: self.parcel_region.region_flags,
            // `(uint)m_objectCapacity`.
            object_capacity: self.parcel_region.object_capacity as u32,
            root_agents,
            child_agents,
            total_prims: i32::try_from(self.objects.live_prim_count()).unwrap_or(i32::MAX),
            active_prims: i32::try_from(self.objects.physical_part_count()).unwrap_or(i32::MAX),
            feeds,
        }
    }

    /// `StatsReporter.AddAgentUpdates`: avatar update recipients, which the
    /// next report scales by its interval.
    fn count_agent_updates(&self, recipients: usize) {
        if recipients == 0 {
            return;
        }
        crate::sim_stats::lock(&self.script_clock.stats)
            .add_agent_updates(i32::try_from(recipients).unwrap_or(i32::MAX));
    }

    fn is_root(&self, agent: &Uuid) -> bool {
        self.presences
            .get(agent)
            .is_some_and(|avatar| !avatar.body.is_child())
    }

    /// What `CreateAvatarUpdateBlock` reads now. The stand-in sets no
    /// collision plane and never sits on an object.
    fn full_of(&self, agent: Uuid) -> Option<AvatarFull> {
        let viewer = self.viewers.get(&agent)?;
        let avatar = self.presences.get(&agent)?;
        Some(AvatarFull {
            agent,
            local_id: viewer.local_id,
            look: Arc::clone(&viewer.link.look),
            collision_plane: UNIT_W,
            position: avatar.pose.position,
            velocity: avatar.pose.velocity,
            rotation: block_rotation(avatar.pose.rotation, avatar.body.flying()),
        })
    }

    fn send(&self, to: &Uuid, packet: AvatarPacket) {
        if let Some(viewer) = self.viewers.get(to) {
            viewer.link.feed.send_avatar_packet(packet);
        }
    }

    /// `ScenePresence.ApplyDamage` (5818–5855) for one presence, with the scene's
    /// own two inputs: the viewer's god flag (`IsViewerUIGod`, 125) and whether
    /// the caller may wait on `on_damage` (`PhloxEngine.cs` 1877). The health the
    /// answer names is the `HealthMessage` the presence's own viewer gets.
    fn apply_damage(
        &mut self,
        agent: Uuid,
        batch: DamageBatch,
        announce: bool,
        caller: ThreadId,
    ) -> Option<DamageOutcome> {
        // The listener is cloned out, so the borrow it answers with does not hold
        // `self` while the presence is taken mutably.
        let listener = self.damage_listener.clone();
        let listener = listener.as_ref().map(|listener| listener.as_ref());
        let viewer_god = self.viewer_is_god(agent);
        let script = self.script_clock.thread.as_ref().map(|thread| thread.id());
        let may_wait = may_wait_for(caller, script);
        let avatar = self.presences.get_mut(&agent)?;
        let outcome = crate::health::apply_damage(
            &mut avatar.health,
            crate::health::Door {
                agent,
                viewer_god,
                listener,
                may_wait,
            },
            &batch,
            announce,
        );
        if let Some(DamageOutcome {
            send: Some(health), ..
        }) = outcome
        {
            // 5848 and 5854: `ControllingClient.SendHealth`, the `HealthMessage`
            // on the task throttle (`LLClientView.cs` 3439–3445).
            self.send(&agent, AvatarPacket::Health(health));
        }
        outcome
    }

    /// `AvatarFactoryModule.SetAppearance` (the inner overload, 221) under the
    /// set-appearance lock, then the outer overload's (201) `SetSize`. The look
    /// is replaced as a whole, so an `Arc` another viewer already holds keeps
    /// the old bytes. A visual-parameter or texture change queues the deferred
    /// row write; the broadcast is always queued (`QueueAppearanceSend` runs
    /// whatever changed). A child queues the save nowhere
    /// (`QueueAppearanceSave`'s guard) and broadcasts nothing at fire time.
    fn set_appearance(&mut self, agent: Uuid, input: SetAppearanceInput, now: Instant) {
        let Some(viewer) = self.viewers.get_mut(&agent) else {
            // `Client_OnSetAppearance`: no presence, log and skip.
            tracing::warn!("set_appearance: no viewer for {agent}");
            return;
        };
        let current = Arc::clone(&viewer.link.look);
        let (visual_params, mut changed) =
            apply_visual_params(&current.visual_params, &input.visual_params);
        let mut texture = current.texture.clone();
        // `HandlerAgentSetAppearance` builds the texture entry only past one byte.
        if input.texture_entry.len() > 1 {
            match apply_texture_entries(&current.texture, &input.texture_entry) {
                Ok(applied) => {
                    if applied.fell_back {
                        // The stored look bytes could not be read; the bake
                        // converts onto the default entry, as C#'s presence
                        // texture would be, instead of the entry being dropped.
                        tracing::warn!(
                            "set_appearance: the stored look texture of {agent} could not be read; the bake converts onto the default entry"
                        );
                    }
                    texture = applied.texture;
                    changed |= applied.changed;
                }
                Err(error) => {
                    // A bounded refusal (`texture.bytes`, `texture.faces`) or a
                    // short entry. C# parses the packet's entry in the circuit
                    // handler, and a refusal throws out of the handler before
                    // `OnSetAppearance`, so the whole update is skipped and
                    // logged — not just the texture, and nothing is queued.
                    tracing::warn!("set_appearance: texture entry refused for {agent}: {error}");
                    return;
                }
            }
        }
        // The outer `SetAppearance` calls `SetSize` after the inner one; the
        // deferred save reads the height when it fires, so only the look needs
        // it now. The physics body resize (`ScenePresence.SetSize`) is not
        // here, and neither are the clamped X and Y (D171).
        let (_size, height) = apply_size(input.size);
        viewer.link.look = Arc::new(AvatarLook {
            first_name: current.first_name.clone(),
            last_name: current.last_name.clone(),
            title: current.title.clone(),
            visual_params,
            texture,
            height,
            hover: current.hover,
        });
        let child = self
            .presences
            .get(&agent)
            .is_some_and(|avatar| avatar.body.is_child());
        let timing = self.appearance.entry(agent).or_insert(AppearanceTiming {
            send: None,
            save: None,
        });
        timing.send = Some(now + APPEARANCE_SEND_DELAY);
        if changed && !child {
            timing.save = Some(now + APPEARANCE_SAVE_DELAY);
        }
    }

    /// The update timer's appearance half (`HandleAppearanceUpdateTimer`, 830):
    /// fire every due broadcast, then every due row write. An entry leaves when
    /// both its instants have fired. The frame ticks faster than C#'s 500 ms
    /// timer, so each fires at the first tick past its deadline.
    fn appearance_due(&mut self, now: Instant) {
        let mut send = Vec::new();
        let mut save = Vec::new();
        for (agent, timing) in &mut self.appearance {
            if timing.send.is_some_and(|due| due <= now) {
                timing.send = None;
                send.push(*agent);
            }
            if timing.save.is_some_and(|due| due <= now) {
                timing.save = None;
                save.push(*agent);
            }
        }
        self.appearance
            .retain(|_, timing| timing.send.is_some() || timing.save.is_some());
        for agent in send {
            self.broadcast_appearance(agent);
        }
        for agent in save {
            self.queue_save(agent);
        }
    }

    /// `SendAppearanceToAllOtherAgents` (4529) for one avatar: its appearance,
    /// carrying the baked texture entry, to every other open viewer that can
    /// see it, then `SendAnimPack` — the pair `AvatarFactoryModule.SendAppearance`
    /// (274-282) runs. A child broadcasts nothing. The count is the other open
    /// viewers, as C#'s `AddAgentUpdates` counts every other presence it offers
    /// to; the animation pack is not counted, and `SendAnimPack` does not count.
    fn broadcast_appearance(&mut self, agent: Uuid) {
        if self
            .presences
            .get(&agent)
            .is_some_and(|avatar| avatar.body.is_child())
        {
            return;
        }
        let Some(full) = self.full_of(agent) else {
            return;
        };
        let look = full.look;
        let others: Vec<Uuid> = self
            .viewer_order()
            .into_iter()
            .map(|(other, _)| other)
            .filter(|other| *other != agent && self.is_open(other))
            .collect();
        let count = others.len();
        for other in &others {
            if self.hides_from(agent, *other) {
                continue;
            }
            self.send(
                other,
                AvatarPacket::Appearance {
                    agent,
                    look: Arc::clone(&look),
                },
            );
        }
        self.count_agent_updates(count);
        // `SendAppearance` (AvatarFactoryModule.cs 274-282) sends the appearance
        // and then the animator's pack, so an observer and the setter each get
        // one more packet than the appearance loop above delivers.
        self.send_anim_pack(agent);
    }

    /// `ScenePresence.SendAnimPack`'s fan-out (4652-4665) for one avatar's
    /// current animation set: every open viewer that is not hidden from it, **the
    /// setter included** — `SendAnimPackToOthers` is the variant that drops the
    /// sender, and `SendAppearance` calls the former. The child guard is
    /// `ScenePresenceAnimator.SendAnimPack`'s own (854-868); `broadcast_appearance`
    /// has already returned for a child, so it holds again here rather than only
    /// at the call site.
    fn send_anim_pack(&self, agent: Uuid) {
        let Some(avatar) = self.presences.get(&agent) else {
            return;
        };
        if avatar.body.is_child() {
            return;
        }
        let animations = avatar.body.animator().animations().arrays();
        for (viewer, _) in self.viewer_order() {
            if self.is_open(&viewer) && !self.hides_from(agent, viewer) {
                self.send(
                    &viewer,
                    AvatarPacket::Animations {
                        agent,
                        animations: animations.clone(),
                    },
                );
            }
        }
    }

    /// `SaveAppearance`'s hand-off: one job carrying the look's current visual
    /// parameters and height. The region's worker re-reads the stored row and
    /// writes it back through `setavatar`. A full queue refuses the job and
    /// reports (`region.appearance-saves`); the look keeps the change, so a
    /// later edit queues it again.
    ///
    /// A child writes nothing here, which is `SaveAppearance`'s authoritative
    /// write barrier (902-912) and not the queue-time guard `QueueAppearanceSave`
    /// (387-404) already carries: the timer fires up to 5 s after the change, so
    /// a root that hopped away inside that window is a child here, and
    /// `FlushAppearanceSaveOnClose` (144) skips a child on removal as well. Both
    /// of those paths reach this function, so the guard is here.
    fn queue_save(&self, agent: Uuid) {
        let Some(viewer) = self.viewers.get(&agent) else {
            return;
        };
        if self
            .presences
            .get(&agent)
            .is_some_and(|avatar| avatar.body.is_child())
        {
            return;
        }
        let Some(tx) = &self.save_tx else {
            return;
        };
        let look = Arc::clone(&viewer.link.look);
        let job = AppearanceSave {
            agent,
            visual_params: look.visual_params.clone(),
            height: look.height,
        };
        match tx.try_send(job) {
            Ok(()) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                refuse(
                    REGION_APPEARANCE_SAVES,
                    Kind::Hard,
                    APPEARANCE_SAVE_JOBS as u64,
                    (APPEARANCE_SAVE_JOBS + 1) as u64,
                    "appearance-saves",
                );
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                // No save worker holds the receiver: the region has no avatar
                // service URI. That is not the queue bound and no queue depth
                // was measured, so the job is dropped with its own line
                // instead of borrowing `region.appearance-saves` and an
                // invented observed value, as `region.take-jobs` does for the
                // copy queue.
                tracing::error!(
                    "ferroan-scene: the appearance-save queue is closed; the pending row write was dropped without a save worker"
                );
            }
        }
    }

    /// `FlushAppearanceSaveOnClose` (132), raised by `Request::Remove` while the
    /// presence is still here: a pending row write is made now instead of at
    /// its deadline. Nothing pending writes nothing.
    fn flush_appearance_save(&mut self, agent: Uuid) {
        let pending = self
            .appearance
            .get_mut(&agent)
            .is_some_and(|timing| timing.save.take().is_some());
        if pending {
            self.queue_save(agent);
        }
    }

    /// `CopyBundleToInventory` 623–640's reply: the deleter's own client when
    /// the item owner is the deleter — every Take and TakeCopy, and a delete
    /// of the deleter's own object — and the item owner's presence otherwise,
    /// the god delete of another's object. C#'s `notifyUser?.` swallows the
    /// absent presence the same way [`Self::send`] swallows the absent viewer.
    fn deliver_create_update(&self, deleter: Uuid, item: &crate::create_update::CreateUpdateItem) {
        let to = if item.owner_id == deleter {
            deleter
        } else if self.presences.contains_key(&item.owner_id) {
            item.owner_id
        } else {
            return;
        };
        self.send(
            &to,
            AvatarPacket::CreateUpdate(Box::new(crate::create_update::create_update_packet(
                to, item,
            ))),
        );
    }

    /// One admitted offer's answer (Q625). `Scene.GetScenePresence(recipientID)`
    /// decides the branch (`InventoryTransferModule.cs` 167 and 241-262): a
    /// recipient in the region gets the bulk-update element on their own event
    /// queue and then the rewritten instant message, in that order, so the copy
    /// is in their inventory before the message names it. A recipient outside
    /// the region needs the region instant-message sender (P4.30, P5.35), which
    /// this row does not have, so it is logged and nothing is sent — as the pin
    /// does when it has no transfer module either.
    fn deliver_give(
        &self,
        job: inventory_transfer::GiveJob,
        outcome: inventory_transfer::GiveOutcome,
    ) {
        let offer = &job.offer;
        match outcome {
            // 234: the scene's refusal text goes to the sender as an alert.
            inventory_transfer::GiveOutcome::Refused(text) => {
                self.send(&offer.sender, AvatarPacket::AgentAlert(text));
            }
            inventory_transfer::GiveOutcome::Given(copy) => {
                self.deliver_given_offer(job, copy);
            }
        }
    }

    /// A copy the service stored, for a recipient the frame can see. The
    /// presence test is the pin's `recipientAgent != null` (240 and 254).
    fn deliver_given_offer(
        &self,
        job: inventory_transfer::GiveJob,
        copy: inventory_transfer::GiveCopy,
    ) {
        let offer = &job.offer;
        if !self.presences.contains_key(&offer.recipient) {
            tracing::info!(
                "ferroan-scene: the offered item {} was copied to {} but they are not in the region; the off-region send is P5.35",
                copy.id,
                offer.recipient
            );
            return;
        }
        // 241: the bulk update goes to the recipient's own queue, with the
        // viewer's agent id and a fresh transaction id the queue's caller
        // supplies (`EventQueueGetHandlers.cs` 474).
        let transaction = Uuid::new_v4();
        let element = inventory_transfer::bulk_update_element(offer.recipient, transaction, &copy);
        self.emit_give(offer.recipient, element.as_bytes());
        // 250-257: the same message, with the session id and the bucket naming
        // the copy, to the recipient in the region.
        let message = inventory_transfer::instant_message(
            &job,
            &copy,
            self.im_region_id,
            self.im_parent_estate_id,
        );
        self.send(
            &offer.recipient,
            AvatarPacket::InstantMessage(Box::new(message)),
        );
    }

    /// Queue one element on an agent's event queue, as `emit_parcel` does for
    /// the parcel properties.
    fn emit_give(&self, agent: Uuid, element: &[u8]) {
        match &self.give_out {
            Some(send) => send(agent, element),
            // The two docs on `give_out` and `set_give_sender` promise this log,
            // and the state is worth one: the region installs the sink before
            // logins, so a give that reaches here is a mis-wired region, and the
            // recipient still gets the instant message at 250-257 telling them of
            // a copy whose element never reached their queue. `emit_parcel` stays
            // silent because its own doc says so.
            None => tracing::warn!(
                "ferroan-scene: no event-queue sink is installed, so the {}-byte bulk update for {} was dropped and the recipient is told of a copy they cannot see",
                element.len(),
                agent
            ),
        }
    }

    /// `SendLandUpdateToClient`: one sequence-0 element for the parcel under
    /// the avatar. A child, or no parcel, sends nothing and leaves the stored
    /// id alone. The circuit posts this after `AgentMovementComplete`, and
    /// the zero-flag initial-data gate posts it for a root.
    fn send_parcel_at(&mut self, agent: Uuid) {
        let position = {
            let Some(avatar) = self.presences.get(&agent) else {
                return;
            };
            if avatar.body.is_child() {
                return;
            }
            avatar.pose.position
        };
        let Some(parcels) = self.parcels.clone() else {
            return;
        };
        let Some((id, local_id, hide)) = parcels
            .at_metres(position[0], position[1])
            .map(|parcel| (parcel.id, parcel.local_id, !parcel.see_avs))
        else {
            return;
        };
        // `sendClientInitialLandInfo` assigns the property. The first id,
        // from `UUID.Zero`, does not run `ParcelCrossCheck`. A later id does.
        let previous = {
            let Some(avatar) = self.presences.get_mut(&agent) else {
                return;
            };
            let previous = avatar.parcel;
            let previous_hide = avatar.parcel_hide;
            avatar.parcel = Some(id);
            avatar.parcel_hide = hide;
            (previous, previous_hide)
        };
        self.deliver_notify(agent, local_id, id);
        if let (Some(previous), previous_hide) = previous
            && previous != id
        {
            self.parcel_cross_check(agent, id, previous, hide, previous_hide);
        }
    }

    /// `SendLandUpdateToClient` calls `SendLandProperties(0, false, 0)`, which
    /// stores sequence 0 on that parcel (`LandObject.cs` 509–519).
    fn deliver_notify(&mut self, agent: Uuid, local_id: i32, parcel_id: Uuid) {
        let Some(element) = self.parcel_element(local_id, parcel_id) else {
            return;
        };
        self.parcel_seq.insert(local_id, 0);
        self.emit_parcel(agent, &element);
    }

    /// The element for one parcel. The tally includes rezzed prims and the
    /// current selection, so a later request sees a rez or a select.
    fn parcel_element(&mut self, local_id: i32, parcel_id: Uuid) -> Option<Vec<u8>> {
        let parcels = Arc::clone(self.parcels.as_ref()?);
        let counts = self.prim_tally();
        let prims = counts.get(&parcel_id).copied().unwrap_or_default();
        parcels.parcel_properties(local_id, &self.parcel_region.element(prims))
    }

    fn prim_tally(&self) -> HashMap<Uuid, crate::parcels::PrimCounts> {
        let Some(parcels) = &self.parcels else {
            return HashMap::new();
        };
        let (selected, live, shadowed) = self.objects.count_inputs();
        let live: Vec<crate::parcels::LivePrim> = live
            .into_iter()
            .map(|prim| crate::parcels::LivePrim {
                position: prim.position,
                owner: prim.owner,
                group: prim.group,
                parts: prim.parts,
                temporary: prim.temporary,
                selected: prim.selected,
            })
            .collect();
        let posed = self.objects.posed_root_positions();
        crate::parcels::prim_counts(parcels, &self.groups, &selected, &live, &posed, &shadowed)
    }

    fn emit_parcel(&self, agent: Uuid, element: &[u8]) {
        if let Some(send) = &self.parcel_out {
            send(agent, element);
        }
    }

    /// `ClientOnParcelPropertiesRequest`. A child is not special: the packet
    /// handler does not check one. The sequence clock is the land object's.
    fn answer_parcel(&mut self, agent: Uuid, query: crate::parcels::PropertiesRequest) {
        let Some(parcels) = self.parcels.clone() else {
            return;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i32;
        let counts = self.prim_tally();
        let elements = parcels.properties_with(agent, query, now, &mut self.parcel_seq, &counts);
        for element in &elements {
            self.emit_parcel(agent, element);
        }
    }

    /// `CompleteMovement` writes the parcel fields before any avatar send
    /// (`ScenePresence.cs` 2407–2422). A missing land channel leaves the id
    /// clear. This is not the property setter, so it does not run the
    /// parcel-cross check.
    fn stamp_arrival_parcel(&mut self, agent: Uuid) {
        let position = {
            let Some(avatar) = self.presences.get(&agent) else {
                return;
            };
            if avatar.body.is_child() {
                return;
            }
            avatar.pose.position
        };
        let found = self.parcels.as_ref().and_then(|parcels| {
            parcels
                .at_metres(position[0], position[1])
                .map(|parcel| (parcel.id, !parcel.see_avs))
        });
        if let Some(avatar) = self.presences.get_mut(&agent) {
            match found {
                Some((id, hide)) => {
                    avatar.parcel = Some(id);
                    avatar.parcel_hide = hide;
                }
                None => {
                    avatar.parcel = None;
                    avatar.parcel_hide = false;
                }
            }
        }
    }

    /// `ScenePresence.IsViewerUIGod` for the hide checks. The flag lives on
    /// the viewer's link, set at attach from the GodController's initial
    /// `viewergodlevel`; an agent without a link is not one.
    fn viewer_is_god(&self, agent: Uuid) -> bool {
        self.viewers
            .get(&agent)
            .is_some_and(|viewer| viewer.link.viewer_god)
    }

    /// `ParcelHideThisAvatar` with the viewer's god exception: the hide bit
    /// stored with the subject's parcel, the viewer's parcel id differs, and
    /// the viewer is not `IsViewerUIGod` (`ScenePresence.cs` 2522 and the
    /// other hide checks). The subject's own viewer shares the id. The
    /// subject's own god flag does not lift this: C# reads the receiver's.
    fn hides_from(&self, subject: Uuid, viewer: Uuid) -> bool {
        if subject == viewer {
            return false;
        }
        let Some(subject_avatar) = self.presences.get(&subject) else {
            return false;
        };
        if !subject_avatar.parcel_hide {
            return false;
        }
        let Some(parcel_id) = subject_avatar.parcel else {
            return false;
        };
        if self.viewer_is_god(viewer) {
            return false;
        }
        self.presences.get(&viewer).and_then(|avatar| avatar.parcel) != Some(parcel_id)
    }

    /// `SendKillTo`: attachment root local ids, then the avatar. No worn
    /// attachment is on the avatar, so the list is the avatar's local id.
    fn kill_hidden(&self, subject: Uuid, viewer: Uuid) {
        let Some(local_id) = self.viewers.get(&subject).map(|viewer| viewer.local_id) else {
            return;
        };
        self.send(&viewer, AvatarPacket::Kill(vec![local_id]));
    }

    /// `SendViewTo`: the full update, the appearance and the animation pack.
    /// Worn attachments are not on the avatar, so that send is omitted
    /// (`ScenePresence.cs` 7644–7649). `SendAttachmentsToAgentNF` still
    /// begins with `SendTerseUpdateToAgentNF`, which counts one agent update
    /// for an active client even when no attachment follows (6058–6060,
    /// 4209–4218).
    fn send_view_to(&self, subject: Uuid, viewer: Uuid) {
        let Some(full) = self.full_of(subject) else {
            return;
        };
        if self.is_open(&viewer) {
            self.count_agent_updates(1);
        }
        let animations = self.animations_of(subject).unwrap_or_default();
        let look = Arc::clone(&full.look);
        self.send(&viewer, AvatarPacket::Full(full));
        self.send(
            &viewer,
            AvatarPacket::Appearance {
                agent: subject,
                look,
            },
        );
        self.send(
            &viewer,
            AvatarPacket::Animations {
                agent: subject,
                animations,
            },
        );
    }

    /// `ParcelCrossCheck` for a parcel id that changed (`ScenePresence.cs`
    /// 7455–7570). `check` is false: this is a crossing, not a flag edit.
    /// The god tests read `IsViewerUIGod`: a viewer marked as a god is not
    /// killed on the crossing, and a god subject keeps the avatars on its
    /// parcels and is shown to everyone it passes. A child subject returns.
    /// `viewsToSendme` skips a child.
    fn parcel_cross_check(
        &self,
        subject: Uuid,
        current: Uuid,
        previous: Uuid,
        current_hide: bool,
        previous_hide: bool,
    ) {
        if self
            .presences
            .get(&subject)
            .is_some_and(|avatar| avatar.body.is_child())
        {
            return;
        }
        let mut others: Vec<(Uuid, Option<Uuid>, bool)> = self
            .presences
            .iter()
            .filter_map(|(agent, avatar)| {
                if *agent == subject || !self.is_open(agent) {
                    return None;
                }
                Some((*agent, avatar.parcel, avatar.body.is_child()))
            })
            .collect();
        others.sort_by_key(|(agent, _, _)| {
            self.viewers
                .get(agent)
                .map(|viewer| viewer.local_id)
                .unwrap_or(u32::MAX)
        });
        let mut kills_to = Vec::new();
        let mut kills_me = Vec::new();
        let mut views_to = Vec::new();
        let mut views_me = Vec::new();
        let subject_god = self.viewer_is_god(subject);
        let previous_known = previous_hide && !previous.is_nil();
        if current_hide {
            if previous_known {
                for (agent, parcel, child) in &others {
                    if *parcel == Some(previous) {
                        if !self.viewer_is_god(*agent) {
                            kills_to.push(*agent);
                        }
                        if !subject_god {
                            kills_me.push((*agent, *child));
                        }
                    }
                    if *parcel == Some(current) {
                        views_to.push(*agent);
                        views_me.push((*agent, *child));
                    }
                }
            } else {
                for (agent, parcel, child) in &others {
                    if !self.viewer_is_god(*agent) && *parcel != Some(current) {
                        kills_to.push(*agent);
                    } else {
                        views_me.push((*agent, *child));
                    }
                }
            }
        } else if previous_known {
            for (agent, parcel, child) in &others {
                if !subject_god && *parcel == Some(previous) {
                    kills_me.push((*agent, *child));
                } else {
                    views_to.push(*agent);
                }
            }
        } else {
            return;
        }
        for agent in kills_to {
            self.kill_hidden(subject, agent);
        }
        for (agent, _) in kills_me {
            self.kill_hidden(agent, subject);
        }
        for agent in views_to {
            self.send_view_to(subject, agent);
        }
        for (agent, child) in views_me {
            if !child {
                self.send_view_to(agent, subject);
            }
        }
    }

    /// `HasMovedAway(true)` (`ScenePresence.cs` 7586–7605): when the leaver's
    /// parcel hides, every other root on that parcel is killed on the
    /// leaver's viewer. A god leaver returns first (`IsViewerUIGod`), so it
    /// keeps the avatars on its parcels.
    fn kill_same_parcel_on_leaver(&self, leaver: Uuid) {
        let Some(avatar) = self.presences.get(&leaver) else {
            return;
        };
        if !avatar.parcel_hide || self.viewer_is_god(leaver) {
            return;
        }
        let Some(parcel) = avatar.parcel else {
            return;
        };
        let mut roots: Vec<Uuid> = self
            .presences
            .iter()
            .filter_map(|(agent, other)| {
                if *agent == leaver
                    || other.body.is_child()
                    || other.parcel != Some(parcel)
                    || !self.is_open(agent)
                {
                    return None;
                }
                Some(*agent)
            })
            .collect();
        roots.sort_by_key(|agent| {
            self.viewers
                .get(agent)
                .map(|viewer| viewer.local_id)
                .unwrap_or(u32::MAX)
        });
        for root in roots {
            self.kill_hidden(root, leaver);
        }
    }

    /// `CompleteMovement`: the avatar's full update to every other viewer
    /// (`SendInitialAvatarDataToAllAgents`), then a kill when that viewer
    /// cannot see it, then its appearance and its animations to each viewer
    /// who can (`SendAppearanceToAgentNF`, `SendAnimPackToAgentNF`). Its own
    /// viewer gets the full update and the appearance from its circuit, with
    /// the arrival packet, and its animations here (`SendAnimPackToAgent`):
    /// the circuit takes this feed only after it has queued those two.
    fn announce(&self, agent: Uuid) {
        let Some(full) = self.full_of(agent) else {
            return;
        };
        let animations = self.animations_of(agent).unwrap_or_default();
        self.send(
            &agent,
            AvatarPacket::Animations {
                agent,
                animations: animations.clone(),
            },
        );
        let others: Vec<Uuid> = self
            .viewer_order()
            .into_iter()
            .map(|(other, _)| other)
            .filter(|other| *other != agent && self.is_open(other))
            .collect();
        for other in &others {
            self.send(other, AvatarPacket::Full(full.clone()));
            if self.hides_from(agent, *other) {
                self.kill_hidden(agent, *other);
            }
        }
        // `SendInitialAvatarDataToAllAgents` counts every presence it sends
        // the full update to, a hidden one and this avatar's own included
        // (`ScenePresence.cs` 4465–4491). The circuit sends the own one.
        self.count_agent_updates(others.len().saturating_add(1));
        for other in &others {
            if self.hides_from(agent, *other) {
                continue;
            }
            self.send(
                other,
                AvatarPacket::Appearance {
                    agent,
                    look: Arc::clone(&full.look),
                },
            );
            self.send(
                other,
                AvatarPacket::Animations {
                    agent,
                    animations: animations.clone(),
                },
            );
        }
    }

    /// `Animator.GetArrays`: the default first unless it is nil, then the others.
    fn animations_of(&self, agent: Uuid) -> Option<Vec<Anim>> {
        self.presences
            .get(&agent)
            .map(|avatar| avatar.body.animator().animations().arrays())
    }

    /// `ScenePresenceAnimator.SendAnimPack` for every avatar whose animator
    /// owes one: a root's set to every open viewer, its own and children
    /// included (`ForEachScenePresence`), except a viewer outside a parcel
    /// that hides the avatar. A child owes nothing and sends nothing
    /// (`IsChildAgent`).
    fn send_animation_packs(&mut self) {
        let mut due = Vec::new();
        for (agent, avatar) in &mut self.presences {
            if avatar.body.take_animation_pack() && !avatar.body.is_child() {
                due.push((*agent, avatar.body.animator().animations().arrays()));
            }
        }
        if due.is_empty() {
            return;
        }
        let order = self.viewer_order();
        due.sort_by_key(|(agent, _)| {
            order
                .iter()
                .position(|(viewer, _)| viewer == agent)
                .unwrap_or(usize::MAX)
        });
        for (agent, animations) in due {
            for (viewer, _) in &order {
                if self.is_open(viewer) && !self.hides_from(agent, *viewer) {
                    self.send(
                        viewer,
                        AvatarPacket::Animations {
                            agent,
                            animations: animations.clone(),
                        },
                    );
                }
            }
        }
    }

    /// `SendOtherAgentsAvatarFullToMe`: every other root avatar's full update,
    /// then a kill when this viewer cannot see it, then its appearance and
    /// its animations when it can. A root then arms one child pass, which is
    /// `EnableChildAgents` inside `SendInitialData` (`ScenePresence.cs`
    /// 4395–4407), after the handshake reply, the seeds and four more frames.
    /// A border crossing is a separate site.
    fn send_initial_data(&mut self, agent: Uuid) {
        // ScenePresence.cs 4337 logs before the teleport-flag check.
        tracing::info!("SendInitialData for \"{agent}\"");
        // ScenePresence.cs 4338: flags of zero request terrain, one parcel element
        // and the overlay again. A child still gets the overlay.
        let again = self
            .viewers
            .get(&agent)
            .is_some_and(|viewer| viewer.link.teleport_flags == 0);
        if again && self.is_root(&agent) {
            self.send_parcel_at(agent);
        }
        if again && let Some(viewer) = self.viewers.get(&agent) {
            viewer.link.feed.request_land_pass();
        }
        let mut shown = 0_usize;
        for (other, _) in self.viewer_order() {
            if other == agent || !self.is_root(&other) {
                continue;
            }
            let Some(full) = self.full_of(other) else {
                continue;
            };
            let look = Arc::clone(&full.look);
            self.send(&agent, AvatarPacket::Full(full));
            if self.hides_from(other, agent) {
                self.kill_hidden(other, agent);
                continue;
            }
            // `SendAttachmentsToAgentNF` begins with `SendTerseUpdateToAgentNF`,
            // one agent update for an active client even with no attachment
            // (`ScenePresence.cs` 6058–6060, 4209–4218), then `count++`
            // after the hide test (4417–4438).
            if self.is_open(&agent) {
                shown = shown.saturating_add(1);
            }
            shown = shown.saturating_add(1);
            self.send(&agent, AvatarPacket::Appearance { agent: other, look });
            if let Some(animations) = self.animations_of(other) {
                self.send(
                    &agent,
                    AvatarPacket::Animations {
                        agent: other,
                        animations,
                    },
                );
            }
        }
        self.count_agent_updates(shown);
        // Culling on: `CheckGroupsInView` and stamp now (`ScenePresence.cs`
        // 4349–4357). Culling off offers every part and stores now + 15 s
        // (4387–4391). The tick subtract wraps that future stamp, so the
        // delay does not hold (TB155, D113).
        if self.interest.enabled {
            self.cull_initial_objects(agent);
        } else {
            if let (Some(viewer), Some(avatar)) =
                (self.viewers.get(&agent), self.presences.get(&agent))
            {
                let probes = self.interest.viewer_cache && !viewer.cache_empty;
                viewer.link.feed.offer_stored_parts(
                    &PriorityViewer {
                        agent_id: agent,
                        position: Some(avatar.pose.position),
                        sitting_on: None,
                    },
                    probes,
                );
            }
            if let Some(avatar) = self.presences.get_mut(&agent) {
                avatar.interest.last_position = avatar.pose.position;
                avatar.interest.last_draw = avatar.pose.draw_distance;
                avatar.interest.last_ms =
                    scene_now_ms().saturating_add(REPRIORITIZE_INITIAL_DELAY_MS);
                avatar.interest.busy = false;
            }
        }
        schedule_arrival(self, agent, scene_now_ms());
    }

    /// `SendInitialData` when `ObjectsCullingByDistance` is on (`ScenePresence.cs`
    /// 4349–4358): stamp the pose, then `ReprioritizeUpdates`.
    fn cull_initial_objects(&mut self, agent: Uuid) {
        let Some(avatar) = self.presences.get(&agent) else {
            return;
        };
        let position = avatar.pose.position;
        let draw = avatar.pose.draw_distance;
        let Some(viewer) = self.viewers.get(&agent) else {
            return;
        };
        let feed = Arc::clone(&viewer.link.feed);
        let own = viewer.local_id;
        if let Some(avatar) = self.presences.get_mut(&agent) {
            avatar.interest.busy = true;
            avatar.interest.last_position = position;
            avatar.interest.last_draw = draw;
        }
        let looker = PriorityViewer {
            agent_id: agent,
            position: Some(position),
            sitting_on: None,
        };
        feed.publish_pose(position, draw);
        feed.check_groups_in_view(&looker, own, draw);
        if let Some(avatar) = self.presences.get_mut(&agent) {
            avatar.interest.last_ms = scene_now_ms();
            avatar.interest.busy = false;
        }
    }

    /// `HandleRequestMultipleObjects`. `CacheMissType` is not read.
    fn request_objects(&self, agent: Uuid, ids: &[u32]) {
        let (Some(viewer), Some(avatar)) = (self.viewers.get(&agent), self.presences.get(&agent))
        else {
            return;
        };
        viewer.link.feed.request_stored(
            &PriorityViewer {
                agent_id: agent,
                position: Some(avatar.pose.position),
                sitting_on: None,
            },
            ids,
        );
    }

    /// `SendCoarseLocations`: the root avatars in scene order, the same list
    /// to every open viewer, children included (`ForEachScenePresence`). The
    /// position is the frame's, after this tick. C# reads it on a pool
    /// thread a little later and skips a frame while the last send is still
    /// running; this send is done before the next tick.
    fn send_coarse_locations(&mut self) {
        let order = self.viewer_order();
        let roots = order.iter().filter_map(|(agent, _)| {
            let avatar = self.presences.get(agent)?;
            (!avatar.body.is_child()).then_some((*agent, avatar.pose.position))
        });
        let (positions, agents) = coarse::gather(roots, REGION_SIZE);
        for (agent, _) in &order {
            let Some(viewer) = self.viewers.get_mut(agent) else {
                continue;
            };
            if !viewer.link.circuit_open.load(Ordering::Acquire) {
                continue;
            }
            if let Some(packet) = viewer.coarse.packet(*agent, &positions, &agents) {
                viewer
                    .link
                    .feed
                    .send_avatar_packet(AvatarPacket::Coarse(packet));
            }
        }
    }

    /// `WindModule.WindUpdate` on the frame's OnFrame: the rate gate, the
    /// prune, the generation and the wind packet. `SendWindData` runs per
    /// client here through each viewer's feed; C# runs it on a pool thread
    /// through `FireAndForget`, and D6 keeps this inline. The per-handle
    /// packet cache is the module's own (`lastWindVersion` / `lastWindPackets`
    /// for one region), and the send happens on every update that ran.
    fn send_wind(&mut self) {
        let Some(packet) = self.wind.wind_update() else {
            return;
        };
        for viewer in self.viewers.values_mut() {
            if !viewer.link.circuit_open.load(Ordering::Acquire) {
                continue;
            }
            viewer.link.feed.push_wind(crate::wind::WindPacket {
                kind: packet.kind,
                data: packet.data.clone(),
            });
        }
    }

    /// `RequestObjectPropertiesFamily` queues the root, whichever part was asked.
    fn enqueue_family(&self, agent: Uuid, object_id: Uuid, request_flags: u32) {
        let Some(viewer) = self.viewers.get(&agent) else {
            return;
        };
        let Some(root) = self.objects.root_of_uuid(object_id) else {
            return;
        };
        viewer.link.feed.enqueue_family(root, request_flags);
    }

    /// `SelectPrim` sends the property reply. A non-owner select also sends a
    /// full update before the properties (`Scene.PacketHandlers.cs` 210–211).
    /// That full update is Q68 (P2.8a). A foreign owner gets that update.
    /// The next `ParcelProperties` recounts the selection.
    fn enqueue_selected(&self, agent: &Uuid, local_ids: &[u32]) {
        for &local_id in local_ids {
            if !self.objects.contains(local_id) {
                continue;
            }
            let foreign = self
                .objects
                .describe(local_id)
                .is_some_and(|facts| facts.owner_id != *agent);
            if self.may_select(*agent, local_id) {
                self.objects.set_selected(local_id, true);
            }
            let priority = if foreign {
                self.offer_priority(*agent, local_id)
            } else {
                None
            };
            let Some(viewer) = self.viewers.get(agent) else {
                return;
            };
            // Queue the full update before properties. A drain between the two
            // calls would otherwise emit ObjectProperties first (`SelectPrim`
            // sends `SendFullUpdate` and then `SendPropertiesToClient`).
            if let Some(priority) = priority {
                viewer.link.feed.offer_full(priority, local_id);
            }
            viewer.link.feed.enqueue_object(local_id);
        }
    }

    /// `DeselectPrim`. A nonzero angular velocity would schedule prim terse.
    /// That update is a later row, so this only clears the selection.
    fn deselect_prims(&self, local_ids: &[u32]) {
        for &local_id in local_ids {
            self.objects.set_selected(local_id, false);
        }
    }

    /// `PrimName` after `Util.CleanString`. The next properties reply shows it.
    fn rename_parts(&self, agent: Uuid, edits: &[(u32, String)]) {
        for (local_id, name) in edits {
            if self.allows_edit(agent, *local_id) {
                self.objects
                    .set_text(*local_id, Some(clean_string(name)), None);
            }
        }
    }

    /// `PrimDescription` after `Util.CleanString`.
    fn describe_parts(&self, agent: Uuid, edits: &[(u32, String)]) {
        for (local_id, text) in edits {
            if self.allows_edit(agent, *local_id) {
                self.objects
                    .set_text(*local_id, None, Some(clean_string(text)));
            }
        }
    }

    /// `BuySellModule.ObjectSaleInfo` (`BuySellModule.cs` 79–105), per block
    /// in packet order. A missing part returns without a word, and so does a
    /// part whose group is gone; `HandleObjectSaleInfo` invokes the module
    /// once per block, so one block's refusal never stops the next. A caller
    /// `CanSellObject` refuses gets the alert and nothing else changes. An
    /// admitted block writes the sale type and price on the group root — the
    /// pin re-reads `RootPart` before the write, so a child's address lands
    /// on the root — marks `HasGroupChanged`, and sends the root's properties
    /// back to the client that asked. No full update is scheduled, as at the
    /// pin.
    fn set_sale_info(&self, agent: Uuid, blocks: &[(u32, u8, i32)]) {
        for &(local_id, sale_type, sale_price) in blocks {
            // `m_scene.GetSceneObjectPart(localID)`, then the group's null and
            // deleted guards: a part the scene does not hold returns.
            if self.objects.view(local_id).is_none() {
                continue;
            }
            let Some(root) = self.objects.root_local(local_id) else {
                continue;
            };
            if !self.allows_sell(agent, local_id, sale_type) {
                self.send(&agent, AvatarPacket::AgentAlert(SELL_DENIED.to_owned()));
                continue;
            }
            if self.objects.set_sale(root, sale_type, sale_price) {
                // `sog.HasGroupChanged = true` stamped inside `set_sale`, then
                // `part.SendPropertiesToClient(client)` on the root.
                self.offer_properties(agent, root);
            }
        }
    }

    /// `AddNewPrim` when `CanRezObject` allows it. A parcel denial and a rez
    /// past `region.objects` both send the alert. The cap is also reported.
    /// The scale is clamped before the block is built.
    fn add_prim(&self, agent: Uuid, request: &RezRequest) {
        let position = self.rez_location(
            request.ray_start,
            request.ray_end,
            request.ray_target,
            request.ray_end_is_intersection,
            rez::OBJECT_ADD_SCALE,
        );
        if !self.can_rez_at(agent, position) {
            self.send(&agent, AvatarPacket::Alert(rez::DENIED_REZ.to_owned()));
            return;
        }
        if !self.objects.room_for(1, "rez") {
            self.send(&agent, AvatarPacket::Alert(rez::DENIED_REZ.to_owned()));
            return;
        }
        let local_id = self.local_ids.allocate();
        let mut built = rez::build(request, agent, local_id, position);
        // AddNewSceneObject clamps every part when ClampPrimSize is set,
        // including a tree after AdaptTree. ApplyPhysics skips actor
        // ClampScale for the phantom flag this path sets.
        let requested = built.part.shape.scale;
        self.objects.clamp_new_part(&mut built.part);
        if built.part.shape.scale != requested {
            let linkset = LinksetPermissions::from_parts(&built.part, &[]);
            built.update =
                StoredPrimUpdate::from_rez(&built.part, &linkset, local_id, built.selected);
        }
        let id = built.part.uuid;
        let placed = built.position;
        self.objects
            .insert_runtime(built.part, built.update, FULL_UPDATE, built.selected);
        self.offer_new_prim(id, local_id, placed);
    }

    /// `GetNewRezLocation` without the physics ray. The scene's parts are
    /// traced only on the branch that reads them: a target the scene does
    /// not hold, on a ray that is not an intersection and has a length.
    fn rez_location(
        &self,
        ray_start: [f32; 3],
        ray_end: [f32; 3],
        ray_target: Uuid,
        ray_end_is_intersection: u8,
        scale: [f32; 3],
    ) -> [f32; 3] {
        let target_set = !ray_target.is_nil();
        let known = if target_set {
            self.objects.trace_of(ray_target)
        } else {
            None
        };
        let delta = [
            ray_end[0] - ray_start[0],
            ray_end[1] - ray_start[1],
            ray_end[2] - ray_start[2],
        ];
        let dist_sq = delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2];
        let traces =
            if target_set && known.is_none() && ray_end_is_intersection != 1 && dist_sq != 0.0 {
                self.objects.trace_parts()
            } else {
                Vec::new()
            };
        rez::rez_position(rez::Placement {
            ray_start,
            ray_end,
            ray_end_is_intersection,
            target_set,
            known: known.as_ref(),
            scene: &traces,
            water_height: self.water_height,
            scale,
        })
    }

    /// `Scene.RezObject` with `fromTaskID` zero (`Scene.Inventory.cs`
    /// 3278–3285): `InventoryAccessModule.RezObject` once the region's rez
    /// worker has the item and its asset. The rez group is zeroed unless the
    /// agent is a member, as `HandlerRezObject` does (`LLClientView.cs`
    /// 9200–9202). `CanRezObject` is the parcel check `AddNewPrim` uses, with
    /// the `region.objects` bound folded in as a refusal. The answer is
    /// whether `DoPostRezWhenFromItem` deletes the item.
    ///
    /// The scene holds a post-startup object as one part, so a planned group
    /// of more than one part — a linked object — is not added: nothing is
    /// rezzed, the item stays, and the log says so. Scripts in the rezzed
    /// task inventory do not start (Phase 4), and the refused no-copy item's
    /// `SendBulkUpdateInventory` is still logged: Q625's give path built the
    /// element and the queue sink for a *copy* it just stored
    /// (`inventory_transfer::bulk_update_element`), and wiring a rez refusal to
    /// that same element is a later row.
    fn rez_inventory(&self, agent: Uuid, mut rez: inventory_rez::RezFromInventory) -> bool {
        if !rez.group.is_nil() && !self.login_groups(agent).contains_key(&rez.group) {
            rez.group = Uuid::nil();
        }
        let mut place = FrameRez {
            scene: self,
            agent,
            ray_start: rez.ray_start,
            ray_end: rez.ray_end,
            ray_target: rez.ray_target,
            ray_end_is_intersection: u8::from(rez.ray_end_is_intersection),
        };
        let plan = inventory_rez::plan_rez(&rez, &mut place);
        if let Some(text) = plan.agent_alert {
            self.send(&agent, AvatarPacket::AgentAlert(text));
        }
        if let Some(text) = plan.alert {
            self.send(&agent, AvatarPacket::Alert(text));
        }
        if plan.bulk_update {
            log::warn!(
                "ferroan-scene: rez of no-copy item {} was refused; the bulk inventory update is not sent yet",
                rez.item.id
            );
        }
        if let Some(linked) = plan
            .groups
            .iter()
            .find(|rezzed| rezzed.group.parts.len() != 1)
        {
            log::warn!(
                "ferroan-scene: item {} holds a linked object of {} parts; the scene cannot add a linkset after startup yet, so nothing was rezzed",
                rez.item.id,
                linked.group.parts.len()
            );
            return false;
        }
        for rezzed in plan.groups {
            let inventory_rez::RezzedGroup {
                group, selected, ..
            } = rezzed;
            let Some(mut part) = group.parts.into_iter().next() else {
                continue;
            };
            let local_id = self.local_ids.allocate();
            part.local_id = local_id;
            part.parent_id = 0;
            // `AddSceneObject` clamps every part when ClampPrimSize is set.
            self.objects.clamp_new_part(&mut part);
            let linkset = LinksetPermissions::from_parts(&part, &[]);
            let update = StoredPrimUpdate::from_rez(&part, &linkset, local_id, selected);
            let flags = crate::stored_scene::rezzed_update_flags(&part);
            let id = part.uuid;
            let position = part.group_position;
            self.objects.insert_runtime(part, update, flags, selected);
            self.offer_new_prim(id, local_id, position);
        }
        plan.consume
    }

    fn offer_new_prim(&self, id: Uuid, local_id: u32, position: [f32; 3]) {
        self.rez_follow
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push((local_id, Instant::now() + frame_wait()));
        self.offer_prim_full(id, local_id, position);
    }

    /// One full update of a rezzed prim for every open viewer.
    fn offer_prim_full(&self, id: Uuid, local_id: u32, position: [f32; 3]) {
        for (viewer_agent, _) in self.viewer_order() {
            if !self.is_open(&viewer_agent) {
                continue;
            }
            let feed = {
                let Some(viewer) = self.viewers.get(&viewer_agent) else {
                    continue;
                };
                Arc::clone(&viewer.link.feed)
            };
            let looker = PriorityViewer {
                agent_id: viewer_agent,
                position: self
                    .presences
                    .get(&viewer_agent)
                    .map(|avatar| avatar.pose.position),
                sitting_on: None,
            };
            let entity = PriorityEntity::Prim {
                id,
                linkset: id,
                position,
                attachment: false,
                physical: false,
            };
            feed.offer_full(best_avatar_responsiveness(&looker, &entity), local_id);
        }
    }

    /// `ScheduleFullUpdate` once for the scene. A viewer that has not taken
    /// the first block gets the flags merged into it. A viewer that already
    /// took it gets a second block on the next pass.
    fn schedule_rez_follow_ups(&self, force: bool) {
        #[cfg(test)]
        if self.rez_follow_hold && !force {
            return;
        }
        let now = Instant::now();
        let due: Vec<u32> = {
            let mut pending = self
                .rez_follow
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let mut due = Vec::new();
            pending.retain(|(local_id, at)| {
                if force || *at <= now {
                    due.push(*local_id);
                    false
                } else {
                    true
                }
            });
            due
        };
        for local_id in due {
            let Some((part, root)) = self.objects.parts_of(local_id) else {
                continue;
            };
            self.offer_prim_full(part.uuid, local_id, root.group_position);
        }
    }

    fn can_rez_at(&self, agent: Uuid, position: [f32; 3]) -> bool {
        let groups = self.login_groups(agent);
        let actor = ActionPermissions {
            agent,
            is_god: false,
            mode: PermissionMode::Enforce,
            membership: None,
            presence: self.presence_state(agent),
            administrator: self.is_administrator(agent),
            bypass_value: true,
            service_group_powers: &|group| groups.get(&group).copied(),
            friend_grant: &no_friend_grant,
        };
        let Some(parcels) = &self.parcels else {
            return false;
        };
        actor.can_rez(parcels.at_metres(position[0], position[1]))
    }

    fn allows_edit(&self, agent: Uuid, local_id: u32) -> bool {
        let groups = self.login_groups(agent);
        let presence = self.presence_state(agent);
        let administrator = self.is_administrator(agent);
        self.with_target(local_id, |target| {
            let membership = groups
                .get(&target.root.group_id)
                .map(|powers| (target.root.group_id, *powers));
            let actor = ActionPermissions {
                agent,
                is_god: false,
                mode: PermissionMode::Enforce,
                membership,
                presence,
                administrator,
                bypass_value: true,
                service_group_powers: &|group| groups.get(&group).copied(),
                friend_grant: &no_friend_grant,
            };
            actor.allows(ObjectAction::Edit, Some(target))
        })
        .unwrap_or(false)
    }

    fn allows_move(&self, agent: Uuid, local_id: u32) -> bool {
        let groups = self.login_groups(agent);
        let presence = self.presence_state(agent);
        let administrator = self.is_administrator(agent);
        self.with_target(local_id, |target| {
            let membership = groups
                .get(&target.root.group_id)
                .map(|powers| (target.root.group_id, *powers));
            let actor = ActionPermissions {
                agent,
                is_god: false,
                mode: PermissionMode::Enforce,
                membership,
                presence,
                administrator,
                bypass_value: true,
                service_group_powers: &|group| groups.get(&group).copied(),
                friend_grant: &no_friend_grant,
            };
            actor.allows(ObjectAction::Move, Some(target))
        })
        .unwrap_or(false)
    }

    /// `CanSellObject` (`Scene.Permissions.cs` 365–381 over
    /// `PermissionsModule.cs` 1924–1963): the attachment refusal, then god,
    /// then the group's effective owner masks — Transfer always, Copy only
    /// for a copy sale — then the owner, and only a deeded group's members
    /// reach the `ObjectSetForSale` power. God mode is not granted in
    /// production, so `is_god` stays false as every other live-client gate
    /// passes it (`ViewerLink.rights`); the pin's god branch stays with the
    /// GodController row.
    fn allows_sell(&self, agent: Uuid, local_id: u32, sale_type: u8) -> bool {
        let groups = self.login_groups(agent);
        let presence = self.presence_state(agent);
        let administrator = self.is_administrator(agent);
        self.with_target(local_id, |target| {
            let membership = groups
                .get(&target.root.group_id)
                .map(|powers| (target.root.group_id, *powers));
            let actor = ActionPermissions {
                agent,
                is_god: false,
                mode: PermissionMode::Enforce,
                membership,
                presence,
                administrator,
                bypass_value: true,
                service_group_powers: &|group| groups.get(&group).copied(),
                friend_grant: &no_friend_grant,
            };
            actor.allows(ObjectAction::Sell(sale_type), Some(target))
        })
        .unwrap_or(false)
    }

    /// `HandleMultipleObjUpdate`. A missing part is a ghost: that viewer alone
    /// is told to kill it, including when the block's data is empty. Empty
    /// data for a part this region has is skipped. A short block and an
    /// unknown type are ignored.
    fn change_objects(&mut self, agent: Uuid, edits: &[PrimEdit]) {
        for edit in edits {
            if !self.objects.contains(edit.local_id) {
                self.kill_ghost(agent, edit.local_id);
                continue;
            }
            if edit.data.is_empty() {
                continue;
            }
            let Some(change) = object_change::decode(edit.kind, &edit.data) else {
                continue;
            };
            let decision = object_change::EditDecision {
                can_edit: self.allows_edit(agent, edit.local_id),
                can_move: self.allows_move(agent, edit.local_id),
                can_entry: self.can_object_entry(edit.local_id, change.position),
            };
            let applied = self.objects.apply_change(edit.local_id, change, decision);
            if let Some(target) = applied.cross
                && let Some(facts) = self.objects.describe(edit.local_id)
            {
                self.start_crossing(facts.root_local_id, target);
            }
            // A crossing group's updates are dropped by each viewer pass while
            // it is in transit (`LLClientView.cs` 5070).
            self.offer_edit(&applied.offers);
        }
    }

    /// The `AbsolutePosition` setter's crossing (`SceneObjectGroup.cs`
    /// 931–957 at Pin10), then `CrossAsyncCore`'s riderless path up to the
    /// send (1186–1328). A group already in transit ignores a second one. A
    /// `DIE_AT_EDGE` root is deleted with a kill instead (1192–1204). The
    /// snapshot rides one [`crate::crossing::CrossJob`] to the region's
    /// crossing worker. A full transit set refuses the crossing before the
    /// group is marked, so the terse update offered with the edit snaps the
    /// viewer back. A closed channel keeps the group, as no destination does.
    fn start_crossing(&mut self, root: u32, target: [f32; 3]) {
        if self.crossings.contains_key(&root) || self.objects.in_transit(root) {
            return;
        }
        if self.crossings.len() >= crate::crossing::CROSS_JOBS {
            refuse(
                REGION_CROSS_JOBS,
                Kind::Hard,
                crate::crossing::CROSS_JOBS as u64,
                (self.crossings.len() as u64).saturating_add(1),
                "object crossing",
            );
            // The group stays as if the neighbour had refused it: back
            // inside the border, stopped, and sent again.
            self.keep_after_crossing(root, &[]);
            return;
        }
        let Some(start) = self.objects.begin_crossing(root) else {
            return;
        };
        if start.die_at_edge {
            if self.objects.delete_at_edge(root, start.root_id, &start.ids) {
                // The edge delete is `DeleteSceneObject`, and the wind volumes
                // of the group end with it.
                self.wind.on_object_being_removed_from_scene(start.root_id);
                self.kill_object_everywhere(root);
                self.flush_storage_deletes();
            }
            return;
        }
        let job = crate::crossing::CrossJob {
            root,
            root_id: start.root_id,
            target,
            group: start.group,
            modified: start.modified,
        };
        match self.cross_tx.try_send(job) {
            Ok(()) => {
                self.crossings.insert(root, (start.root_id, start.ids));
            }
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                // The transit bound above keeps the channel from filling.
                // Should it, the group stays, as for a refused crossing.
                refuse(
                    REGION_CROSS_JOBS,
                    Kind::Hard,
                    crate::crossing::CROSS_JOBS as u64,
                    (crate::crossing::CROSS_JOBS as u64).saturating_add(1),
                    "object crossing",
                );
                self.keep_after_crossing(root, &start.ids);
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                tracing::error!(
                    "ferroan-scene: no crossing worker holds the queue; the object stays in the region"
                );
                self.keep_after_crossing(root, &start.ids);
            }
        }
    }

    /// `CrossPrimGroupIntoNewRegion`'s delete after `CreateObject` succeeded
    /// (`EntityTransferModule.cs` 2978–2988 at Pin9), or `CrossAsyncCompleted`
    /// for a group that stays. A root the frame did not send is ignored.
    fn finish_crossing(&mut self, root: u32, crossed: bool) {
        let Some((root_id, ids)) = self.crossings.remove(&root) else {
            return;
        };
        if !crossed {
            self.keep_after_crossing(root, &ids);
            return;
        }
        // `DeleteSceneObject(grp, silent: true, removeScripts: true)`: no
        // kill. The group stays in transit until every queued update for it
        // is gone, as C#'s `inTransit` stays set on the deleted group. The
        // delete fired the removal event, so the wind volumes of the group
        // that crossed end with it.
        if self.objects.end_crossing_left(root, root_id) {
            self.wind.on_object_being_removed_from_scene(root_id);
            self.flush_storage_deletes();
        }
        for (viewer_agent, _) in self.viewer_order() {
            if let Some(viewer) = self.viewers.get(&viewer_agent) {
                viewer.link.feed.drop_queued(&ids);
            }
        }
        self.objects.clear_transit(&ids);
    }

    /// `CrossAsyncCompleted`: back inside the border, stopped, out of
    /// transit, and `ScheduleGroupForUpdate(FullUpdatewithAnimMatOvr)`.
    fn keep_after_crossing(&self, root: u32, ids: &[u32]) {
        for id in self.objects.end_crossing_kept(root, ids) {
            self.offer_appearance(id, true);
        }
    }

    /// `CanEditObject`, then the part update. A missing part is left alone.
    /// Click action does not schedule a full update. Material sends physics
    /// properties to the editing client. An extra-params edit uses
    /// `ScheduleFullAnimUpdate`. A child shape edit restarts the root rez clock.
    fn apply_appearances(&self, agent: Uuid, edits: &[crate::AppearanceEdit]) {
        for edit in edits {
            let local_id = match edit {
                crate::AppearanceEdit::Texture { local_id, .. }
                | crate::AppearanceEdit::Shape { local_id, .. }
                | crate::AppearanceEdit::Extra { local_id, .. }
                | crate::AppearanceEdit::Click { local_id, .. }
                | crate::AppearanceEdit::Material { local_id, .. } => *local_id,
            };
            if !self.allows_edit(agent, local_id) {
                continue;
            }
            let effect = self.objects.apply_appearance(local_id, edit);
            if effect.full {
                self.offer_appearance(local_id, effect.anim);
            }
            if effect.physics {
                self.offer_physics(agent, local_id);
            }
        }
    }

    /// `CanEditObject`, then the flag or extra-physics update. A missing part
    /// is left alone. Each part whose flags change gets a full update. A valid
    /// extra-physics block queues physics properties for the editing client.
    /// Physics actors and the complexity alert are not run (D147).
    fn apply_flag_packet(&self, agent: Uuid, edit: &crate::PrimFlagEdit) {
        let local_id = edit.local_id();
        if local_id == 0 || !self.allows_edit(agent, local_id) {
            return;
        }
        let effect = self.objects.apply_flag_edit(edit);
        self.offer_flag_effect(&effect);
        if effect.physics {
            self.offer_physics(agent, local_id);
        }
        self.flush_storage_deletes();
    }

    /// `HandleObjectPermissionsUpdate` on each block. God is the administrator
    /// rule. Every block offers the root full update and queues object
    /// properties for the requester, including a refused or unchanged edit.
    fn apply_permission_packet(&self, agent: Uuid, edits: &[crate::PrimFlagEdit]) {
        for edit in edits {
            let crate::PrimFlagEdit::Permissions {
                local_id,
                field,
                set,
                mask,
                ..
            } = *edit
            else {
                continue;
            };
            if local_id == 0 || !self.objects.contains(local_id) {
                continue;
            }
            let god = self.is_administrator(agent);
            let can_change = god || self.allows_permission_change(agent, local_id);
            let effect = self
                .objects
                .apply_flag_edit(&crate::PrimFlagEdit::Permissions {
                    local_id,
                    field,
                    set,
                    mask,
                    god,
                    can_change,
                });
            self.offer_flag_effect(&effect);
            if effect.properties && effect.root != 0 {
                self.offer_properties(agent, effect.root);
            }
        }
    }

    /// `HandleObjectLink` → `Scene.Inventory.LinkObjects`. The entry gates run
    /// here: the parent part, `CanLinkObject` on its group root, the owners
    /// collected from every listed child part before any permission check, and
    /// `CanLinkObject` per child. The plan merges the groups and the commit
    /// moves every part into the runtime linkset; no kill leaves the group —
    /// C# sends none on link — and the linking client gets the root's
    /// properties, the deeded refusal included. The physics-cancel alert stays
    /// on the physics row (D147).
    fn link_objects(&self, agent: Uuid, parent: u32, children: &[u32]) {
        if self.objects.view(parent).is_none() {
            return;
        }
        let Some(parent_root) = self.objects.root_local(parent) else {
            return;
        };
        if !self.allows_by_id(agent, parent, ObjectAction::Link) {
            return;
        }
        // The owners and the admitted children, in packet order. C# collects
        // the owner of every listed part before any permission check.
        let mut owners: Vec<Uuid> = Vec::new();
        let mut allowed = 0usize;
        let mut groups: Vec<Vec<ObjectPart>> = Vec::new();
        for &child in children {
            let Some(view) = self.objects.view(child) else {
                continue;
            };
            let child_owner = view.part.owner_id;
            if !owners.contains(&child_owner) {
                owners.push(child_owner);
            }
            if !self.allows_by_id(agent, child, ObjectAction::Link) {
                continue;
            }
            allowed += 1;
            // The child's group, resolved once per root. C# collects per part
            // and would merge a group twice; the plan dedupes
            // (docs/found/Q71.md).
            let Some(child_root) = self.objects.root_local(child) else {
                continue;
            };
            if !groups.iter().any(|group| group[0].local_id == child_root)
                && let Some(parts) = self.live_group_parts(child_root)
            {
                groups.push(parts);
            }
        }
        // Must be all one owner.
        if owners.len() > 1 {
            return;
        }
        // No permitted child part at all.
        if allowed == 0 {
            return;
        }
        let Some(parent_parts) = self.live_group_parts(parent_root) else {
            return;
        };
        let clients = !self.viewers.is_empty();
        let plan = link::plan_link(
            parent_parts,
            groups,
            self.objects.linkset_capacity(),
            clients,
        );
        // The merged group keeps the parent's inventory metadata; a refused
        // child keeps the group object it came in with.
        let meta = self.objects.group_meta(parent_root);
        self.commit_parts(&plan.group.parts, &plan.group.schedules, meta);
        for refused in &plan.refused {
            let Some(refused_root) = refused.parts.first() else {
                continue;
            };
            let refused_meta = self.objects.group_meta(refused_root.local_id);
            self.commit_parts(&refused.parts, &refused.schedules, refused_meta);
        }
        self.offer_scheduled(&plan.group.parts, &plan.group.schedules);
        for refused in &plan.refused {
            self.offer_scheduled(&refused.parts, &refused.schedules);
        }
        // `root.SendPropertiesToClient` to the linking client.
        self.offer_properties(agent, parent_root);
    }

    /// `HandleObjectDelink` → `Scene.Inventory.DelinkObjects`.
    /// `CanDelinkObject` per requested part; the ids dedupe here, which the
    /// C# `break` quirk would otherwise turn into a whole-loop abort
    /// (docs/found/Q71.md). No kill and no properties leave the operation —
    /// C# sends neither — and the physics actor work and the LINK events stay
    /// on their rows (D147, scripts).
    fn delink_objects(&self, agent: Uuid, local_ids: &[u32]) {
        let mut inputs: Vec<link::DelinkInput> = Vec::new();
        let mut seen: HashSet<u32> = HashSet::new();
        // The id list is the packet's blocks — every id costs wire bytes, so
        // the list is packet-bounded, and the pin carries no list bound of
        // its own. Each distinct group root resolves once and shares its
        // parts across the ids that named it, so one packet naming a whole
        // linkset clones the group once and pays O(1) per id (Q71).
        let mut groups: HashMap<u32, Rc<[ObjectPart]>> = HashMap::new();
        for &local_id in local_ids {
            if seen.contains(&local_id) {
                continue;
            }
            let Some(view) = self.objects.view(local_id) else {
                continue;
            };
            if !self.allows_by_id(agent, local_id, ObjectAction::Delink) {
                continue;
            }
            let Some(root) = self.objects.root_local(local_id) else {
                continue;
            };
            let group = match groups.get(&root) {
                Some(group) => Rc::clone(group),
                None => {
                    let Some(parts) = self.live_group_parts(root) else {
                        continue;
                    };
                    let group: Rc<[ObjectPart]> = Rc::from(parts);
                    groups.insert(root, Rc::clone(&group));
                    group
                }
            };
            seen.insert(local_id);
            inputs.push(link::DelinkInput {
                part: view.part.as_ref().clone(),
                group,
            });
        }
        let clients = !self.viewers.is_empty();
        let plans = link::plan_delink(&inputs, self.objects.linkset_capacity(), clients);
        for plan in &plans {
            // A remainder keeps the original group's inventory metadata; the
            // new groups a delink made start without any.
            let meta = if plan.carries_meta {
                self.objects.group_meta(plan.parts[0].local_id)
            } else {
                (Uuid::nil(), None)
            };
            self.commit_parts(&plan.parts, &plan.schedules, meta);
        }
        for plan in &plans {
            self.offer_scheduled(&plan.parts, &plan.schedules);
        }
    }

    /// `HandleObjectDuplicate` → `Scene.DuplicateObject` →
    /// `SceneGraph.DuplicateObject`. The packet's group folds through the
    /// membership cache here, as `IsGroupMember` does in the client. Each
    /// block runs `CanDuplicateObject` — Copy, Transfer when the agent is not
    /// the owner, and `CanRezObject` at the source group's position — then the
    /// copy commits beside the unchanged source and persists, as
    /// `Copy(true)` attaches it to the backup. The group selection reaches
    /// only the physics actors and the keyframe, both deferred (D147), but
    /// `IsSelected` also holds a group back from the viewer cache, so the copy
    /// takes the selection here. The region's object bound has no C#
    /// counterpart: a refused duplicate copies nothing and reports through the
    /// diagnostics, counting the copy's whole prim list against the bound
    /// (docs/found/Q71.md). The count reads from the group's id list before
    /// the clone, and one clone per root serves every id that names it, so a
    /// refused or repeated id allocates nothing beyond the first resolution.
    fn duplicate_objects(
        &self,
        agent: Uuid,
        group_id: Uuid,
        offset: [f32; 3],
        flags: u32,
        local_ids: &[u32],
    ) {
        let membership = self.login_groups(agent);
        let rez_group = if membership.contains_key(&group_id) {
            group_id
        } else {
            Uuid::nil()
        };
        let create_selected = flags & rez::CREATE_SELECTED != 0;
        let clients = !self.viewers.is_empty();
        let propagate = self.objects.propagate_permissions();
        // The bound reads once for the packet: between the per-id checks
        // only this packet's own commits move the kept count, so the budget
        // spends as the copies commit (Q71).
        let mut budget = self.objects.room_budget();
        // One clone per root per packet, shared across the ids that name it,
        // as the delink entry does: an admitted copy reads the source and
        // never owns it, and a refused id pays the count only (Q71).
        let mut sources: HashMap<u32, Rc<[ObjectPart]>> = HashMap::new();
        for &local_id in local_ids {
            let Some(facts) = self.objects.describe(local_id) else {
                continue;
            };
            // CanDuplicateObject reads the parcel at the source group's
            // position; a missing parcel refuses, as `CanRezObject` does.
            let Some((_, root)) = self.objects.parts_of(local_id) else {
                continue;
            };
            let position = root.group_position;
            let parcel = self
                .parcels
                .as_ref()
                .and_then(|parcels| parcels.at_metres(position[0], position[1]));
            if !self.allows_duplicate(agent, local_id, parcel) {
                continue;
            }
            let root_id = facts.root_local_id;
            // The copy adds one prim per source part, so the bound counts
            // the whole group: a duplicate that would pass it is refused
            // before any local id is drawn and before the group is cloned
            // (D42, docs/LIMITS.md). The count comes from the id list —
            // the resolution `live_group_parts` walks, without the clone —
            // so a refused duplicate allocates nothing; a group whose member
            // no longer views still resolves to no copy after the spend,
            // and nothing copies either way. The commit runs per listed id,
            // so a packet naming several groups checks the updated count
            // for each: the budget answers from the one read, spending it
            // per admitted copy.
            let Some(ids) = self.objects.group_local_ids(root_id) else {
                continue;
            };
            if !budget.take(ids.len() as u64, "duplicate") {
                continue;
            }
            let source = match sources.get(&root_id) {
                Some(source) => Rc::clone(source),
                None => {
                    let Some(parts) = self.live_group_parts(root_id) else {
                        continue;
                    };
                    let source: Rc<[ObjectPart]> = Rc::from(parts);
                    sources.insert(root_id, Rc::clone(&source));
                    source
                }
            };
            let plan = link::plan_duplicate(
                &source,
                offset,
                agent,
                rez_group,
                create_selected,
                propagate,
                false,
                &mut || Uuid::new_v4(),
                &mut || self.local_ids.allocate(),
                clients,
            );
            // The copy persists and inherits the source group's inventory
            // metadata, as the memberwise clone leaves it (Q71).
            let meta = self.objects.group_meta(facts.root_local_id);
            self.commit_duplicate(&plan, meta);
            if plan.selected {
                // `copy.IsSelected = createSelected`: the group flag the
                // viewer cache reads. ferroan keeps selection per part, and
                // `group_selected` reads the root.
                self.objects.set_selected(plan.parts[0].local_id, true);
            }
            self.offer_scheduled(&plan.parts, &plan.schedules);
        }
    }

    /// `CanLinkObject` and `CanDelinkObject`: the by-id actions take their
    /// privileges from the administrator rule and the group services, and
    /// check the modify mask on the addressed part's group.
    fn allows_by_id(&self, agent: Uuid, local_id: u32, action: ObjectAction<'_>) -> bool {
        let groups = self.login_groups(agent);
        let actor = ActionPermissions {
            agent,
            is_god: false,
            mode: PermissionMode::Enforce,
            membership: None,
            presence: self.presence_state(agent),
            administrator: self.is_administrator(agent),
            bypass_value: true,
            service_group_powers: &|group| groups.get(&group).copied(),
            friend_grant: &no_friend_grant,
        };
        self.with_target(local_id, |target| actor.allows(action, Some(target)))
            .unwrap_or(false)
    }

    /// `CanDuplicateObject`: Copy, Transfer when the agent is not the owner,
    /// and `CanRezObject` at the parcel the caller resolved.
    fn allows_duplicate(
        &self,
        agent: Uuid,
        local_id: u32,
        parcel: Option<&crate::parcels::Parcel>,
    ) -> bool {
        let groups = self.login_groups(agent);
        let actor = ActionPermissions {
            agent,
            is_god: false,
            mode: PermissionMode::Enforce,
            membership: None,
            presence: self.presence_state(agent),
            administrator: self.is_administrator(agent),
            bypass_value: true,
            service_group_powers: &|group| groups.get(&group).copied(),
            friend_grant: &no_friend_grant,
        };
        self.with_target(local_id, |target| {
            actor.allows(ObjectAction::Duplicate(parcel), Some(target))
        })
        .unwrap_or(false)
    }

    /// The live parts of one group, root first, with the text overlays baked
    /// in: what `GetSceneObjectPart(id).ParentGroup.Parts` reads.
    fn live_group_parts(&self, root: u32) -> Option<Vec<ObjectPart>> {
        let ids = self.objects.group_local_ids(root)?;
        let mut parts = Vec::with_capacity(ids.len());
        for id in ids {
            let view = self.objects.view(id)?;
            parts.push(self.objects.with_edits(view.part).as_ref().clone());
        }
        if parts.first().map(|part| part.local_id) != Some(root) {
            return None;
        }
        Some(parts)
    }

    /// Commit one planned group: the parts become the runtime structure with
    /// their live blocks revised onto the planned state, the wire CRC carrying
    /// the scheduled steps and the dispatcher word the schedules left.
    fn commit_parts(
        &self,
        parts: &[ObjectPart],
        schedules: &[link::PartPlan],
        meta: (Uuid, Option<String>),
    ) {
        if parts.is_empty() {
            return;
        }
        let root = parts[0].local_id;
        let linkset = LinksetPermissions::from_parts(&parts[0], &parts[1..]);
        let members: Vec<LinkMember> = parts
            .iter()
            .zip(schedules)
            .filter_map(|(part, scheduled)| self.link_member(part, scheduled, &linkset, root))
            .collect();
        if members.len() < 2 {
            let Some(member) = members.into_iter().next() else {
                return;
            };
            self.objects.commit_solo(member, meta);
            return;
        }
        self.objects.commit_link(members, meta);
    }

    /// Commit one duplicate copy (Q71). Every part is new, so its block is
    /// built fresh — the raw-tick CRC `CopyRootPart` seeds, revised by the
    /// steps the copy's schedules took — and installs as a solo or a linkset.
    /// A part whose block could not be built keeps the error shape every other
    /// build path reports.
    fn commit_duplicate(&self, plan: &link::DuplicatePlan, meta: (Uuid, Option<String>)) {
        if plan.parts.is_empty() {
            return;
        }
        let root = plan.parts[0].local_id;
        let linkset = LinksetPermissions::from_parts(&plan.parts[0], &plan.parts[1..]);
        let members: Vec<LinkMember> = plan
            .parts
            .iter()
            .zip(&plan.schedules)
            .map(|(part, scheduled)| {
                let update = StoredPrimUpdate::from_rez(part, &linkset, part.local_id, false)
                    .and_then(|built| built.revise_steps(part, &linkset, root, scheduled.steps))
                    .map_err(|err| crate::stored_scene::copy_update_error(&err));
                LinkMember {
                    part: part.clone(),
                    update: Arc::new(update),
                    flags: if scheduled.anim {
                        FULL_UPDATE_WITH_ANIM
                    } else {
                        FULL_UPDATE
                    },
                }
            })
            .collect();
        if members.len() < 2 {
            let Some(member) = members.into_iter().next() else {
                return;
            };
            self.objects.commit_solo(member, meta);
            return;
        }
        self.objects.commit_link(members, meta);
    }

    /// One planned part as a commit member: the live block revised onto the
    /// planned state, the CRC carrying the scheduled steps. A part whose block
    /// could not be built keeps its stored error, as every other revise path
    /// does.
    fn link_member(
        &self,
        part: &ObjectPart,
        scheduled: &link::PartPlan,
        linkset: &LinksetPermissions,
        root: u32,
    ) -> Option<LinkMember> {
        let view = self.objects.view(part.local_id)?;
        let update = match view.update.as_ref() {
            Ok(block) => block.revise_steps(part, linkset, root, scheduled.steps),
            Err(err) => Err(crate::stored_scene::copy_update_error(err)),
        };
        Some(LinkMember {
            part: part.clone(),
            update: Arc::new(update),
            flags: if scheduled.anim {
                FULL_UPDATE_WITH_ANIM
            } else {
                FULL_UPDATE
            },
        })
    }

    /// The full updates the plans scheduled: every part whose update word is
    /// not `None`, offered to every open viewer.
    fn offer_scheduled(&self, parts: &[ObjectPart], schedules: &[link::PartPlan]) {
        for (part, scheduled) in parts.iter().zip(schedules) {
            if scheduled.sent {
                self.offer_appearance(part.local_id, scheduled.anim);
            }
        }
    }

    /// `GetRootAgentCount() == 0` for the persistence window.
    fn note_occupancy(&self) {
        let occupied = self
            .presences
            .values()
            .any(|avatar| !avatar.body.is_child());
        self.objects.set_empty_region(!occupied);
    }

    /// `GetInertiaData` end to end: the group's part locals, one worker read
    /// for them, then the stored computation ([`StoredScene::inertia_data`]).
    /// An unknown or hidden address is `Ok(None)` without asking the worker;
    /// a worker that cannot answer is the error, which C# has no equivalent
    /// of because its actors live in the scene's own process.
    #[cfg(test)]
    fn inertia_answer(
        &self,
        physics: &Physics,
        local_id: u32,
    ) -> Result<Option<crate::PhysicsInertia>, ferroan_physics::NativeError> {
        let Some(locals) = self.objects.group_locals(local_id) else {
            return Ok(None);
        };
        let read = physics.scene_prim_states(&locals)?;
        let mut states = HashMap::new();
        for (local, state) in locals.iter().zip(read) {
            if let Some(state) = state {
                states.insert(*local, state);
            }
        }
        Ok(self.objects.inertia_data(local_id, &states))
    }

    /// `PeriodicBackup && Frame % m_update_backup == 0`, then `Backup(false)`.
    fn maybe_backup(&mut self, frames: u64) {
        if !crate::persist::periodic_due(self.backup.periodic, frames, self.backup.every_n_frames) {
            return;
        }
        let mut clock = crate::viewer_cache::utc_ticks;
        let prepared = self.objects.collect_backup(
            crate::viewer_cache::utc_ticks(),
            &self.backup,
            false,
            false,
            &mut clock,
        );
        let full = prepared.full.clone();
        self.enqueue_backup(prepared);
        if !full.is_empty() {
            let offers: Vec<Offer> = full.into_iter().map(Offer::Full).collect();
            self.offer_edit(&offers);
        }
    }

    /// `DeleteFromStorage` does not wait for the backup frame.
    fn flush_storage_deletes(&self) {
        let delete = self.objects.take_pending_deletes();
        if delete.is_empty() {
            return;
        }
        self.enqueue_backup(crate::persist::PreparedBackup {
            batch: crate::persist::BackupBatch {
                save: Vec::new(),
                delete,
            },
            full: Vec::new(),
            roots: Vec::new(),
        });
    }

    fn enqueue_backup(&self, prepared: crate::persist::PreparedBackup) {
        if prepared.batch.save.is_empty() && prepared.batch.delete.is_empty() {
            return;
        }
        let roots = prepared.roots.clone();
        match self.backup_tx.try_send(crate::persist::QueuedBackup {
            batch: prepared.batch,
            done: None,
            finish: false,
        }) {
            Ok(()) => self.objects.commit_backup(&roots),
            Err(tokio::sync::mpsc::error::TrySendError::Full(queued))
            | Err(tokio::sync::mpsc::error::TrySendError::Closed(queued)) => {
                self.objects.restore_deletes(&queued.batch.delete);
            }
        }
    }

    /// Full updates for parts whose wire CRC advanced. A shape-type change
    /// is stored and is not offered. Two scalar changes advance the CRC
    /// twice and still offer one full update; the queue may coalesce them.
    fn offer_flag_effect(&self, effect: &crate::prim_flags::FlagEffect) {
        let offers: Vec<crate::object_change::Offer> = effect
            .crc_delta
            .iter()
            .filter(|(_, steps)| *steps > 0)
            .map(|(id, _)| crate::object_change::Offer::Full(*id))
            .collect();
        if !offers.is_empty() {
            self.offer_edit(&offers);
        }
    }

    /// `CanEditObjectPermissions`: the owner, an administrator, or a deeded
    /// group member with modify and `ObjectManipulate`.
    fn allows_permission_change(&self, agent: Uuid, local_id: u32) -> bool {
        let groups = self.login_groups(agent);
        self.with_target(local_id, |target| {
            if target.root.owner_id == agent {
                return true;
            }
            if target.root.group_id.is_nil() || target.root.group_id != target.root.owner_id {
                return false;
            }
            if target.masks.effective_owner & ferroan_types::PERM_MODIFY == 0 {
                return false;
            }
            groups
                .get(&target.root.group_id)
                .is_some_and(|powers| powers & crate::client_flags::OBJECT_MANIPULATE != 0)
        })
        .unwrap_or(false)
    }

    /// `SendPropertiesToClient` for the root, to the client that sent the edit.
    fn offer_properties(&self, agent: Uuid, local_id: u32) {
        if !self.is_open(&agent) {
            return;
        }
        let Some(viewer) = self.viewers.get(&agent) else {
            return;
        };
        viewer.link.feed.enqueue_object(local_id);
    }

    /// `SendPartPhysicsProprieties` to the client that sent the edit.
    fn offer_physics(&self, agent: Uuid, local_id: u32) {
        if !self.is_open(&agent) {
            return;
        }
        let Some(viewer) = self.viewers.get(&agent) else {
            return;
        };
        viewer.link.feed.enqueue_physics(local_id);
    }

    /// A full update for one part. `anim` is `FullUpdatewithAnim`.
    fn offer_appearance(&self, local_id: u32, anim: bool) {
        for (viewer_agent, _) in self.viewer_order() {
            if !self.is_open(&viewer_agent) {
                continue;
            }
            let Some(priority) = self.offer_priority(viewer_agent, local_id) else {
                continue;
            };
            let Some(viewer) = self.viewers.get(&viewer_agent) else {
                continue;
            };
            if anim {
                viewer.link.feed.offer_full_anim(priority, local_id);
            } else {
                viewer.link.feed.offer_full(priority, local_id);
            }
        }
    }

    /// `PermissionsModule.CanObjectEntry` with `enteringRegion` false.
    /// A group-member grant is not applied.
    fn can_object_entry(&self, local_id: u32, new_point: [f32; 3]) -> bool {
        let size_x = REGION_SIZE[0] as f32;
        let size_y = REGION_SIZE[1] as f32;
        if new_point[0] < -1.0
            || new_point[0] > size_x + 1.0
            || new_point[1] < -1.0
            || new_point[1] > size_y + 1.0
        {
            return true;
        }
        let Some((_, root)) = self.objects.parts_of(local_id) else {
            return false;
        };
        let Some(parcels) = &self.parcels else {
            return false;
        };
        let Some(parcel) = parcels.at_metres(new_point[0], new_point[1]) else {
            return false;
        };
        const ALLOW_A_PRIMITIVE_ENTRY: u32 = 1 << 27;
        if parcel.flags & ALLOW_A_PRIMITIVE_ENTRY != 0 {
            return true;
        }
        let old = root.group_position;
        if parcels
            .at_metres(old[0], old[1])
            .is_some_and(|from| from.local_id == parcel.local_id)
        {
            return true;
        }
        if parcel.owner == root.owner_id {
            return true;
        }
        parcels.is_administrator(root.owner_id)
    }

    fn offer_edit(&self, offers: &[Offer]) {
        for offer in offers {
            let (local_id, terse) = match *offer {
                Offer::Terse(id) => (id, true),
                Offer::Full(id) => (id, false),
            };
            for (viewer_agent, _) in self.viewer_order() {
                if !self.is_open(&viewer_agent) {
                    continue;
                }
                let Some(priority) = self.offer_priority(viewer_agent, local_id) else {
                    continue;
                };
                let Some(viewer) = self.viewers.get(&viewer_agent) else {
                    continue;
                };
                if terse {
                    viewer.link.feed.offer_terse(priority, local_id);
                } else {
                    viewer.link.feed.offer_full(priority, local_id);
                }
            }
        }
    }

    /// `SendKillObject` to the viewer that named a part this region does not have.
    fn kill_ghost(&self, agent: Uuid, local_id: u32) {
        if self.is_open(&agent) {
            self.send(&agent, AvatarPacket::Kill(vec![local_id]));
        }
    }

    fn may_select(&self, agent: Uuid, local_id: u32) -> bool {
        let groups = self.login_groups(agent);
        let presence = self.presence_state(agent);
        let administrator = self.is_administrator(agent);
        self.with_target(local_id, |target| {
            let membership = groups
                .get(&target.root.group_id)
                .map(|powers| (target.root.group_id, *powers));
            let actor = ActionPermissions {
                agent,
                is_god: false,
                mode: PermissionMode::Enforce,
                membership,
                presence,
                administrator,
                bypass_value: true,
                service_group_powers: &|group| groups.get(&group).copied(),
                friend_grant: &no_friend_grant,
            };
            actor.can_select(Some(target))
        })
        .unwrap_or(false)
    }

    /// Login membership map. `CanRezObject` answers `IsGroupMember` from it,
    /// and edit, move and select use the object's group the way `CanDeleteObject` does.
    fn login_groups(&self, agent: Uuid) -> HashMap<Uuid, u64> {
        self.viewers
            .get(&agent)
            .map(|viewer| viewer.link.rights.groups.clone())
            .unwrap_or_default()
    }

    fn presence_state(&self, agent: Uuid) -> PresenceState {
        if self.presences.contains_key(&agent) {
            PresenceState::Active
        } else {
            PresenceState::Missing
        }
    }

    fn is_administrator(&self, agent: Uuid) -> bool {
        self.parcels
            .as_ref()
            .is_some_and(|parcels| parcels.is_administrator(agent))
    }

    fn offer_priority(&self, viewer: Uuid, local_id: u32) -> Option<u8> {
        let (part, root) = self.objects.parts_of(local_id)?;
        let looker = PriorityViewer {
            agent_id: viewer,
            position: self
                .presences
                .get(&viewer)
                .map(|avatar| avatar.pose.position),
            sitting_on: None,
        };
        let entity = PriorityEntity::Prim {
            id: part.uuid,
            linkset: root.uuid,
            position: root.group_position,
            // `Prioritizer` reads `IsAttachment`, which ObjectAdd does not set.
            attachment: false,
            physical: false,
        };
        Some(best_avatar_responsiveness(&looker, &entity))
    }

    fn with_target<T>(
        &self,
        local_id: u32,
        body: impl FnOnce(&ActionTarget<'_>) -> T,
    ) -> Option<T> {
        let (part, root, children) = self.objects.link_children(local_id)?;
        let masks = LinksetPermissions::from_parts(&root, &children);
        let target = ActionTarget {
            root: &root,
            part: &part,
            masks,
            // Permissions read `IsAttachment`, not `IsAttachmentCheckFull`.
            attachment: false,
            deleted: false,
        };
        Some(body(&target))
    }

    /// `Scene.DeRezObjects` for Take, TakeCopy and Delete (`Scene.Inventory.cs`
    /// 2870–3033). One packet carries one action, so this is one
    /// `DeleteToInventory` enqueue at most. A missing part joins `deleteIDs`,
    /// and `SendKillObject` filters it out, so nothing is sent (TB183). A
    /// child part is skipped (2913). An attachment never reaches the check for
    /// a take: the condition at 2915–2921 is a tautology (TB184); a delete
    /// skips one too (2915–2919, the non-god half), and `describe` reports
    /// none for either action. `AdjustChildPrimPermissions(false)` (2924) runs
    /// on every admitted-or-not candidate before its check, scheduling the
    /// root's full update whatever changed. A denied TakeCopy names the group
    /// in one alert (2997–3013); a denied Take or Delete is silent.
    ///
    /// An admitted Take, TakeCopy or Delete-with-trash joins the C# queue the
    /// same way (2944–2966): the snapshots ride one [`crate::take::TakeJob`]
    /// to the region's copy worker. A Delete joins it only with trash —
    /// `m_useTrashOnDelete` (2962, the shipped default true) or a god deleting
    /// another owner's object — and otherwise joins `deleteGroups`, which
    /// [`Self::delete_without_trash`] removes at once (3027–3030). C# enqueues
    /// before `DeleteGroupFromScene`, so the refusal here precedes any copy
    /// and any kill: a [`TakeSlot`] is reserved before the first group is
    /// snapshotted, so a refused caller allocates nothing, and an overloaded
    /// region leaves the prims in the world with the adjust's full update
    /// still queued. The narrowing lands on the live part only once the queue
    /// admits the job, so a refused job strips nothing. The worker deletes
    /// every copied group's store row once the copy ran
    /// (`AsyncSceneObjectGroupDeleter.cs` 131–135), as a trashed delete's row
    /// goes. The snapshot comes from `StoredScene::take_copy_prepare`.
    fn derez_objects(
        &self,
        agent: Uuid,
        action: crate::take::DerezAction,
        destination: Uuid,
        local_ids: &[u32],
    ) {
        let Some(rights) = self
            .viewers
            .get(&agent)
            .map(|viewer| viewer.link.rights.clone())
        else {
            return;
        };
        let mut admitted: Vec<u32> = Vec::new();
        let mut plain: Vec<u32> = Vec::new();
        let mut denied: Vec<String> = Vec::new();
        for &local_id in local_ids {
            let Some(facts) = self.objects.describe(local_id) else {
                continue;
            };
            if !facts.is_root || facts.attachment {
                continue;
            }
            let root = facts.root_local_id;
            let effect = self
                .objects
                .apply_flag_edit(&crate::prim_flags::PrimFlagEdit::Adjust { local_id: root });
            self.offer_flag_effect(&effect);
            let allowed = if action == crate::take::DerezAction::Delete {
                self.can_delete(agent, root, &rights)
            } else {
                self.can_take(
                    agent,
                    root,
                    &rights,
                    action == crate::take::DerezAction::TakeCopy,
                )
            };
            if allowed {
                // The trash decision (2962): the setting, or a god deleting
                // another owner's object, sends the group down the copy path;
                // a plain delete of one's own object removes without a copy.
                let trashes =
                    self.use_trash_on_delete || (rights.is_god && facts.owner_id != agent);
                if action == crate::take::DerezAction::Delete && !trashes {
                    plain.push(root);
                } else {
                    admitted.push(root);
                }
            } else if action == crate::take::DerezAction::TakeCopy
                && let Some((_, root_part)) = self.objects.parts_of(root)
            {
                denied.push(root_part.name.clone());
            }
        }
        if !denied.is_empty() {
            self.send(&agent, AvatarPacket::Alert(Self::take_copy_alert(&denied)));
        }
        if !admitted.is_empty() {
            self.enqueue_derez_copies(agent, action, destination, admitted);
        }
        // The `deleteGroups` loop runs after the enqueues, as C# orders them
        // (3015–3030), and a refused job above does not stop it.
        for root in plain {
            self.delete_without_trash(root);
        }
    }

    /// The job half of [`Self::derez_objects`]: reserve the slot, snapshot the
    /// admitted groups with their narrowed masks, and send one job. The
    /// removal and the two kills for a Take or a trashed Delete follow the
    /// send, as `DeleteToInventory`'s `DeleteGroupFromScene` does
    /// (`AsyncSceneObjectGroupDeleter.cs` 84–88): the immediate kill drops the
    /// adjust's queued full update, as `SendKillObject` drops the queued
    /// updates. A TakeCopy leaves the prim and its revised full update for the
    /// viewer. A refused send leaves the prims in the world; the slot frees on
    /// the return.
    fn enqueue_derez_copies(
        &self,
        agent: Uuid,
        action: crate::take::DerezAction,
        destination: Uuid,
        admitted: Vec<u32>,
    ) {
        // The slot is reserved before any group is copied: a full queue
        // refuses here, so a refused caller allocates nothing. The adjust's
        // full updates above are already queued, as C#'s per-candidate work
        // runs before its enqueue.
        let Some(slot) = TakeSlot::take(&self.take_waiting) else {
            return;
        };
        // The snapshot carries the narrowed mask the worker serializes. A root
        // that vanished between the check and the snapshot is skipped whole:
        // no copy, and for a Take or a trashed Delete no kill either. The
        // narrowing lands on the live part only once the queue admits the job.
        let mut kept: Vec<(u32, crate::stored_scene::TakePrepare)> =
            Vec::with_capacity(admitted.len());
        for root in admitted {
            if let Some(prepare) = self.objects.take_copy_prepare(root) {
                kept.push((root, prepare));
            }
        }
        if kept.is_empty() {
            // Nothing was sent: dropping the slot frees it.
            return;
        }
        let roots: Vec<u32> = kept.iter().map(|(root, _)| *root).collect();
        let job = crate::take::TakeJob {
            agent,
            action,
            destination,
            groups: kept
                .iter()
                .map(|(_, prepare)| prepare.group.clone())
                .collect(),
        };
        match self.take_tx.try_send(job) {
            Ok(()) => {
                // The job is queued; its inbox frees the slot when the copy
                // worker takes it, so the frame keeps nothing.
                slot.keep();
                for (_, prepare) in &kept {
                    self.objects.take_copy_commit(prepare);
                }
            }
            Err(tokio::sync::mpsc::error::TrySendError::Full(job)) => {
                // The reservation makes this arm a fallback: the frame is the
                // channel's one sender and the counter never trails the queue,
                // so a send only ever follows a reservation the queue had room
                // for. Should that change, this stays the refusal that
                // reports; the slot drops and frees on the return.
                refuse(
                    REGION_TAKE_JOBS,
                    Kind::Hard,
                    TAKE_JOBS as u64,
                    (TAKE_JOBS as u64).saturating_add(1),
                    "take",
                );
                drop(job);
                return;
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(job)) => {
                // No copy worker holds the receiver: a missing inventory or
                // asset URI, or an inbox already taken. That is not the queue
                // bound and no queue depth was measured, so the job is dropped
                // with its own line instead of borrowing `region.take-jobs`
                // and an invented observed value. The slot drops and frees on
                // the return.
                tracing::error!(
                    "ferroan-scene: the take queue is closed; the admitted derez job was dropped without a copy worker"
                );
                drop(job);
                return;
            }
        }
        if action != crate::take::DerezAction::TakeCopy {
            for root in roots {
                // A Take without a copy, or a Delete with trash, deletes the
                // group here, as `DeleteSceneObject` does, and the wind
                // volumes end with it.
                let root_uuid = self
                    .objects
                    .parts_of(root)
                    .map(|(_, root_part)| root_part.uuid);
                if self.objects.remove_group(root) {
                    if let Some(root_uuid) = root_uuid {
                        self.wind.on_object_being_removed_from_scene(root_uuid);
                    }
                    self.kill_object_everywhere(root);
                }
            }
        }
    }

    /// `PermissionsModule.CanDeleteObject` (1256–1292) for a live client: god,
    /// the owner, a friend modify grant on the root, or group powers. Like
    /// [`Self::can_take`] this also answers for a freshly rezzed prim:
    /// [`Self::with_target`] resolves the runtime part as its own root, and
    /// the stored group through its parts.
    fn can_delete(&self, agent: Uuid, local_id: u32, rights: &DeleteRights) -> bool {
        let presence = if self.presences.contains_key(&agent) {
            PresenceState::Active
        } else {
            PresenceState::Missing
        };
        self.with_target(local_id, |target| {
            let group = target.root.group_id;
            let membership = rights.groups.get(&group).map(|powers| (group, *powers));
            let root_id = target.root.uuid;
            let owner = target.root.owner_id;
            let permissions = ActionPermissions {
                agent,
                is_god: rights.is_god,
                mode: PermissionMode::Enforce,
                membership,
                presence,
                administrator: false,
                bypass_value: true,
                service_group_powers: &|_| None,
                friend_grant: &|grantee, grant_owner| {
                    grant_owner == owner
                        && grantee == root_id
                        && rights.friend_roots.contains(&root_id)
                },
            };
            permissions.allows(ObjectAction::Delete, Some(target))
        })
        .unwrap_or(false)
    }

    /// `DeleteSceneObject(g, false)` for a Delete without trash (3027–3030):
    /// `UnlinkSceneObject` takes the group out of the scene graph and
    /// `SimulationDataService.RemoveObject` its store row with it, then
    /// `DeleteGroupFromScene` kills it — the immediate kill and the delayed
    /// one, two per viewer, as a prim delete always sends (2983–2986).
    /// Ferroan's row delete rides the backup batch
    /// ([`Self::flush_storage_deletes`]: `DeleteFromStorage` does not wait for
    /// the backup frame), and the row stays gone because a removed group is
    /// hidden from every later backup.
    fn delete_without_trash(&self, root: u32) {
        let Some((_, root_part)) = self.objects.parts_of(root) else {
            return;
        };
        let uuid = root_part.uuid;
        if !self.objects.remove_group(root) {
            return;
        }
        // The wind volumes end with the group, as `DeleteSceneObject`'s
        // removal event ends them, keyed by the root's UUID.
        self.wind.on_object_being_removed_from_scene(uuid);
        self.objects.queue_storage_delete(uuid);
        self.flush_storage_deletes();
        self.kill_object_everywhere(root);
    }

    /// Immediate kill, then the delayed kill, on every open viewer.
    fn kill_object_everywhere(&self, local_id: u32) {
        for (other, _) in self.viewer_order() {
            if self.is_open(&other)
                && let Some(viewer) = self.viewers.get(&other)
            {
                viewer.link.feed.kill_object(local_id);
            }
        }
    }

    /// `PermissionsModule.CanTakeObject` (1964–2003) and
    /// `CanTakeCopyObject` (2005–2027) for a live client. The taker is the
    /// agent on the packet. Like [`Self::can_delete`] this also answers for a
    /// freshly rezzed prim: [`Self::with_target`] resolves the runtime part
    /// as its own root, and the stored group through its parts.
    fn can_take(&self, agent: Uuid, local_id: u32, rights: &DeleteRights, take_copy: bool) -> bool {
        let action = if take_copy {
            ObjectAction::TakeCopy
        } else {
            ObjectAction::Take
        };
        let presence = if self.presences.contains_key(&agent) {
            PresenceState::Active
        } else {
            PresenceState::Missing
        };
        self.with_target(local_id, |target| {
            let group = target.root.group_id;
            let membership = rights.groups.get(&group).map(|powers| (group, *powers));
            let root_id = target.root.uuid;
            let owner = target.root.owner_id;
            let permissions = ActionPermissions {
                agent,
                is_god: rights.is_god,
                mode: PermissionMode::Enforce,
                membership,
                presence,
                administrator: false,
                bypass_value: true,
                service_group_powers: &|_| None,
                friend_grant: &|grantee, grant_owner| {
                    grant_owner == owner
                        && grantee == root_id
                        && rights.friend_roots.contains(&root_id)
                },
            };
            permissions.allows(action, Some(target))
        })
        .unwrap_or(false)
    }

    /// The denial alert of `DeRezObjects` (2997–3013): the prefix, then the
    /// names joined with ", " — the C# loop appends each name but the last
    /// with a comma and a space, and the last on its own.
    fn take_copy_alert(denied: &[String]) -> String {
        format!("No permission to take copy object {}", denied.join(", "))
    }

    /// `RemoveClient`: the leaving root's local id on every remaining viewer.
    fn kill_everywhere(&self, local_id: u32) {
        for (other, _) in self.viewer_order() {
            if self.is_open(&other) {
                self.send(&other, AvatarPacket::Kill(vec![local_id]));
            }
        }
    }

    /// C# has a presence, and a client, only from `UseCircuitCode` on: a
    /// viewer attached at login whose circuit is not open yet is not told.
    fn is_open(&self, agent: &Uuid) -> bool {
        self.viewers
            .get(agent)
            .is_some_and(|viewer| viewer.link.circuit_open.load(Ordering::Acquire))
    }

    /// `HasMovedAway`, then `MakeChildAgent`. Out of view range, the avatar
    /// is killed on every other viewer and every other root on it. Then it is
    /// killed on every root viewer that has no child in the destination; out
    /// of view range that is a second kill. A near hop first kills every
    /// other root on the leaver's hidden parcel (`HasMovedAway(true)`).
    /// The parcel id is cleared only once that leaver is already a child:
    /// the near hop sets the flag before this call and does not post
    /// `MakeChildAgent`, and clearing while the avatar is still a root
    /// would let a later tick show it again. The provisional flag itself
    /// does not zero the parcel: Pin9 sets it before `HasMovedAway`
    /// (`EntityTransferModule.cs` 1418 and 2104) and restores it when the
    /// hop fails (1435), with the parcel untouched. A far hop zeroes it in
    /// `MakeChildAgent`, which follows `HasMovedAway(false)` (`Scene.cs`
    /// 4337–4338). `HopDemoted` only sets the flag; the return re-stamps
    /// the parcel.
    fn moved_away(&mut self, agent: Uuid, away: &MovedAway) {
        let Some(local_id) = self.viewers.get(&agent).map(|viewer| viewer.local_id) else {
            return;
        };
        let order = self.viewer_order();
        if away.near {
            self.kill_same_parcel_on_leaver(agent);
        } else {
            if let Some(viewer) = self.viewers.get_mut(&agent) {
                viewer.initial.made_child();
            }
            for (other, other_id) in &order {
                if *other == agent {
                    continue;
                }
                self.send(other, AvatarPacket::Kill(vec![local_id]));
                if self.is_root(other) {
                    self.send(&agent, AvatarPacket::Kill(vec![*other_id]));
                }
            }
        }
        for (other, _) in &order {
            if *other == agent || !self.is_root(other) || away.known_by.contains(other) {
                continue;
            }
            self.send(other, AvatarPacket::Kill(vec![local_id]));
        }
        let already_child = self
            .presences
            .get(&agent)
            .is_some_and(|avatar| avatar.body.is_child());
        if away.near
            && already_child
            && let Some(avatar) = self.presences.get_mut(&agent)
        {
            avatar.parcel = None;
            avatar.parcel_hide = false;
        }
    }
}

/// Login Z from `MakeRootAgent` once the frame has reported the ground height.
pub fn landed_z(start_z: f32, ground: f32) -> f32 {
    movement_z(start_z, ground)
}

/// `RegionHeartbeatEnd` for every root (1318–1359): the animator updates on
/// every second one and the heal tick runs on every one. C# subscribes a
/// presence in `CompleteMovement` and drops it in `MakeChildAgent`; here a child,
/// and a pose the arrival has not sampled, is skipped, which is the same early
/// return the method makes on `IsChildAgent` (1320–1321) before either half.
///
/// The tick's sends are collected and written after the loop: `Scene::send` reads
/// `viewers` while this holds `presences` mutably, and each presence has its own
/// viewer, so the order the pin's invocation list runs them in is not observable.
fn heartbeat_end(scene: &mut Scene) {
    let now = clock_ms(Instant::now());
    let mut healed: Vec<(Uuid, f32)> = Vec::new();
    for (agent, avatar) in &mut scene.presences {
        if !avatar.body.is_child() {
            avatar.body.heartbeat(now);
            // 1344–1358: the heal tick, every frame, whatever the animator's
            // every-second gate above does.
            if let Some(health) = avatar.health.heal_tick() {
                healed.push((*agent, health));
            }
        }
    }
    for (agent, health) in healed {
        // `ControllingClient.SendHealth` (1351, 1356), the `HealthMessage` on the
        // task throttle (`LLClientView.cs` 3439–3445).
        scene.send(&agent, AvatarPacket::Health(health));
    }
}

/// `ScenePresence.MOVEMENT`: more than half a metre, as a squared length.
const MOVEMENT_SQ: f32 = 0.25;

/// `CheckForSignificantMovement` (`ScenePresence.cs` 4726–4734). A NaN
/// difference does not pass.
fn significant_move(from: [f32; 3], to: [f32; 3]) -> bool {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let dz = to[2] - from[2];
    dx * dx + dy * dy + dz * dz > MOVEMENT_SQ
}

/// `EventManagerOnClientMovement` for a root whose parcel `GlobalID` changed.
///
/// `Update` returns before that check while `NeedInitialData` is still
/// positive (`ScenePresence.cs` 4067–4074) and while the avatar is a child.
/// A crossing freeze is not stored, so that part of the return is not applied.
/// The position is recorded only after a move of more than half a metre. The
/// same id, or no parcel, sends nothing. A change from one parcel to another
/// runs `ParcelCrossCheck` (`currentParcelUUID`'s setter). The first id,
/// from none, does not. Ban lines stay out. Each mover is written and
/// checked before the next: `UpdatePresences` runs one `Update` to
/// completion (`SceneGraph.cs`), so a check still sees the others on the
/// parcels they have not left. The cached list is that map's order. This
/// map has none, so movers run in local-id order, the order their viewers
/// were attached.
fn note_parcel_crossings(scene: &mut Scene) {
    let Some(parcels) = scene.parcels.clone() else {
        return;
    };
    let mut moved = Vec::new();
    for (agent, avatar) in &scene.presences {
        if avatar.body.is_child() {
            continue;
        }
        if scene
            .viewers
            .get(agent)
            .is_some_and(|viewer| viewer.initial.waiting())
        {
            continue;
        }
        if !significant_move(avatar.last_move, avatar.pose.position) {
            continue;
        }
        let parcel = parcels
            .at_metres(avatar.pose.position[0], avatar.pose.position[1])
            .map(|parcel| (parcel.id, parcel.local_id, !parcel.see_avs));
        moved.push((*agent, avatar.pose.position, parcel));
    }
    moved.sort_by_key(|(agent, _, _)| {
        scene
            .viewers
            .get(agent)
            .map(|viewer| viewer.local_id)
            .unwrap_or(u32::MAX)
    });
    for (agent, position, parcel) in moved {
        let step = {
            let Some(avatar) = scene.presences.get_mut(&agent) else {
                continue;
            };
            avatar.last_move = position;
            match parcel {
                Some((id, local_id, hide)) if avatar.parcel != Some(id) => {
                    let previous = avatar.parcel;
                    let previous_hide = avatar.parcel_hide;
                    avatar.parcel = Some(id);
                    avatar.parcel_hide = hide;
                    Some((id, local_id, hide, previous, previous_hide))
                }
                _ => None,
            }
        };
        let Some((id, local_id, hide, previous, previous_hide)) = step else {
            continue;
        };
        scene.deliver_notify(agent, local_id, id);
        if let Some(previous) = previous {
            scene.parcel_cross_check(agent, id, previous, hide, previous_hide);
        }
    }
}

fn step_avatars(presences: &mut HashMap<Uuid, Avatar>, map: Option<&Heightmap>) {
    // The same monotonic clock the circuit stamps each AgentUpdate with.
    let now = clock_ms(Instant::now());
    let (extent_x, extent_y) = match map {
        Some(map) => (map.width() as f32, map.height() as f32),
        None => (walk::DEFAULT_EXTENT, walk::DEFAULT_EXTENT),
    };
    for avatar in presences.values_mut() {
        let terrain = walk::terrain_height(map, avatar.pose.position, extent_x, extent_y);
        avatar.body.step_physics(
            &mut avatar.pose,
            terrain,
            extent_x,
            extent_y,
            FRAME_TIME,
            now,
        );
    }
}

#[cfg(test)]
mod tests {
    mod cache_states;
    mod health_damage;
    mod probes;
    mod stored_arrival;
    mod viewer_cache_fixture;
    use std::time::Duration;

    use super::*;
    use crate::height::Heightmap;
    use crate::motion::{CONTROL_AT_POS, CONTROL_FLY};
    use crate::region_start::INV_TYPE_LSL;
    use crate::terse::ViewerUpdate;
    use crate::walk::AVATAR_SIZE_Z;
    use uuid::Uuid;

    fn z_is_written_or_snapped(z: f32, written: f32) -> bool {
        z == written || z == AVATAR_SIZE_Z
    }

    fn pose_at(position: [f32; 3]) -> Presence {
        Presence {
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        }
    }

    fn object_scene(
        groups: Vec<crate::ObjectGroup>,
        interest: crate::culling::CullSettings,
    ) -> Scene {
        let mut next = 1u32;
        let objects = Arc::new(crate::stored_scene::StoredScene::admit(
            Arc::new(groups),
            None,
            crate::stored_scene::PhysicsScaleLimits::default(),
            true,
            interest.viewer_cache,
            || {
                let id = next;
                next += 1;
                id
            },
        ));
        let (backup_tx, backup_rx) = backup_channel();
        let (take_tx, take_rx) = take_channel();
        let (test_cross_tx, test_cross_rx) = cross_channel();
        Scene {
            presences: HashMap::new(),
            viewers: HashMap::new(),
            board: AvatarBoard::default(),
            local_ids: Arc::default(),
            watch: Arc::new(ChildWatch::new()),
            parcels: None,
            parcel_out: None,
            parcel_region: crate::parcels::ParcelRegion::default(),
            give_out: None,
            im_region_id: Uuid::nil(),
            im_parent_estate_id: inventory_transfer::DEFAULT_PARENT_ESTATE_ID,
            money: crate::money::MoneyModule::default(),
            npc: crate::npc::NpcModule::default(),
            groups: Arc::clone(&objects.groups),
            parcel_seq: HashMap::new(),
            objects,
            fly_slow: false,
            use_trash_on_delete: true,
            interest,
            water_height: rez::DEFAULT_WATER_HEIGHT,
            water_pending: None,
            inertia_pending: Vec::new(),
            inertia_forwarded: Vec::new(),
            allow_damage: false,
            damage_listener: None,
            rez_follow: Mutex::new(Vec::new()),
            rez_follow_hold: false,
            physics_enabled: true,
            held_rays: Vec::new(),
            camera_supported: false,
            camera_out: Vec::new(),
            camera_waiting: Vec::new(),
            physics_placed: HashMap::new(),
            held_bodies: Vec::new(),
            pending_rays: 0,
            held_answered_pose: None,
            time_dilation: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            appearance: HashMap::new(),
            save_tx: None,
            script_clock: FrameScriptClock::idle(),
            backup: crate::persist::BackupPolicy {
                use_backup: false,
                periodic: false,
                ..crate::persist::BackupPolicy::default()
            },
            backup_tx,
            _backup_hold: Some(backup_rx),
            backup_stopped: false,
            take_tx,
            _take_hold: Some(take_rx),
            take_waiting: Arc::new(AtomicUsize::new(0)),
            cross_tx: test_cross_tx,
            _cross_hold: Some(test_cross_rx),
            crossings: HashMap::new(),
            // An empty ini leaves the module inert: no `[Wind]` section, as
            // the pin's `Initialise` leaves `m_enabled` false.
            wind: crate::wind::WindModule::new(&Config::default(), "", None),
        }
    }

    fn cube(uuid: u128, position: [f32; 3]) -> crate::ObjectGroup {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(uuid);
        part.group_position = position;
        part.shape.pcode = 9;
        part.shape.scale = [1.0, 1.0, 1.0];
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }
    }

    fn open_stored_viewer(scene: &mut Scene, agent: Uuid) -> Arc<ViewerFeed> {
        let feed = Arc::new(ViewerFeed::with_objects(
            scene.board.clone(),
            Arc::clone(&scene.objects),
        ));
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(AtomicBool::new(true)),
            circuit_open: Arc::new(AtomicBool::new(true)),
            look: look_of(&agent.as_u128().to_string()),
            teleport_flags: 1 << 7,
            rights: DeleteRights::default(),
            viewer_god: false,
        };
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Attach { agent, link, reply },
            scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        feed
    }

    fn full_ids(feed: &ViewerFeed) -> Vec<u32> {
        feed.begin_update_pass();
        let mut ids = Vec::new();
        while let Some(update) = feed.take_update() {
            if let ViewerUpdate::Full { part, .. } = update {
                ids.push(part.local_id);
            }
        }
        feed.finish_update_pass();
        while let Some(update) = feed.take_update() {
            if let ViewerUpdate::Full { part, .. } = update {
                ids.push(part.local_id);
            }
        }
        ids
    }

    #[test]
    fn a_culling_login_starts_at_16_and_omits_a_group_between_64_and_303() {
        let interest = crate::culling::settings(true, false, 5000.0, 32.0);
        let mut scene = object_scene(
            vec![cube(1, [128.0, 128.0, 25.0]), cube(2, [228.0, 128.0, 25.0])],
            interest,
        );
        let agent = Uuid::from_u128(7);
        let feed = open_stored_viewer(&mut scene, agent);
        consider_culling(&mut scene);
        assert!(feed.take_update().is_none());
        let (reply, stored) = pending();
        assert!(answer(
            Request::Pose {
                agent,
                pose: pose_at([128.0, 128.0, 25.0]),
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let pose = stored.blocking_wait().unwrap();
        assert_eq!(pose.draw_distance, 16.0);
        assert_eq!(scene.presences[&agent].body.view().draw_distance, 16.0);
        // `MakeRootAgent` has run, so `Update` no longer returns for a child.
        // The movement check still waits for the `SendInitialData` stamp.
        scene
            .presences
            .get_mut(&agent)
            .unwrap()
            .body
            .set_actor(true);
        consider_culling(&mut scene);
        assert!(
            feed.take_update().is_none(),
            "the movement check waits for the SendInitialData stamp"
        );
        scene.send_initial_data(agent);
        let near = scene.objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let mid = scene.objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let offered = full_ids(&feed);
        assert_eq!(offered, vec![near]);
        assert!(!offered.contains(&mid));

        // The first `AgentUpdate` after arrival raises the draw. 100 m is
        // outside 16 + 32 + 16 and inside 255 + 32 + 16.
        scene.presences.get_mut(&agent).unwrap().pose.draw_distance = 255.0;
        scene
            .presences
            .get_mut(&agent)
            .unwrap()
            .body
            .set_draw_distance(255.0);
        consider_culling(&mut scene);
        assert_eq!(full_ids(&feed), vec![mid]);
    }

    /// A view child uses the constructor, not the hop setter. An absent
    /// CreateAgent `far` is −1 and becomes 16. A far above 32 is kept, so a
    /// group 100 m away is inside 128 + 32 + 16 and outside 16 + 32 + 16.
    #[test]
    fn a_culling_view_child_uses_the_constructor_far() {
        let interest = crate::culling::settings(true, false, 5000.0, 32.0);
        let mut scene = object_scene(
            vec![cube(1, [128.0, 128.0, 25.0]), cube(2, [228.0, 128.0, 25.0])],
            interest,
        );
        let child = Uuid::from_u128(11);
        let feed = open_stored_viewer(&mut scene, child);
        let mut pose = pose_at([128.0, 128.0, 25.0]);
        pose.draw_distance = -1.0;
        let (reply, stored) = pending();
        assert!(answer(
            Request::ViewChild {
                agent: child,
                pose,
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(stored.blocking_wait().unwrap().draw_distance, 16.0);
        scene.send_initial_data(child);
        let near = scene.objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let mid = scene.objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        assert_eq!(full_ids(&feed), vec![near]);

        for (raw, expected) in [(8.0, 16.0), (32.0, 16.0), (128.0, 128.0)] {
            let mut pose = pose_at([128.0, 128.0, 25.0]);
            pose.draw_distance = raw;
            let (reply, stored) = pending();
            assert!(answer(
                Request::ViewChild {
                    agent: child,
                    pose,
                    owner: Uuid::nil(),
                    reply,
                },
                &mut scene,
                None,
                &[],
                0,
                no_physics(),
            ));
            assert_eq!(stored.blocking_wait().unwrap().draw_distance, expected);
        }
        scene.send_initial_data(child);
        let offered = full_ids(&feed);
        assert!(
            offered.contains(&mid),
            "a 128 m constructor far must offer the group at 100 m, offered {offered:?}"
        );
    }

    /// A child `AgentPosition` runs the same check. With culling on, a draw
    /// change calls `CheckGroupsInView` (`ScenePresence.cs` 5191,
    /// `LLClientView.cs` 5849–5852). The culling-on initial stamp is now, so
    /// a 40 m move inside the interval does not fire.
    #[test]
    fn a_child_position_culls_when_the_draw_brings_a_group_into_range() {
        let interest = crate::culling::settings(true, false, 5000.0, 32.0);
        let mut scene = object_scene(
            vec![cube(1, [128.0, 128.0, 25.0]), cube(2, [228.0, 128.0, 25.0])],
            interest,
        );
        let child = Uuid::from_u128(11);
        let feed = open_stored_viewer(&mut scene, child);
        let mut pose = pose_at([128.0, 128.0, 25.0]);
        pose.draw_distance = -1.0;
        let (reply, stored) = pending();
        assert!(answer(
            Request::ViewChild {
                agent: child,
                pose,
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(stored.blocking_wait().unwrap().draw_distance, 16.0);
        scene.send_initial_data(child);
        let near = scene.objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let mid = scene.objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        assert_eq!(full_ids(&feed), vec![near]);

        let camera = [128.0, 128.0, 26.0];
        // Far 16 is clamped to 32 by the setter. That step is exactly half
        // the reprioritization distance, so the draw arm does not fire, and
        // 40 m is inside the interval stamped at `SendInitialData`.
        let shifted = child_move(&mut scene, child, [168.0, 128.0, 25.0], camera, 16.0).unwrap();
        assert!(!shifted.reprioritized);
        assert_eq!(shifted.pose.draw_distance, 32.0);
        assert!(feed.take_update().is_none());

        let opened = child_move(&mut scene, child, [168.0, 128.0, 25.0], camera, 128.0).unwrap();
        assert!(opened.reprioritized);
        assert_eq!(opened.pose.draw_distance, 128.0);
        assert_eq!(full_ids(&feed), vec![mid]);
    }

    #[test]
    fn a_culling_hop_floors_far_at_32_and_a_child_is_not_reprioritized() {
        let mut scene = bare_scene();
        scene.interest = crate::culling::settings(true, false, 5000.0, 32.0);
        let agent = Uuid::from_u128(4);
        let mut hop = standing_return([20.0, 30.0, 40.0]);
        hop.data.far = 8.0;
        let (reply, stored) = pending();
        assert!(answer(
            Request::Complete { agent, hop, reply },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(stored.blocking_wait().unwrap().draw_distance, 32.0);
        let mut kept = standing_return([20.0, 30.0, 40.0]);
        kept.data.far = 200.0;
        let (reply, stored) = pending();
        assert!(answer(
            Request::Complete {
                agent,
                hop: kept,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(stored.blocking_wait().unwrap().draw_distance, 200.0);
        let mut edge = standing_return([20.0, 30.0, 40.0]);
        edge.data.far = 32.0;
        let (reply, stored) = pending();
        assert!(answer(
            Request::Complete {
                agent,
                hop: edge,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(stored.blocking_wait().unwrap().draw_distance, 32.0);

        let (reply, stored) = pending();
        assert!(answer(
            Request::Teleport {
                agent: Uuid::from_u128(5),
                request: local([40.0, 50.0, 30.0], [1.0, 0.0, 0.0]),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let missing = stored.blocking_wait().unwrap();
        assert_eq!(missing.pose.draw_distance, 16.0);
        scene.presences.get_mut(&agent).unwrap().pose.draw_distance = 64.0;
        scene
            .presences
            .get_mut(&agent)
            .unwrap()
            .body
            .set_draw_distance(64.0);
        let (reply, stored) = pending();
        assert!(answer(
            Request::Teleport {
                agent,
                request: local([48.0, 50.0, 30.0], [1.0, 0.0, 0.0]),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(stored.blocking_wait().unwrap().pose.draw_distance, 64.0);

        let mut objects = object_scene(
            vec![cube(1, [128.0, 128.0, 25.0])],
            crate::culling::settings(true, false, 5000.0, 32.0),
        );
        let child = Uuid::from_u128(9);
        let feed = open_stored_viewer(&mut objects, child);
        let (reply, _stored) = pending();
        assert!(answer(
            Request::Pose {
                agent: child,
                pose: pose_at([128.0, 128.0, 25.0]),
                owner: Uuid::nil(),
                reply,
            },
            &mut objects,
            None,
            &[],
            0,
            no_physics(),
        ));
        objects
            .presences
            .get_mut(&child)
            .unwrap()
            .body
            .set_child(true);
        // The stamp is clear, so a root would be checked. A child is not.
        objects.presences.get_mut(&child).unwrap().interest.busy = false;
        objects.presences.get_mut(&child).unwrap().pose.position = [10.0, 10.0, 25.0];
        consider_culling(&mut objects);
        assert!(feed.take_update().is_none());
    }

    fn login(frame: &TerrainFrame, agent: Uuid, pose: Presence) -> Presence {
        frame
            .post_login(agent, pose, Uuid::nil())
            .unwrap()
            .blocking_wait()
            .unwrap()
    }

    #[test]
    fn object_say_on_channel_zero_matches_the_pin() {
        let fields = include_str!("../../../fixtures/object-say/fields.txt");
        let say = include_bytes!("../../../fixtures/object-say/say.bin");
        let over = include_bytes!("../../../fixtures/object-say/over.bin");
        let split = include_bytes!("../../../fixtures/object-say/split.bin");
        let digest = include_str!("../../../fixtures/object-say/digest.sha256");
        let wire_text = include_str!("../../../fixtures/object-say/wire.txt");
        let wire_say = include_bytes!("../../../fixtures/object-say/wire-say.bin");
        let wire_empty = include_bytes!("../../../fixtures/object-say/wire-empty.bin");
        let wire_nul = include_bytes!("../../../fixtures/object-say/wire-nul.bin");
        let wire_over = include_bytes!("../../../fixtures/object-say/wire-over.bin");
        let wire_split = include_bytes!("../../../fixtures/object-say/wire-split.bin");
        let name = include_bytes!("../../../fixtures/object-say/name.bin");
        let name_empty = include_bytes!("../../../fixtures/object-say/name-empty.bin");
        let name_nul = include_bytes!("../../../fixtures/object-say/name-nul.bin");
        let name_long = include_bytes!("../../../fixtures/object-say/name-long.bin");
        let name_split = include_bytes!("../../../fixtures/object-say/name-split.bin");
        let wire_digest = include_str!("../../../fixtures/object-say/wire.sha256");
        let parsed = parse_say_fields(fields);
        assert_eq!(parsed.source_type, SOURCE_OBJECT);
        assert_eq!(parsed.chat_type, CHAT_SAY);
        assert_eq!(parsed.audible, AUDIBLE_FULLY);
        assert_eq!(parsed.max_bytes, OBJECT_SAY_BYTES);
        assert_eq!(parsed.other_channel, 0);
        assert_eq!(sha256_say(fields, say, over, split), digest.trim());
        assert_eq!(
            sha256_wire(
                wire_text,
                &[
                    wire_say, wire_empty, wire_nul, wire_over, wire_split, name, name_empty,
                    name_nul, name_long, name_split,
                ],
            ),
            wire_digest.trim()
        );

        let source = Uuid::from_u128(0x1111);
        let owner = Uuid::from_u128(0x2222);
        let child_id = Uuid::from_u128(0x1112);
        let child_owner = Uuid::from_u128(0x2223);
        let prim_at = [12.5, 40.0, 23.0];
        let mut root = crate::xml::blank_part();
        root.uuid = source;
        root.name = "Prim".to_owned();
        root.owner_id = owner;
        root.group_position = prim_at;
        root.offset = [3.0, 0.0, 0.0];
        let mut child = crate::xml::blank_part();
        child.uuid = child_id;
        child.name = "Child".to_owned();
        child.owner_id = child_owner;
        child.offset = [1.0, 0.0, 0.0];
        child.link_num = 2;
        let long_name = "a".repeat(300);
        let split_name = format!("{}é", "a".repeat(253));
        let groups = vec![
            crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            },
            named_group(0x1113, &long_name, owner, [3.0, 4.0, 5.0]),
            named_group(0x1114, "", owner, [6.0, 7.0, 8.0]),
            named_group(0x1115, "\0", owner, [9.0, 10.0, 11.0]),
            named_group(0x1116, &split_name, owner, [14.0, 15.0, 16.0]),
        ];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let viewer = Uuid::from_u128(0x3333);
        let seated = login(&frame, viewer, pose_at([1.0, 2.0, 3.0]));
        assert_ne!(seated.position, prim_at);

        let packet = frame
            .object_say(source, 0, "Script running")
            .unwrap()
            .unwrap();
        assert_eq!(packet.chat_data.source_type, parsed.source_type);
        assert_eq!(packet.chat_data.chat_type, parsed.chat_type);
        assert_eq!(packet.chat_data.audible, parsed.audible);
        assert_eq!(packet.chat_data.source_id, source);
        assert_eq!(packet.chat_data.owner_id, owner);
        assert_eq!(packet.chat_data.from_name, name);
        assert_eq!(packet.chat_data.position, Vec3::from_array(prim_at));
        assert_ne!(packet.chat_data.position, Vec3::from_array(seated.position));
        assert_eq!(packet.chat_data.message, wire_say);
        assert_eq!(say, b"Script running");
        assert_wire(&packet, prim_at);

        let child_packet = frame
            .object_say(child_id, 0, "Script running")
            .unwrap()
            .unwrap();
        assert_eq!(child_packet.chat_data.source_id, child_id);
        assert_eq!(child_packet.chat_data.owner_id, child_owner);
        assert_eq!(
            child_packet.chat_data.position,
            Vec3::from_array([13.5, 40.0, 23.0])
        );
        assert_eq!(child_packet.chat_data.message, wire_say);

        assert!(
            frame
                .object_say(source, 1, "Script running")
                .unwrap()
                .is_none()
        );
        assert!(
            frame
                .object_say(Uuid::from_u128(9), 0, "Script running")
                .unwrap()
                .is_none()
        );
        let again = frame
            .object_say(source, 0, "Script running")
            .unwrap()
            .unwrap();
        assert_eq!(again.chat_data.message, wire_say);

        assert!(
            frame
                .say_in_flight
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        );
        let busy = frame.object_say(source, 0, "Script running");
        assert!(matches!(busy, Err(TerrainError::SayInFlight)));
        frame.say_in_flight.store(false, Ordering::Release);

        let empty = frame.object_say(source, 0, "").unwrap().unwrap();
        assert_eq!(empty.chat_data.message, wire_empty);
        assert_wire(&empty, prim_at);

        let nul = frame.object_say(source, 0, "\0running").unwrap().unwrap();
        assert_eq!(nul.chat_data.message, wire_nul);

        let over_in = parsed.fill(parsed.over_len, parsed.over_byte);
        let over_packet = frame.object_say(source, 0, &over_in).unwrap().unwrap();
        assert_eq!(over_packet.chat_data.message, wire_over);
        assert_eq!(over.len(), OBJECT_SAY_BYTES);
        assert_wire(&over_packet, prim_at);

        let mut split_in = parsed.fill(parsed.split_prefix, parsed.split_byte);
        split_in.push_str(&parsed.split_char);
        let split_packet = frame.object_say(source, 0, &split_in).unwrap().unwrap();
        assert_eq!(split_packet.chat_data.message, wire_split);
        assert_eq!(split.len(), parsed.split_prefix);

        let long = frame
            .object_say(Uuid::from_u128(0x1113), 0, "Script running")
            .unwrap()
            .unwrap();
        assert_eq!(long.chat_data.from_name, name_long);
        let blank = frame
            .object_say(Uuid::from_u128(0x1114), 0, "Script running")
            .unwrap()
            .unwrap();
        assert_eq!(blank.chat_data.from_name, name_empty);
        let named_nul = frame
            .object_say(Uuid::from_u128(0x1115), 0, "Script running")
            .unwrap()
            .unwrap();
        assert_eq!(named_nul.chat_data.from_name, name_nul);
        let named_split = frame
            .object_say(Uuid::from_u128(0x1116), 0, "Script running")
            .unwrap()
            .unwrap();
        assert_eq!(named_split.chat_data.from_name, name_split);
    }

    fn named_group(id: u128, name: &str, owner: Uuid, position: [f32; 3]) -> crate::ObjectGroup {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(id);
        part.name = name.to_owned();
        part.owner_id = owner;
        part.group_position = position;
        crate::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }
    }

    fn assert_wire(packet: &ChatFromSimulator, position: [f32; 3]) {
        use ferroan_protocol::Msg;
        let mut writer = ferroan_protocol::Writer::new();
        packet.encode_body(&mut writer);
        let buf = &writer.buf;
        let name_len = buf[0] as usize;
        assert_eq!(name_len, packet.chat_data.from_name.len());
        assert_eq!(&buf[1..1 + name_len], packet.chat_data.from_name.as_slice());
        let fixed = 16 + 16 + 1 + 1 + 1;
        let pos_at = 1 + name_len + fixed;
        for (index, value) in position.iter().enumerate() {
            let start = pos_at + index * 4;
            assert_eq!(&buf[start..start + 4], &value.to_le_bytes());
        }
        let msg_at = pos_at + 12;
        let msg_len = u16::from_le_bytes([buf[msg_at], buf[msg_at + 1]]) as usize;
        assert_eq!(msg_len, packet.chat_data.message.len());
        assert_eq!(
            &buf[msg_at + 2..msg_at + 2 + msg_len],
            packet.chat_data.message.as_slice()
        );
        assert_eq!(buf.len(), msg_at + 2 + msg_len);
    }

    struct SayFields {
        source_type: u8,
        chat_type: u8,
        audible: u8,
        max_bytes: usize,
        other_channel: i32,
        over_len: usize,
        over_byte: u8,
        split_prefix: usize,
        split_byte: u8,
        split_char: String,
    }

    impl SayFields {
        fn fill(&self, len: usize, byte: u8) -> String {
            String::from_utf8(vec![byte; len]).unwrap()
        }
    }

    fn parse_say_fields(text: &str) -> SayFields {
        let mut source_type = None;
        let mut chat_type = None;
        let mut audible = None;
        let mut max_bytes = None;
        let mut other_channel = None;
        let mut over_len = None;
        let mut over_byte = None;
        let mut split_prefix = None;
        let mut split_byte = None;
        let mut split_char = None;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("source_type") => source_type = parts.next().and_then(|s| s.parse().ok()),
                Some("chat_type") => chat_type = parts.next().and_then(|s| s.parse().ok()),
                Some("audible") => audible = parts.next().and_then(|s| s.parse().ok()),
                Some("max_bytes") => max_bytes = parts.next().and_then(|s| s.parse().ok()),
                Some("other_channel") => other_channel = parts.next().and_then(|s| s.parse().ok()),
                Some("over") => {
                    over_len = parts.next().and_then(|s| s.parse().ok());
                    over_byte = parts.next().and_then(|s| u8::from_str_radix(s, 16).ok());
                }
                Some("split") => {
                    split_prefix = parts.next().and_then(|s| s.parse().ok());
                    split_byte = parts.next().and_then(|s| u8::from_str_radix(s, 16).ok());
                    split_char = parts.next().map(str::to_owned);
                }
                _ => {}
            }
        }
        SayFields {
            source_type: source_type.expect("source_type"),
            chat_type: chat_type.expect("chat_type"),
            audible: audible.expect("audible"),
            max_bytes: max_bytes.expect("max_bytes"),
            other_channel: other_channel.expect("other_channel"),
            over_len: over_len.expect("over"),
            over_byte: over_byte.expect("over byte"),
            split_prefix: split_prefix.expect("split"),
            split_byte: split_byte.expect("split byte"),
            split_char: split_char.expect("split char"),
        }
    }

    fn sha256_say(fields: &str, say: &[u8], over: &[u8], split: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(fields.as_bytes());
        hasher.update(say);
        hasher.update(over);
        hasher.update(split);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn sha256_wire(text: &str, files: &[&[u8]]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());
        for file in files {
            hasher.update(file);
        }
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn read(frame: &TerrainFrame, agent: Uuid) -> Presence {
        frame
            .presence(agent)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap()
    }

    fn motion(frame: &TerrainFrame, agent: Uuid) -> Motion {
        frame
            .motion(agent)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap()
    }

    fn no_physics() -> Pose {
        Pose {
            ready: false,
            last_count: 0,
            total_steps: 0,
            time_dilation_bits: 1.0f32.to_bits(),
            stock_box: None,
        }
    }

    fn frames(frame: &TerrainFrame) -> u64 {
        frame.frames().unwrap().blocking_wait().unwrap()
    }

    fn substep_counts() -> Vec<i64> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt/substeps.json");
        let text = std::fs::read_to_string(path).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        doc["sequence"]["counts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|count| count.as_i64().unwrap())
            .collect()
    }

    /// Ordinary startup does not place the drop box.
    #[test]
    fn an_ordinary_frame_leaves_the_stock_box_absent() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let pose = wait_for_physics_steps(&frame, 1);
        assert!(pose.stock_box.is_none());
    }

    /// The frame keeps the stock pose from the heartbeat reply and matches
    /// the Pin9 sample for that step. Dropping the field fails this test.
    #[test]
    fn the_frame_caches_the_recorded_stock_pose() {
        let heartbeat = f32::from_bits(0x3DBA_2E8C);
        let frame = TerrainFrame::start_stock_drop(heartbeat).unwrap();
        let started = std::time::Instant::now();
        let mut pose = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        while pose.stock_box.is_none() && started.elapsed() < std::time::Duration::from_secs(2) {
            std::thread::sleep(std::time::Duration::from_millis(20));
            pose = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        }
        let body = pose.stock_box.expect("frame dropped the stock box");
        let index = pose.total_steps - 1;
        assert!((0..11).contains(&index), "step {index}");
        let samples = std::fs::read_to_string(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/jolt-record/drop/samples.txt"),
        )
        .expect("samples");
        let line = samples
            .lines()
            .find(|line| line.starts_with(&format!("i={index} ")))
            .unwrap_or_else(|| panic!("sample {index}"));
        let bits = |key: &str| {
            let prefix = format!("{key}=");
            let word = line
                .split_whitespace()
                .find_map(|word| word.strip_prefix(&prefix))
                .unwrap_or_else(|| panic!("missing {key}"));
            u32::from_str_radix(word, 16).expect("hex")
        };
        assert_eq!(
            body.position_bits,
            [bits("px"), bits("py"), bits("pz")],
            "sample {index} position"
        );
        assert_eq!(
            body.velocity_bits,
            [bits("vx"), bits("vy"), bits("vz")],
            "sample {index} velocity"
        );
        assert_eq!(
            line.split_whitespace()
                .find_map(|word| word.strip_prefix("touching="))
                .unwrap_or(""),
            "0"
        );
    }

    fn wait_for_physics_steps(frame: &TerrainFrame, at_least: i64) -> Pose {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let pose = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
            if pose.total_steps >= at_least {
                return pose;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "frame reached {} steps",
                pose.total_steps
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_frame_steps_follow_the_substep_fixture() {
        let counts = substep_counts();
        let ticks = 12;
        let expected: i64 = counts.iter().take(ticks).sum();
        let frame = TerrainFrame::start_without_map().unwrap();
        let pose = wait_for_physics_steps(&frame, expected);
        let mut total = 0i64;
        let mut matched = None;
        for (index, count) in counts.iter().copied().enumerate() {
            total += count;
            if total == pose.total_steps {
                matched = Some((index, count));
                break;
            }
            if total > pose.total_steps {
                break;
            }
        }
        let (index, count) = matched.expect("total_steps left the fixture sequence");
        assert!(pose.ready);
        assert_eq!(pose.last_count, i32::try_from(count).unwrap());
        assert!(count == 4 || count == 5, "{count}");
        assert!(index + 1 >= ticks, "saw only {} ticks", index + 1);
    }

    /// The engine layout the shipped ini gives a region: Phlox the default,
    /// both engines loaded (`RegionServerDefaults.ini` at the pin), and no
    /// saved state, as a Ferroan region keeps none.
    fn shipped_layout() -> EngineLayout {
        EngineLayout::from_region("InWorldz.Phlox", true, true)
    }

    /// The routing the frame rez tests hand the script thread: no owning
    /// object, no saved choice, and a Phlox-default region with both engines
    /// loaded and no saved state.
    fn test_routing() -> RezRouting {
        RezRouting {
            object: 0,
            flags: 0,
            layout: ferroan_scripting::EngineLayout::new("InWorldz.Phlox"),
        }
    }

    /// A source past `script.chunk-bytes` and a rez past
    /// `script.rez-requests` are answered at once with the refusal, and
    /// neither reaches the frame. A rez the frame took frees its slot.
    #[test]
    fn a_long_or_backlogged_rez_is_refused_before_the_frame() {
        let lsl = include_bytes!("../../../fixtures/script-default/lsl.txt");
        let frame = TerrainFrame::start_without_map().unwrap();
        let long = vec![b' '; ferroan_scripting::CHUNK_BYTES as usize + 1];
        let refused = frame
            .rez_script(1, &long, true, test_routing())
            .unwrap()
            .blocking_wait();
        assert!(matches!(
            refused.unwrap(),
            Err(RezError::Exec(ExecError::Chunk))
        ));
        assert_eq!(frame.rez_waiting.load(Ordering::Acquire), 0);

        // Hold the frame so accepted rezzes wait in its request channel.
        let stalled = frame.stall(Duration::from_millis(400)).unwrap();
        let waiting: Vec<_> = (1..=3)
            .map(|id| frame.rez_script(id, lsl, true, test_routing()).unwrap())
            .collect();
        assert_eq!(frame.rez_waiting.load(Ordering::Acquire), 3);
        frame
            .rez_waiting
            .fetch_add(REZ_REQUESTS - 3, Ordering::AcqRel);
        let full = frame
            .rez_script(99, lsl, true, test_routing())
            .unwrap()
            .blocking_wait();
        assert!(matches!(
            full.unwrap(),
            Err(RezError::Exec(ExecError::Backlog))
        ));
        frame
            .rez_waiting
            .fetch_sub(REZ_REQUESTS - 3, Ordering::AcqRel);
        stalled.blocking_wait().unwrap();
        for answer in waiting {
            assert_eq!(
                answer.blocking_wait().unwrap().unwrap().message,
                b"Script running"
            );
        }
        assert_eq!(frame.rez_waiting.load(Ordering::Acquire), 0);
    }

    /// One loaded prim's LSL item at a fresh region start. The running item
    /// is started: `state_entry` runs, then `changed(CHANGED_REGION_START)`,
    /// and there is no `on_rez`. The stopped item is not started. A denied
    /// parcel pauses the item with its events queued. A second fresh start
    /// of a held item is refused: the pin registers one interpreter per
    /// item id. An empty source is the pin's missing asset, and an oversize
    /// source is refused before the frame, uncopied.
    #[test]
    fn a_fresh_region_start_starts_the_running_item_only() {
        let source = b"default { state_entry() { llSay(0, \"entered\"); } changed(integer change) { llSay(1, (string)change); } }";
        let part_id = Uuid::from_u128(31);
        let mut part = crate::xml::blank_part();
        part.uuid = part_id;
        part.owner_id = Uuid::from_u128(32);
        let mut running = crate::xml::blank_item(1);
        running.item_id = Uuid::from_u128(33);
        running.inv_type = INV_TYPE_LSL;
        running.running = true;
        let mut paused = crate::xml::blank_item(1);
        paused.item_id = Uuid::from_u128(35);
        paused.inv_type = INV_TYPE_LSL;
        paused.running = true;
        let mut stopped = crate::xml::blank_item(1);
        stopped.item_id = Uuid::from_u128(34);
        stopped.inv_type = INV_TYPE_LSL;
        stopped.running = false;
        part.items.push(running);
        part.items.push(paused);
        part.items.push(stopped);
        let frame = TerrainFrame::with_objects(
            None,
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
        )
        .unwrap();
        let item = |id: u128| RegionScriptItem {
            item_id: Uuid::from_u128(id),
            part_id,
            asset_id: Uuid::nil(),
        };

        let started = frame
            .start_region_script(item(33), source, true, Box::new(|_| {}), shipped_layout())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(
            started,
            RegionScriptOutcome::Started {
                ran_state_entry: true,
                ran_changed: true,
                says: vec![
                    HostSay {
                        channel: 0,
                        message: b"entered".to_vec(),
                    },
                    HostSay {
                        channel: 1,
                        message: b"1024".to_vec(),
                    },
                ],
                says_truncated: false,
                sleep: 0.0,
                finished: true,
            }
        );

        let stopped_outcome = frame
            .start_region_script(item(34), source, true, Box::new(|_| {}), shipped_layout())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(stopped_outcome, RegionScriptOutcome::Stopped);

        // The item is already held on the script thread from the start
        // above: the pin registers one interpreter per item id, so a second
        // fresh start of the same item is refused.
        let again = frame
            .start_region_script(item(33), source, true, Box::new(|_| {}), shipped_layout())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(matches!(again, RegionScriptOutcome::Refused(_)));

        let paused = frame
            .start_region_script(item(35), source, false, Box::new(|_| {}), shipped_layout())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(
            paused,
            RegionScriptOutcome::Paused {
                queued_state_entry: true,
                queued_changed: true,
            }
        );

        let missing = frame
            .start_region_script(item(33), b"", true, Box::new(|_| {}), shipped_layout())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(missing, RegionScriptOutcome::MissingAsset);

        let long = vec![b' '; ferroan_scripting::CHUNK_BYTES as usize + 1];
        let refused = frame
            .start_region_script(item(33), &long, true, Box::new(|_| {}), shipped_layout())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(matches!(refused, RegionScriptOutcome::Refused(_)));
    }

    /// An item whose state has no `changed()` runs `state_entry` alone, and
    /// an item the frame no longer stores is not started.
    #[test]
    fn a_region_start_without_changed_runs_state_entry_alone() {
        let source = b"default { state_entry() { llSay(0, \"entered\"); } }";
        let part_id = Uuid::from_u128(41);
        let mut part = crate::xml::blank_part();
        part.uuid = part_id;
        part.owner_id = Uuid::from_u128(42);
        let mut item_row = crate::xml::blank_item(1);
        item_row.item_id = Uuid::from_u128(43);
        item_row.inv_type = INV_TYPE_LSL;
        item_row.running = true;
        part.items.push(item_row);
        let frame = TerrainFrame::with_objects(
            None,
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
        )
        .unwrap();
        let started = frame
            .start_region_script(
                RegionScriptItem {
                    item_id: Uuid::from_u128(43),
                    part_id,
                    asset_id: Uuid::nil(),
                },
                source,
                true,
                Box::new(|_| {}),
                shipped_layout(),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(
            started,
            RegionScriptOutcome::Started {
                ran_state_entry: true,
                ran_changed: false,
                says: vec![HostSay {
                    channel: 0,
                    message: b"entered".to_vec(),
                }],
                says_truncated: false,
                sleep: 0.0,
                finished: true,
            }
        );

        // The item is gone from the stored part: the pin's lookup finds
        // nothing, and the frame does not start it.
        let gone = frame
            .start_region_script(
                RegionScriptItem {
                    item_id: Uuid::from_u128(99),
                    part_id,
                    asset_id: Uuid::nil(),
                },
                source,
                true,
                Box::new(|_| {}),
                shipped_layout(),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(gone, RegionScriptOutcome::Stopped);
    }

    /// One stored running LSL item in a frame opened on `ini`, the region's
    /// own ini as `ferroan-region` passes it, then the item's region start
    /// with `source` and every note the script thread hands the sink.
    fn region_start_on_ini(
        ini: &str,
        source: &[u8],
    ) -> (RegionScriptOutcome, Vec<ferroan_scripting::RegionNote>) {
        let part_id = Uuid::from_u128(0x4180_0051);
        let item_id = Uuid::from_u128(0x4180_0053);
        let mut part = crate::xml::blank_part();
        part.uuid = part_id;
        let mut item_row = crate::xml::blank_item(1);
        item_row.item_id = item_id;
        item_row.inv_type = INV_TYPE_LSL;
        item_row.running = true;
        part.items.push(item_row);
        let frame = TerrainFrame::with_object_settings(
            None,
            None,
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            ferroan_config::Config::parse(ini).unwrap(),
        )
        .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let outcome = frame
            .start_region_script(
                RegionScriptItem {
                    item_id,
                    part_id,
                    asset_id: Uuid::nil(),
                },
                source,
                true,
                Box::new(move |note| {
                    let _ = tx.send(note);
                }),
                shipped_layout(),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        let mut notes = Vec::new();
        while let Ok(note) = rx.recv_timeout(Duration::from_millis(500)) {
            notes.push(note);
        }
        (outcome, notes)
    }

    /// The region's `[OSSL] AllowOSFunctions = false` reaches the scripts
    /// through the frame's own startup, not a test call (Q418): an `os*`
    /// call in a region start stops the script with the pin's text, the one
    /// `fixtures/script-oracle/ossl.txt` recorded from Phlox at the pin, and
    /// the start is refused with it. With the switch on, the same script
    /// runs past the call.
    #[test]
    fn the_region_ini_gate_stops_os_calls_in_a_region_start() {
        let source = include_bytes!("../../../fixtures/script-oracle/ossl-disabled.lsl");
        let recorded = include_str!("../../../fixtures/script-oracle/ossl.txt");
        let stop = recorded
            .lines()
            .find_map(|line| line.split_once(" terminated=").map(|(_, text)| text))
            .expect("the recording holds the stop");
        assert_eq!(
            stop,
            "OSSL Permission Error: All unsafe OSSL funtions disabled"
        );

        let (outcome, notes) = region_start_on_ini(
            "[Startup]\nphysics = Jolt\n[OSSL]\nAllowOSFunctions = false\n",
            source,
        );
        assert_eq!(outcome, RegionScriptOutcome::Refused(stop.to_owned()));
        assert!(
            matches!(
                notes.last(),
                Some(ferroan_scripting::RegionNote::Killed { message }) if message == stop
            ),
            "the last note is not the pin's stop: {notes:?}"
        );

        let (outcome, notes) = region_start_on_ini(
            "[Startup]\nphysics = Jolt\n[OSSL]\nAllowOSFunctions = true\n",
            source,
        );
        assert!(
            matches!(outcome, RegionScriptOutcome::Started { .. }),
            "{outcome:?}"
        );
        assert!(
            !notes
                .iter()
                .any(|note| matches!(note, ferroan_scripting::RegionNote::Killed { .. })),
            "the open gate stopped the script: {notes:?}"
        );
    }

    /// A master switch that is neither `true` nor `false` fails the frame's
    /// start, as the pin's `PhloxEngine.Initialise` throws and the region
    /// does not start.
    #[test]
    fn an_unreadable_ossl_switch_fails_the_frame_start() {
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[OSSL]\nAllowOSFunctions = yes\n",
        )
        .unwrap();
        let started = TerrainFrame::with_object_settings(
            None,
            None,
            Arc::default(),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            config,
        );
        assert!(
            matches!(started, Err(TerrainError::Ossl(_))),
            "the frame started with an unreadable OSSL switch"
        );
    }

    /// The live continuation: a start that sleeps is answered at once, and
    /// the script thread's own scheduler loop resumes it with no further
    /// frame request, handing each drive's says to the sink once, the start
    /// drive's first.
    #[test]
    fn a_sleeping_region_start_is_driven_on_by_the_script_thread() {
        let source =
            b"default { state_entry() { llSay(0, \"a\"); llSleep(0.02); llSay(0, \"b\"); } }";
        let part_id = Uuid::from_u128(51);
        let mut part = crate::xml::blank_part();
        part.uuid = part_id;
        let mut item_row = crate::xml::blank_item(1);
        item_row.item_id = Uuid::from_u128(53);
        item_row.inv_type = INV_TYPE_LSL;
        item_row.running = true;
        part.items.push(item_row);
        let frame = TerrainFrame::with_objects(
            None,
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
        )
        .unwrap();
        let (tx, notes) = std::sync::mpsc::channel();
        let started = frame
            .start_region_script(
                RegionScriptItem {
                    item_id: Uuid::from_u128(53),
                    part_id,
                    asset_id: Uuid::nil(),
                },
                source,
                true,
                Box::new(move |note| {
                    let _ = tx.send(note);
                }),
                shipped_layout(),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(matches!(
            started,
            RegionScriptOutcome::Started {
                finished: false,
                ..
            }
        ));
        let mut said = Vec::new();
        while said.len() < 2 {
            match notes.recv_timeout(Duration::from_secs(20)).unwrap() {
                ferroan_scripting::RegionNote::Says(says) => said.extend(says),
                // The ran-event trace (P4.6): this test carries the says.
                ferroan_scripting::RegionNote::Ran(_) => {}
                ferroan_scripting::RegionNote::Fault(fault) => panic!("{fault}"),
                ferroan_scripting::RegionNote::Killed { message } => {
                    panic!("the script was killed: {message}")
                }
            }
        }
        assert_eq!(
            said,
            vec![
                HostSay {
                    channel: 0,
                    message: b"a".to_vec(),
                },
                HostSay {
                    channel: 0,
                    message: b"b".to_vec(),
                },
            ]
        );
        // The resume drive completed the handler, and its ran-event trace
        // (P4.6) may follow the says; the says are what this test carries.
        // Only the trace is tolerated here — a stray note in the window is
        // a failure, as thread.rs's assert_quiet and region_trace.rs's
        // says_then_settle make it; the old `if let` swallowed a note that
        // was not the trace.
        loop {
            match notes.recv_timeout(Duration::from_millis(100)) {
                Ok(ferroan_scripting::RegionNote::Ran(_)) => {}
                Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
                Err(_) => break,
            }
        }
    }

    /// The script-start API answers a YEngine-routed compile failure with
    /// the refusal: the script is not started, and the answer names the
    /// object, the item and the reason (D125, Q294). The region's fresh
    /// start makes the same refusal; see
    /// `a_yengine_routed_loaded_item_is_refused_at_the_region_start`.
    #[test]
    fn a_yengine_routed_compile_failure_is_refused_on_the_rez_path() {
        let frame = TerrainFrame::start_without_map().unwrap();
        // The header routes the script to YEngine on a Phlox-default region;
        // the yoption body is what only YEngine can compile, so the LSL
        // compiler refuses it.
        let source = b"//YEngine:\nyoption arrays\ninteger x = 1;\n";
        let routing = RezRouting {
            object: 5,
            flags: 0,
            layout: ferroan_scripting::EngineLayout::new("InWorldz.Phlox"),
        };
        let answer = frame
            .rez_script(6, source, true, routing)
            .unwrap()
            .blocking_wait();
        match answer.unwrap() {
            Err(RezError::Refused(refusal)) => {
                assert_eq!(refusal.route, ferroan_scripting::YENGINE_ONLY_ROUTE);
                assert!(refusal.message.contains("object=5"));
                assert!(refusal.message.contains("item=6"));
                assert!(refusal.message.contains("reason="));
            }
            other => panic!("expected the refusal, got {other:?}"),
        }
        // The script is not started: it is not counted.
        assert!(!frame.derez_script(6).unwrap().blocking_wait().unwrap());
    }

    /// One stored part holding LSL items with the given ids and flags, all
    /// running, on a frame with no map.
    fn frame_with_items(part_id: Uuid, items: &[(u128, u32)]) -> TerrainFrame {
        let mut part = crate::xml::blank_part();
        part.uuid = part_id;
        for (id, flags) in items {
            let mut row = crate::xml::blank_item(1);
            row.item_id = Uuid::from_u128(*id);
            row.inv_type = INV_TYPE_LSL;
            row.running = true;
            row.flags = *flags;
            part.items.push(row);
        }
        TerrainFrame::with_objects(
            None,
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
        )
        .unwrap()
    }

    /// The production start path refuses a loaded item only YEngine can
    /// compile (D125, P4.29): the region routes it to YEngine and the
    /// compile refuses it, so the answer is the refusal naming the part, the
    /// item and the reason under `script.yengine-only`, and the script is
    /// neither started nor held. Each of the routes a Ferroan region can
    /// reach is driven: the `//YEngine:` header, the engine choice saved in
    /// the item's flags (`ScriptEngineChoices` code 1 in bits 25 to 27), and
    /// a YEngine default engine. A compile failure the region routes to
    /// Phlox stays an ordinary refusal with no report.
    #[test]
    fn a_yengine_routed_loaded_item_is_refused_at_the_region_start() {
        let part_id = Uuid::from_u128(61);
        // Saved choice YEngine: `ScriptEngineChoices` code 1 at bit 25.
        let yengine_choice = 1u32 << 25;
        let frame = frame_with_items(part_id, &[(62, 0), (63, yengine_choice), (64, 0), (65, 0)]);
        let item = |id: u128| RegionScriptItem {
            item_id: Uuid::from_u128(id),
            part_id,
            asset_id: Uuid::nil(),
        };
        // The yoption body is what only YEngine compiles; the LSL compiler
        // refuses it.
        let headed = b"//YEngine:\nyoption arrays\ninteger x = 1;\ndefault { state_entry() { } }\n";
        let plain = b"yoption arrays\ninteger x = 1;\ndefault { state_entry() { } }\n";
        let start = |id: u128, source: &[u8], layout: EngineLayout| {
            frame
                .start_region_script(item(id), source, true, Box::new(|_| {}), layout)
                .unwrap()
                .blocking_wait()
                .unwrap()
        };
        let refused = |outcome: RegionScriptOutcome, id: u128| match outcome {
            RegionScriptOutcome::YEngineOnly(refusal) => {
                assert_eq!(refusal.route, ferroan_scripting::YENGINE_ONLY_ROUTE);
                assert!(
                    refusal.message.contains(&format!("object={part_id}")),
                    "{}",
                    refusal.message
                );
                assert!(
                    refusal
                        .message
                        .contains(&format!("item={}", Uuid::from_u128(id))),
                    "{}",
                    refusal.message
                );
                assert!(refusal.message.contains("reason="), "{}", refusal.message);
                // The compiler's diagnostic spans lines; the report is one.
                assert!(
                    !refusal.message.chars().any(char::is_control),
                    "{}",
                    refusal.message
                );
            }
            other => panic!("expected the YEngine-only refusal, got {other:?}"),
        };

        // The header routes it on the shipped Phlox-default layout.
        refused(start(62, headed, shipped_layout()), 62);
        // The saved choice routes it with no header.
        refused(start(63, plain, shipped_layout()), 63);
        // A YEngine default routes it with neither.
        refused(
            start(64, plain, EngineLayout::from_region("YEngine", true, true)),
            64,
        );
        // A header for YEngine when the region does not load YEngine falls
        // through to the Phlox default: an ordinary refusal.
        let unloaded = start(
            65,
            headed,
            EngineLayout::from_region("InWorldz.Phlox", false, true),
        );
        assert!(
            matches!(unloaded, RegionScriptOutcome::Refused(_)),
            "{unloaded:?}"
        );

        // Nothing was held: the same items start once given a source the
        // compiler takes, which a held item would refuse as already held.
        let good = b"default { state_entry() { llSay(0, \"ok\"); } }";
        for id in [62, 63, 64, 65] {
            let outcome = start(id, good, shipped_layout());
            assert!(
                matches!(outcome, RegionScriptOutcome::Started { .. }),
                "item {id}: {outcome:?}"
            );
        }
    }

    #[test]
    fn a_zero_step_rate_takes_one_step_on_each_frame_tick() {
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .unwrap();
        let frame = TerrainFrame::with_object_settings(
            None,
            None,
            std::sync::Arc::default(),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            config,
        )
        .unwrap();
        let pose = wait_for_physics_steps(&frame, 4);
        assert!(pose.ready);
        assert_eq!(pose.last_count, 1);
        assert!(pose.total_steps >= 4);
    }

    fn places(frame: &TerrainFrame, agents: &[Uuid]) -> HashMap<Uuid, [f32; 3]> {
        frame
            .chat_positions(agents)
            .unwrap()
            .blocking_wait()
            .unwrap()
    }

    /// An arrival that has a record. The posted pose is never used.
    /// The plane the Pin9 presence sent for one step of the file oracle's
    /// `checkCameraCollision` case.
    fn oracle_camera_plane(step: &str) -> [u32; 4] {
        let text = include_str!("../../../fixtures/jolt-file/camera/rays.txt");
        let head = format!("check {step} ");
        let mut lines = text.lines().skip_while(|line| !line.starts_with(&head));
        assert!(lines.next().is_some(), "{step}");
        let plane = lines
            .take_while(|line| !line.starts_with("check "))
            .find_map(|line| line.strip_prefix("check_plane "))
            .expect("plane");
        let bits: Vec<u32> = plane
            .split(' ')
            .map(|t| u32::from_str_radix(t, 16).unwrap())
            .collect();
        bits.try_into().unwrap()
    }

    fn next_camera_plane(feed: &ViewerFeed) -> [f32; 4] {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            for packet in feed.take_avatar_packets(64) {
                if let AvatarPacket::CameraConstraint(plane) = packet {
                    return plane;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no camera plane arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A restored one-metre box: square profile, straight path, no cuts.
    fn box_group(id: u128, owner: Uuid, position: [f32; 3]) -> crate::ObjectGroup {
        let mut group = named_group(id, "Wall", owner, position);
        let shape = &mut group.parts[0].shape;
        shape.scale = [1.0, 1.0, 1.0];
        shape.profile_curve = 1;
        shape.path_curve = 16;
        shape.path_scale_x = 100;
        shape.path_scale_y = 100;
        group
    }

    fn camera_update(now: u64, sequence: u32, camera: [f32; 3]) -> MotionUpdate {
        let mut update = walking_update(now, sequence, 0);
        update.camera_center = camera;
        update
    }

    /// Q156: a viewer that puts its camera behind a restored solid prim gets
    /// the prim's plane from a real cast on the physics worker, then the
    /// reset once its camera is clear. Nothing but the region's own restore
    /// puts the box in the worker's scene. The update goes through
    /// `agent_update`, the ray through `Physics::camera_ray` and the
    /// heartbeat, and the plane through the viewer's feed. The planes are the
    /// ones the Pin9 presence sent for the same position and cameras. Once
    /// the owner deletes the box, the same camera is clear.
    #[test]
    fn a_camera_behind_a_solid_prim_gets_its_plane_then_the_reset() {
        let agent = Uuid::from_u128(0x5158);
        let groups = vec![box_group(0x5157, agent, [126.0, 128.0, 26.0])];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let wall = frame.stored_groups()[0].parts[0].local_id;
        let (_, feed, _) = attach(&frame, agent);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        let now = clock_ms(Instant::now());
        frame
            .agent_update(agent, camera_update(now, 1, [124.0, 128.0, 26.0]))
            .unwrap();
        let hit = next_camera_plane(&feed).map(f32::to_bits);
        assert_eq!(hit, oracle_camera_plane("behind"));
        frame
            .agent_update(agent, camera_update(now + 50, 2, [128.0, 124.0, 26.0]))
            .unwrap();
        let reset = next_camera_plane(&feed).map(f32::to_bits);
        assert_eq!(reset, oracle_camera_plane("clear"));
        // Back behind the wall: the plane comes back.
        frame
            .agent_update(agent, camera_update(now + 100, 3, [124.0, 128.0, 26.0]))
            .unwrap();
        assert_eq!(next_camera_plane(&feed).map(f32::to_bits), hit);
        // Deleted: a camera the wall would still block is clear.
        frame.derez_delete(agent, Uuid::nil(), vec![wall]).unwrap();
        frame
            .agent_update(agent, camera_update(now + 150, 4, [124.0, 127.5, 26.0]))
            .unwrap();
        assert_eq!(next_camera_plane(&feed).map(f32::to_bits), reset);
    }

    /// Q156: with physics off the worker keeps a viewer's camera ray, and the
    /// first heartbeat after physics comes back casts it.
    #[test]
    fn a_camera_ray_queued_while_physics_is_off_runs_on_resume() {
        let agent = Uuid::from_u128(0x5159);
        let groups = vec![box_group(0x515A, agent, [126.0, 128.0, 26.0])];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let (_, feed, _) = attach(&frame, agent);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        assert!(!frame.set_physics("false").unwrap().blocking_wait().unwrap());
        let now = clock_ms(Instant::now());
        frame
            .agent_update(agent, camera_update(now, 1, [124.0, 128.0, 26.0]))
            .unwrap();
        // Several frames pass with no plane.
        let start = frames(&frame);
        while frames(&frame) < start + 4 {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !feed
                .take_avatar_packets(64)
                .into_iter()
                .any(|packet| matches!(packet, AvatarPacket::CameraConstraint(_)))
        );
        assert!(frame.set_physics("true").unwrap().blocking_wait().unwrap());
        assert_eq!(
            next_camera_plane(&feed).map(f32::to_bits),
            oracle_camera_plane("behind")
        );
    }

    /// Q156: with physics off, 320 viewers that each cast one ray and left
    /// leave the frame holding no more replies than the worker can queue.
    /// The worker answers the rest with a miss at once, and the frame takes
    /// those answers now. The queued rays are still cast on the next
    /// heartbeat.
    #[test]
    fn departed_viewers_leave_at_most_the_backlog_of_camera_replies() {
        let physics = Physics::for_frame(FRAME_TIME).unwrap();
        let mut scene = bare_scene();
        scene.physics_enabled = false;
        let ray = ferroan_physics::CameraRay {
            origin: [128.0, 128.0, 26.0],
            direction: [-1.0, 0.0, 0.0],
            length: 5.0,
        };
        for viewer in 0..320u32 {
            let agent = Uuid::from_u128(0x5200 + u128::from(viewer));
            scene.camera_out.push((agent, viewer + 1, ray));
            submit_camera_rays(&physics, &mut scene);
        }
        assert_eq!(
            scene.camera_waiting.len(),
            ferroan_physics::CAMERA_RAY_BACKLOG
        );
        // More arrivals while still paused do not grow it.
        for viewer in 320..400u32 {
            let agent = Uuid::from_u128(0x5200 + u128::from(viewer));
            scene.camera_out.push((agent, viewer + 1, ray));
        }
        submit_camera_rays(&physics, &mut scene);
        assert_eq!(
            scene.camera_waiting.len(),
            ferroan_physics::CAMERA_RAY_BACKLOG
        );
        physics.heartbeat(f64::from(FRAME_TIME)).unwrap();
        deliver_camera_replies(&mut scene);
        assert!(scene.camera_waiting.is_empty());
    }

    /// Q156: a physical box restored at Z 40 falls on the worker, and an
    /// edit to its description does not put it back. The edit does not touch
    /// the actor in Pin9 (`SceneObjectPart.cs` 1152–1157), so its parts make
    /// the same bodies and the frame keeps them: after twelve heartbeats at
    /// one step each, the edit and its sync, a ray down onto the box meets
    /// its top face where Pin9's camera met it, and the ray at the restore
    /// height misses (`fixtures/jolt-record/camera-fall.txt`).
    #[test]
    fn a_description_edit_leaves_a_falling_body_where_it_fell() {
        let text = include_str!("../../../fixtures/jolt-record/camera-fall.txt");
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .unwrap();
        // The recording's heartbeat, 1/11 s, not the frame's 0.0909.
        let physics = Physics::start(&config, 1.0 / 11.0).unwrap();
        let cells = REGION_SIZE[0] as usize * REGION_SIZE[1] as usize;
        physics.set_scene_terrain(&vec![25.0; cells]).unwrap();
        let mut group = box_group(0x5160, Uuid::from_u128(0x5161), [128.5, 64.5, 40.0]);
        group.parts[0].flags |= 1; // PrimFlags.Physics
        let mut scene = object_scene(
            vec![group],
            crate::culling::CullSettings {
                enabled: false,
                interval_ms: 5000.0,
                distance: 32.0,
                region_x: 256,
                region_y: 256,
                viewer_cache: true,
            },
        );
        sync_prim_bodies(&physics, &mut scene, true);
        let root = scene.objects.physics_roots()[0];
        for _ in 0..12 {
            physics.heartbeat(1.0 / 11.0).unwrap();
        }
        assert!(
            scene
                .objects
                .set_text(root, None, Some("edited".to_owned()))
        );
        // The edit marks the root, and the sync finds its bodies unchanged.
        sync_prim_bodies(&physics, &mut scene, false);
        assert!(scene.objects.take_physics_dirty().is_empty());
        let ray = |name: &str| {
            let t: Vec<&str> = text
                .lines()
                .find(|line| line.starts_with(&format!("ray {name} ")))
                .unwrap()
                .split(' ')
                .collect();
            let bits = |s: &str| f32::from_bits(u32::from_str_radix(s, 16).unwrap());
            ferroan_physics::CameraRay {
                origin: [bits(t[3]), bits(t[4]), bits(t[5])],
                direction: [bits(t[7]), bits(t[8]), bits(t[9])],
                length: bits(t[11]),
            }
        };
        let restore = physics.camera_ray(ray("restore"));
        let top = physics.camera_ray(ray("top"));
        physics.heartbeat(1.0 / 11.0).unwrap();
        assert!(
            !restore.try_recv().unwrap().hit,
            "the box left its restore height"
        );
        let top = top.try_recv().unwrap();
        let want: Vec<u32> = text
            .lines()
            .find_map(|line| line.strip_prefix("reply top hit 1 pos "))
            .unwrap()
            .split(' ')
            .take(3)
            .map(|s| u32::from_str_radix(s, 16).unwrap())
            .collect();
        assert_eq!(top.position_bits.to_vec(), want, "Pin9's fallen top face");
        assert_eq!(top.id, root);
    }

    /// Q137: the frame's routing decision. `sync_prim_bodies` compares each root
    /// against the parts it placed last and sends a root whose parts changed only
    /// their size or shape to `Physics::recook_scene_prims`, so the body the worker
    /// holds is not lost (`JoltPrim.Size` and `Shape` 1141–1168, `Rebuild`
    /// 960–984). `shape_only` is that comparison, and a part's own shape is the one
    /// field a re-cook may change: a pose, a material, a parent or a part count
    /// takes the remove-and-place path, where the body is new anyway.
    #[test]
    fn only_a_shape_change_is_the_one_the_worker_recooks() {
        let mut group = box_group(0x5170, Uuid::from_u128(0x5171), [128.5, 64.5, 40.0]);
        group.parts[0].flags |= 1; // PrimFlags.Physics
        let scene = object_scene(
            vec![group],
            crate::culling::CullSettings {
                enabled: false,
                interval_ms: 5000.0,
                distance: 32.0,
                region_x: 256,
                region_y: 256,
                viewer_cache: true,
            },
        );
        let root = scene.objects.physics_roots()[0];
        let was = scene.objects.physics_prims(root);
        assert_eq!(was.len(), 1, "the group is one part");

        // The same part at the same pose and the same material with a different
        // shape: the size a resize leaves behind.
        let mut now = was.clone();
        now[0].shape = ferroan_physics::ScenePrimShape::Bounds {
            half: [0.5, 0.5, 0.25],
        };
        assert!(
            super::shape_only(&was, &now),
            "a size change is not a re-cook"
        );

        // Nothing changed is not a re-cook either.
        assert!(
            !super::shape_only(&was, &was),
            "an unchanged part is not a re-cook"
        );

        // A pose, a material, a parent and a part count all take the
        // remove-and-place path instead.
        let mut moved = was.clone();
        moved[0].position = [129.5, 64.5, 40.0];
        assert!(!super::shape_only(&was, &moved), "a move is shape-only");
        let mut rubbed = was.clone();
        rubbed[0].friction = 0.9;
        assert!(
            !super::shape_only(&was, &rubbed),
            "a material is shape-only"
        );
        let mut parented = was.clone();
        parented[0].link_root = root + 1;
        assert!(
            !super::shape_only(&was, &parented),
            "a parent is shape-only"
        );
        let mut dropped = was.clone();
        dropped.pop();
        assert!(
            !super::shape_only(&was, &dropped),
            "a lost part is shape-only"
        );

        // A pose and a shape together is not shape-only: the body would be
        // replaced, and a re-cook would keep the pose the part was placed at.
        let mut both = now;
        both[0].position = [129.5, 64.5, 40.0];
        assert!(
            !super::shape_only(&was, &both),
            "a move and a resize are shape-only"
        );
    }

    /// Q137: the frame's re-cook branch, driven from the wire rather than from
    /// the predicate. A viewer's `MultipleObjectUpdate` scale block reaches
    /// `StoredObjects::apply_change` — `ClientChangeObject` and `doChangeObject`,
    /// the one caller `HandleMultipleObjUpdate` has — which stamps the root
    /// physics-dirty (`stamp_changed`), and the next hand-off compares it against
    /// the parts the worker holds and, only their size having changed, sends it to
    /// `Physics::recook_scene_prims` instead of removing the bodies and placing
    /// new ones.
    ///
    /// The observation is the box's own, on the Q156 drop twelve heartbeats into
    /// its fall: the fixture's `restore` ray, horizontal at the restore height,
    /// misses while the body is where the fall left it, and the fixture's `top`
    /// ray meets the top face. A re-cook keeps the body, its transform and its
    /// handle and swaps the smaller shape onto it, so the top face drops by the
    /// quarter metre the halved Z takes off and `restore` still misses. A remove
    /// and a place would put a new body back at the pose the stored part still
    /// carries — the restore height, because the scene never learns the body
    /// fell — and `restore` would hit. The last edit is a position block, which is
    /// not shape-only and does take the remove-and-place path, so the same ray
    /// that missed above hits after it.
    ///
    /// The rays witness the transform's coarse side, and every recorded re-cook
    /// case is static — `resize-cells.txt` reads back a velocity the recording
    /// never changes — so the motion half of the promise needs this test's own
    /// moving body. It is given a pure yaw spin about the vertical axis the
    /// `top` ray runs down, which leaves every ray's geometry untouched, and
    /// the actor readout — `scene_prim_state`, the pin's `JoltPrim` getters at
    /// 1046–1075, 1571–1573 and 1594–1596 — requires the pose, the velocity
    /// and the spin to be the same words they were before the edit. One more
    /// heartbeat then has to find the body still falling from the pose the
    /// resize left with the velocity it carried before: a re-cook that reset
    /// the linear velocity, put the body into its hold or zeroed the saved
    /// angular motion would stop that fall or change those words.
    #[test]
    fn a_scale_edit_recooks_the_body_the_fall_left() {
        let text = include_str!("../../../fixtures/jolt-record/camera-fall.txt");
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .unwrap();
        // The recording's heartbeat, 1/11 s, not the frame's 0.0909.
        let physics = Physics::start(&config, 1.0 / 11.0).unwrap();
        let cells = REGION_SIZE[0] as usize * REGION_SIZE[1] as usize;
        physics.set_scene_terrain(&vec![25.0; cells]).unwrap();
        let mut group = box_group(0x5170, Uuid::from_u128(0x5171), [128.5, 64.5, 40.0]);
        group.parts[0].flags |= 1; // PrimFlags.Physics
        let mut scene = object_scene(
            vec![group],
            crate::culling::CullSettings {
                enabled: false,
                interval_ms: 5000.0,
                distance: 32.0,
                region_x: 256,
                region_y: 256,
                viewer_cache: true,
            },
        );
        sync_prim_bodies(&physics, &mut scene, true);
        let root = scene.objects.physics_roots()[0];
        for _ in 0..12 {
            physics.heartbeat(1.0 / 11.0).unwrap();
        }

        // The resize recording's filter, with the terrain out of it, so a ray
        // answers on the box and not on the ground under it.
        let resize = include_str!("../../../fixtures/jolt-record/resize-cells.txt");
        let filter: u32 = resize
            .lines()
            .find_map(|line| line.strip_prefix("filter "))
            .and_then(|value| value.trim().parse().ok())
            .expect("the resize recording carries its filter");
        // `ray <name> origin <x y z> dir <x y z> len <d>`: the origin is words
        // 3 to 5, the direction 7 to 9 and the length word 11.
        let cast = |name: &str| {
            let words: Vec<&str> = text
                .lines()
                .find(|line| line.starts_with(&format!("ray {name} ")))
                .unwrap()
                .split(' ')
                .collect();
            let bit = |at: usize| f32::from_bits(u32::from_str_radix(words[at], 16).unwrap());
            physics
                .scene_rays(
                    [bit(3), bit(4), bit(5)],
                    [bit(7), bit(8), bit(9)],
                    bit(11),
                    filter,
                    4,
                )
                .expect("the closest-hit query")
        };

        // The body is where the fall left it.
        assert!(
            cast("restore").is_empty(),
            "the box never left its restore height"
        );
        let before = cast("top");
        assert_eq!(before.len(), 1, "the fixture's top ray meets one body");

        // The body is twelve heartbeats into a fall the fixture's own rays pin
        // to Pin9's trajectory, carrying that fall's speed. Give it the spin a
        // re-cook must not lose — pure yaw about the vertical axis the `top`
        // ray runs down, so the ray's geometry is untouched — and read the
        // actor's state before the edit: the velocity it carries into the
        // re-cook is the fall's speed, and the spin is the one just set.
        let local = scene.objects.physics_prims(root)[0].local;
        assert!(
            physics
                .set_scene_prim_angular(local, [0.0, 0.0, 2.0])
                .expect("the spin setter answers"),
            "the worker does not hold the part the spin was set on"
        );
        let carried = physics
            .scene_prim_state(local)
            .expect("the state read answers")
            .expect("the scene holds the falling box");
        assert!(
            carried.velocity[2] < -1.0,
            "the box was not falling into the re-cook: {:?}",
            carried.velocity
        );
        assert_eq!(
            carried.angular,
            [0.0, 0.0, 2.0],
            "the spin did not reach the body the fall is in"
        );

        // `ObjectChangeType.Scale`: the twelve bytes of `Vector3` a viewer sends,
        // the box half as tall and untouched in X and Y.
        let mut block = Vec::new();
        for axis in [1.0f32, 1.0, 0.5] {
            block.extend_from_slice(&axis.to_le_bytes());
        }
        let decision = crate::object_change::EditDecision {
            can_edit: true,
            can_move: true,
            can_entry: true,
        };
        let change = crate::object_change::decode(4, &block).expect("a scale block");
        assert!(
            scene.objects.apply_change(root, change, decision).changed,
            "the scale block was not applied"
        );

        // The hand-off re-cooks: the body keeps its handle and its transform,
        // and the shape swapped onto it is the smaller one.
        sync_prim_bodies(&physics, &mut scene, false);
        let after = cast("top");
        assert_eq!(after.len(), 1, "the resized body is gone");
        assert_eq!(
            after[0].body, before[0].body,
            "the re-cook replaced the body"
        );
        // The block scales the one-metre box `box_group` places by 0.5 in z
        // and leaves x and y: the top face sits half a metre above the centre
        // before the edit and a quarter of a metre above it after, and no
        // heartbeat steps between the two casts, so the face drops the quarter
        // metre the block asked for and does not merely drop. A re-cook that
        // shrank the body by another amount, scaled an axis the block left at
        // 1, or moved the body down without shrinking it passes nothing here.
        let shrink = before[0].point[2] - after[0].point[2];
        assert!(
            (shrink - 0.25).abs() < 1e-4,
            "the resize moved the top face down {shrink:.6} m, not the quarter metre the scale block asked for: {:?} then {:?}",
            before[0].point,
            after[0].point
        );
        assert!(
            cast("restore").is_empty(),
            "the body was placed again at its restore height"
        );

        // The re-cook's promise is that the body keeps its transform and its
        // motion, and the actor readout answers it word for word: the pose,
        // the velocity and the spin are the same words they were before the
        // edit. `Rebuild` swaps the shape with `recomputeMass: false`
        // (`JoltPrim.cs` 960–984), and Jolt's `SetShape` touches neither the
        // translation, which only a shape's centre-of-mass shift would move,
        // nor any of the motion state; the mass is the one thing the swap
        // changes, and the lone test in `native.rs` witnesses that.
        let recooked = physics
            .scene_prim_state(local)
            .expect("the state read answers")
            .expect("the scene holds the resized box");
        assert_eq!(
            recooked.position, carried.position,
            "the re-cook moved the body"
        );
        assert_eq!(
            recooked.velocity, carried.velocity,
            "the re-cook changed the velocity the fall gave the body"
        );
        assert_eq!(
            recooked.angular, carried.angular,
            "the re-cook changed the body's saved spin"
        );

        // One more heartbeat, and the body is still falling from the pose the
        // resize left with the velocity it carried before. The drop is the
        // carried speed times the step, bracketed wide of the gravity Jolt
        // adds between the two reads — a few percent of a step about a metre
        // long — and narrow of the zero a reset velocity leaves, the half a
        // halved one leaves, and the stopped fall a body put into its hold
        // would leave. The fixture's top ray sees the same fall.
        physics.heartbeat(1.0 / 11.0).unwrap();
        let stepped = physics
            .scene_prim_state(local)
            .expect("the state read answers")
            .expect("the scene holds the stepped box");
        let drop = recooked.position[2] - stepped.position[2];
        assert!(
            stepped.velocity[2] < 0.0,
            "the body was no longer falling after the step: {:?}",
            stepped.velocity
        );
        // The step adds the gravity the fall carries — the velocity is strictly
        // faster down than the one the re-cook preserved — so a body put into
        // a hold that drifts at its old speed without accelerating fails here
        // too, and not only the ones a zeroing leaves.
        assert!(
            stepped.velocity[2] < carried.velocity[2],
            "the step did not add gravity to the preserved velocity: {:?} then {:?}",
            carried.velocity,
            stepped.velocity
        );
        let step_metres = carried.velocity[2].abs() / 11.0;
        assert!(
            drop > 0.75 * step_metres && drop < 1.5 * step_metres + 0.1,
            "the body did not fall the distance its carried velocity covers in one step: {drop} m against {} m/s carried",
            carried.velocity[2].abs()
        );
        let moved = cast("top");
        assert_eq!(moved.len(), 1, "the resized body left the top ray");
        assert_eq!(moved[0].body, after[0].body, "the step replaced the body");
        assert!(
            moved[0].point[2] < after[0].point[2],
            "the top ray did not see the body fall past the resize: {:?} then {:?}",
            after[0].point,
            moved[0].point
        );

        // A position block is not shape-only, so the same hand-off removes the
        // body and places a new one where the stored part now is — the restore
        // height, a metre east of where it was placed — and the ray that missed
        // above hits it. The block has to move the root: the scene still holds
        // it at the position it was placed at, because the scene never learns
        // the body fell, so a block naming that position again would leave the
        // parts unchanged and the hand-off would do nothing at all.
        let mut block = Vec::new();
        for axis in [129.5f32, 64.5, 40.0] {
            block.extend_from_slice(&axis.to_le_bytes());
        }
        let change = crate::object_change::decode(1, &block).expect("a position block");
        assert!(
            scene.objects.apply_change(root, change, decision).changed,
            "the position block was not applied"
        );
        sync_prim_bodies(&physics, &mut scene, false);
        assert_eq!(
            cast("restore").len(),
            1,
            "the remove-and-place path did not put the body back"
        );
    }

    /// Q573: the physical branch on a real worker. The pin recorded the
    /// group's `GetInertiaData` for its harness's physical boxes
    /// (`fixtures/jolt-record/inertia.txt`): the actor's base data — the
    /// created mass, the centre of mass minus the position, zero inertia and
    /// zero aux — while the body fell. A `SetInertiaData` override the worker
    /// accepted changes none of it: the Jolt module does not override the
    /// actor's empty virtual (`PhysicsActor.cs` 643–645).
    #[test]
    fn the_physical_branch_answers_the_actors_base_data_and_an_override_changes_nothing() {
        let text = include_str!("../../../fixtures/jolt-record/inertia.txt");
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .unwrap();
        let physics = Physics::start(&config, 1.0 / 11.0).unwrap();
        let cells = REGION_SIZE[0] as usize * REGION_SIZE[1] as usize;
        physics.set_scene_terrain(&vec![25.0; cells]).unwrap();
        let mut group = box_group(0x5731, Uuid::from_u128(0x5732), [40.0, 40.0, 30.5]);
        group.parts[0].flags |= 1; // PrimFlags.Physics
        let mut scene = object_scene(
            vec![group],
            crate::culling::CullSettings {
                enabled: false,
                interval_ms: 5000.0,
                distance: 32.0,
                region_x: 256,
                region_y: 256,
                viewer_cache: true,
            },
        );
        sync_prim_bodies(&physics, &mut scene, true);
        let root = scene.objects.physics_roots()[0];
        // Two heartbeats: the box falls, and the base data stays the same.
        for _ in 0..2 {
            physics.heartbeat(1.0 / 11.0).unwrap();
        }
        let words = |name: &str| -> Vec<String> {
            text.lines()
                .find(|line| line.starts_with(&format!("inertia-get {name} beat 0 ")))
                .unwrap()
                .split(' ')
                .map(|word| word.to_owned())
                .collect()
        };
        let recorded = words("override");
        let hex = |word: &str| u32::from_str_radix(word, 16).unwrap();
        let got = scene
            .inertia_answer(&physics, root)
            .unwrap()
            .expect("the physical root");
        // The line reads: inertia-get <name> beat <n> mass <v> com <3>
        // inertia <3> aux <4>, so the values sit one past each label.
        assert_eq!(got.mass.to_bits(), hex(&recorded[5]), "the created mass");
        assert_eq!(
            got.center.map(f32::to_bits),
            [hex(&recorded[7]), hex(&recorded[8]), hex(&recorded[9])],
            "the centre of mass minus the position"
        );
        assert_eq!(
            got.inertia.map(f32::to_bits),
            [hex(&recorded[11]), hex(&recorded[12]), hex(&recorded[13])],
            "zero inertia"
        );
        assert_eq!(
            got.rotation.map(f32::to_bits),
            [
                hex(&recorded[15]),
                hex(&recorded[16]),
                hex(&recorded[17]),
                hex(&recorded[18])
            ],
            "zero aux"
        );
        // The override reaches the worker — and the worker writes nothing.
        scene.inertia_pending.push((
            root,
            ferroan_physics::InertiaData {
                mass: 500.0,
                center: [0.25, 0.5, 0.75],
                inertia: [2.0, 3.0, 4.0],
                rotation: [0.1, 0.2, 0.3, 0.9],
            },
        ));
        submit_inertia(&physics, &mut scene);
        assert!(scene.inertia_pending.is_empty(), "the queue drains");
        let after = scene
            .inertia_answer(&physics, root)
            .unwrap()
            .expect("the physical root");
        assert_eq!(
            after.mass.to_bits(),
            got.mass.to_bits(),
            "the body kept its mass"
        );
        assert_eq!(after.center, got.center, "the body kept its centre");
        assert_eq!(after.inertia, got.inertia);
        assert_eq!(after.rotation, got.rotation);
    }

    /// Q573: the whole surface through the frame thread. A `SetInertiaData`
    /// post stores the override on the root and the next hand-off forwards it
    /// to the worker — both observed through [`TerrainFrame::inertia_observation`],
    /// since the worker's empty virtual leaves no trace of its own; a
    /// `GetInertiaData` request made after it still answers the actor's base
    /// data — the recorded created mass, not the override's. An unknown part
    /// answers `None`.
    #[test]
    fn an_override_post_leaves_the_get_answer_at_the_base_data() {
        let text = include_str!("../../../fixtures/jolt-record/inertia.txt");
        let created = text
            .lines()
            .find_map(|line| line.strip_prefix("created_mass "))
            .unwrap();
        let created = u32::from_str_radix(created, 16).unwrap();
        let agent = Uuid::from_u128(0x5733);
        let mut group = box_group(0x5734, agent, [128.5, 64.5, 40.0]);
        group.parts[0].flags |= 1; // PrimFlags.Physics
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let root = frame.stored_groups()[0].parts[0].local_id;
        let before = frame
            .get_inertia_data(root)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap()
            .expect("the physical root");
        assert_eq!(before.mass.to_bits(), created, "the recorded created mass");
        assert_eq!(before.center, [0.0; 3]);
        let data = crate::PhysicsInertia {
            mass: 500.0,
            center: [0.25, 0.5, 0.75],
            inertia: [2.0, 3.0, 4.0],
            rotation: [0.1, 0.2, 0.3, 0.9],
        };
        // The post and the next request run in one drain: the frame applies
        // the inbound set before it answers the get that follows it.
        assert!(frame.set_inertia_data(root, &data).is_ok());
        let after = frame
            .get_inertia_data(root)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap()
            .expect("the physical root");
        assert_eq!(
            after.mass.to_bits(),
            before.mass.to_bits(),
            "the override never reaches the body"
        );
        assert_eq!(after.center, before.center);
        assert_eq!(after.inertia, before.inertia);
        assert_eq!(after.rotation, before.rotation);
        // The post's store and its forward, observed: the root carries the
        // override parsed and as the pin's recorded `ToXml2` cell text for
        // these very values (`fixtures/regionstore/inertia.json`, the
        // `row-values` set case's `store_cell` — the persist round trip
        // pins the same text through the SQLite writer), and the run loop's
        // hand-off forwarded exactly that pair to the worker, once.
        let observed = frame
            .inertia_observation(root)
            .unwrap()
            .blocking_wait()
            .unwrap();
        let fixture: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/regionstore/inertia.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let row = fixture["sets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|set| set["name"] == "row-values")
            .expect("the fixture records the row-values set");
        assert_eq!(
            observed.stored,
            Some((
                Some(data.clone()),
                Some(row["store_cell"].as_str().unwrap().to_owned())
            )),
            "the root stores the override, parsed and as the pin's cell text"
        );
        assert_eq!(
            observed.forwarded,
            vec![(
                root,
                ferroan_physics::InertiaData {
                    mass: data.mass,
                    center: data.center,
                    inertia: data.inertia,
                    rotation: data.rotation,
                }
            )],
            "the hand-off forwarded the pair exactly once and drained"
        );
        // An unknown part is answered without the worker.
        let none = frame
            .get_inertia_data(9999)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap();
        assert!(none.is_none());
    }

    /// The fixture's `row-values` input as the literals those hex words
    /// spell, and the pin's recorded `ToXml2` cell text for them.
    fn fixture_row_values() -> (crate::PhysicsInertia, String) {
        let fixture: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/regionstore/inertia.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let row = fixture["sets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|set| set["name"] == "row-values")
            .expect("the fixture records the row-values set");
        (
            crate::PhysicsInertia {
                mass: 500.0,
                center: [0.25, 0.5, 0.75],
                inertia: [2.0, 3.0, 4.0],
                rotation: [0.1, 0.2, 0.3, 0.9],
            },
            row["store_cell"].as_str().unwrap().to_owned(),
        )
    }

    /// Q573 review fix: the pin keeps `PhysicsInertia` on the part —
    /// `SceneObjectSerializer.cs` 1766 writes `sop.PhysicsInertia?.ToXml2(writer)`
    /// for every part, and a link never moves the field off the part that
    /// holds it — so a stored group linked over the runtime layer carries
    /// its old root's override into the merged linkset, and the merged
    /// group's backup writes the absorbed root's row with it. The overlay
    /// this replaced was keyed by the old root and applied only at position
    /// zero of a group whose root still held that id, so both the merge's
    /// read of the part and the child's row lost it.
    #[test]
    fn a_linked_childs_backup_row_keeps_the_override() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(0x5735);
        let parent = link_part(0x5735_0001, owner, [120.0, 128.0, 30.0]);
        let child = link_part(0x5735_0002, owner, [130.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::from_u128(0xA1),
                    rez_parameter: None,
                    parts: vec![parent],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, _owner_feed, _alive) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let parent_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        let (data, cell) = fixture_row_values();
        assert!(frame.set_inertia_data(child_id, &data).is_ok());
        // The observation answers after the drain that applied the set, so
        // the merge below reads the posed part.
        let observed = frame
            .inertia_observation(child_id)
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(
            observed.stored,
            Some((Some(data.clone()), Some(cell.clone()))),
            "the stored group's root carries the override"
        );
        // `HandleObjectLink`: the child's solo group merges under the parent.
        frame.object_link(owner, parent_id, vec![child_id]).unwrap();
        wait_frames(&frame, 2);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![parent_id, child_id])
        });
        // The absorbed root keeps the field on its part through the merge:
        // the link reads the live parts, and the pin never moves the field.
        let member = frame.objects.view(child_id).expect("member view").part;
        assert_eq!(
            member.phys_inertia,
            Some(data.clone()),
            "the merge carries the override on the part"
        );
        // The merged linkset's backup writes every member's row: the
        // absorbed root's row keeps the override and the pin's cell text.
        let policy = crate::persist::BackupPolicy {
            use_backup: true,
            periodic: true,
            every_n_frames: 200,
            min_ticks: 1,
            max_ticks: 1,
        };
        let prepared = frame
            .objects
            .collect_backup(i64::MAX, &policy, true, true, &mut || 0);
        assert_eq!(
            prepared.batch.save.len(),
            1,
            "the merged group backs up once"
        );
        let group = &prepared.batch.save[0];
        assert_eq!(group.parts.len(), 2);
        assert_eq!(group.parts[0].local_id, parent_id);
        let child_row = &group.parts[1];
        assert_eq!(child_row.local_id, child_id);
        assert_eq!(
            child_row.phys_inertia,
            Some(data.clone()),
            "the child's row keeps the override"
        );
        assert_eq!(
            child_row.raw.phys_inertia.as_deref(),
            Some(cell.as_str()),
            "as the pin's recorded cell text"
        );
    }

    /// Q71 made runtime linksets reachable, and the pin's group method
    /// always writes `RootPart.PhysicsInertia`
    /// (`SceneObjectGroup.cs` 6573–6590): an address inside a linked set
    /// lands the override on the linkset's root part, not on the addressed
    /// member. The second-pass round's no-op premise — every runtime part
    /// is its own group's root — held only while no link path existed;
    /// `docs/found/Q573.md` records the revisit.
    #[test]
    fn a_set_on_a_linkset_member_lands_on_the_root_part() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(0x5736);
        let parent = link_part(0x5736_0001, owner, [120.0, 128.0, 30.0]);
        let child = link_part(0x5736_0002, owner, [130.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![parent],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, _owner_feed, _alive) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let parent_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        frame.object_link(owner, parent_id, vec![child_id]).unwrap();
        wait_frames(&frame, 2);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![parent_id, child_id])
        });
        let (data, cell) = fixture_row_values();
        // The address names the member; the group method's field is the
        // root's.
        assert!(frame.set_inertia_data(child_id, &data).is_ok());
        let observed = frame
            .inertia_observation(parent_id)
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(
            observed.stored,
            Some((Some(data.clone()), Some(cell.clone()))),
            "the root's part carries the override"
        );
        let root_part = frame.objects.view(parent_id).expect("root view").part;
        assert_eq!(root_part.phys_inertia, Some(data.clone()));
        let member = frame.objects.view(child_id).expect("member view").part;
        assert!(
            member.phys_inertia.is_none(),
            "the member's own field stays clear"
        );
    }

    /// The same group resolution through the frame's real get path: a
    /// `GetInertiaData` request on a linked member walks the merged group
    /// through the worker read, and one group gives one answer whichever of
    /// its parts the request names. The solos are non-physical, so the
    /// computed branch answers with the worker's static readouts: the worker
    /// reads 10.0 for the default one-cubic-metre box and 80.0 for the
    /// 2×2×2 box, and the group answer's 90.0 covers both — a member-alone
    /// read answers 80.0 and a root-alone one 10.0, which is how the
    /// single-part resolution this replaces failed both assertions. The
    /// exact weighted centre lives in the stored-level test, whose states
    /// are hand-set; this one pins the resolution through the real request,
    /// worker and link path.
    #[test]
    fn a_get_on_a_linked_member_reads_the_merged_group_through_the_worker() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(0x5737);
        let parent = link_part(0x5737_0001, owner, [120.0, 128.0, 30.0]);
        let mut child = link_part(0x5737_0002, owner, [130.0, 128.0, 30.0]);
        child.shape.scale = [2.0, 2.0, 2.0];
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![parent],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, _owner_feed, _alive) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let parent_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        frame.object_link(owner, parent_id, vec![child_id]).unwrap();
        wait_frames(&frame, 2);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![parent_id, child_id])
        });
        let got = frame
            .get_inertia_data(child_id)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap()
            .expect("the member resolves its group");
        let at_root = frame
            .get_inertia_data(parent_id)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap()
            .expect("the root resolves its group");
        assert_eq!(
            got.mass.to_bits(),
            90.0f32.to_bits(),
            "the group's two static masses, 10.0 and 80.0, summed"
        );
        assert_eq!(got, at_root, "one group, one answer");
        assert_eq!(got.inertia, [0.0; 3]);
        assert_eq!(got.rotation, [0.0; 4]);
    }

    /// Q77 review: a successful crossing must release the crossed linkset's
    /// physics bodies too. C#'s silent `DeleteSceneObject`
    /// (`EntityTransferModule.cs` 2978–2988 at Pin9) closes the group, and
    /// the frame's answer path does the same: `end_crossing_left` drops the
    /// group and marks its root physics-dirty, so the next sync sends the
    /// removals and a camera ray on the worker no longer sees the prims —
    /// the bodies must not keep colliding after the object left the region.
    #[test]
    fn a_successful_crossing_releases_the_crossed_bodies() {
        let config = ferroan_config::Config::parse(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n",
        )
        .unwrap();
        let physics = Physics::start(&config, 1.0 / 11.0).unwrap();
        let cells = REGION_SIZE[0] as usize * REGION_SIZE[1] as usize;
        physics.set_scene_terrain(&vec![25.0; cells]).unwrap();
        let mut group = box_group(0x5170, Uuid::from_u128(0x5171), [128.5, 64.5, 40.0]);
        group.parts[0].flags |= 1; // PrimFlags.Physics
        let mut scene = object_scene(
            vec![group],
            crate::culling::CullSettings {
                enabled: false,
                interval_ms: 5000.0,
                distance: 32.0,
                region_x: 256,
                region_y: 256,
                viewer_cache: true,
            },
        );
        sync_prim_bodies(&physics, &mut scene, true);
        let root = scene.objects.physics_roots()[0];
        physics.heartbeat(1.0 / 11.0).unwrap();
        // Down onto the box from above; the terrain at 25 m is out of reach.
        let ray = || ferroan_physics::CameraRay {
            origin: [128.5, 64.5, 46.0],
            direction: [0.0, 0.0, -1.0],
            length: 8.0,
        };
        let before = physics.camera_ray(ray());
        physics.heartbeat(1.0 / 11.0).unwrap();
        let before = before.try_recv().unwrap();
        assert!(before.hit, "the placed box is not in the worker's scene");
        assert_eq!(before.id, root);

        // The crossing: the job rides to the frame's crossing queue, and the
        // answer a `True` reply brings drops the group, as the worker's
        // `finish_crossing` does in production.
        scene.start_crossing(root, [264.0, 128.0, 40.0]);
        assert!(scene.crossings.contains_key(&root));
        scene.finish_crossing(root, true);
        assert!(!scene.crossings.contains_key(&root));
        // The next sync finds the dropped root physics-dirty with no prims
        // left and sends the removals.
        sync_prim_bodies(&physics, &mut scene, false);
        assert!(scene.objects.take_physics_dirty().is_empty());
        assert!(!scene.physics_placed.contains_key(&root));
        let after = physics.camera_ray(ray());
        physics.heartbeat(1.0 / 11.0).unwrap();
        let after = after.try_recv().unwrap();
        assert!(
            !after.hit,
            "the crossed prims are still in the worker's scene"
        );
    }

    fn reuse(frame: &TerrainFrame, agent: Uuid) -> Presence {
        frame
            .arrive(agent, pose_at([1.0, 1.0, 1.0]), EAST)
            .unwrap()
            .blocking_wait()
            .unwrap()
    }

    fn flying(frame: &TerrainFrame, agent: Uuid) -> bool {
        frame
            .departure(agent)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .is_some_and(|departure| departure.flying)
    }

    fn teleport(frame: &TerrainFrame, agent: Uuid, request: LocalTeleport) -> TeleportStored {
        frame
            .teleport_local(agent, request)
            .unwrap()
            .blocking_wait()
            .unwrap()
    }

    fn local(position: [f32; 3], look_at: [f32; 3]) -> LocalTeleport {
        LocalTeleport {
            position,
            look_at,
            half_height: 0.95,
            default_landing: [128.0, 128.0, 30.0],
            size_x: 256.0,
            size_y: 256.0,
            flags: 16,
        }
    }

    fn standing_return(position: [f32; 3]) -> HopReturn {
        HopReturn {
            position,
            look_at: [1.0, 0.0, 0.0],
            data: ReturnData {
                velocity: [0.0, 0.0, 0.0],
                far: 255.0,
                body_rotation: [0.0, 0.0, 0.0, 1.0],
                head_rotation: [0.0, 0.0, 0.0, 1.0],
                control_flags: 0,
                always_run: false,
                animations: crate::animation::AnimationTransfer::default(),
            },
        }
    }

    fn complete(frame: &TerrainFrame, agent: Uuid, hop: HopReturn) -> Presence {
        frame
            .complete_hop(agent, hop)
            .unwrap()
            .blocking_wait()
            .unwrap()
    }

    fn walking_update(now_ms: u64, sequence: u32, controls: u32) -> MotionUpdate {
        MotionUpdate {
            now_ms,
            sequence,
            child: false,
            in_transit: false,
            body_rotation: [0.0, 0.0, 0.0, 1.0],
            head_rotation: [0.0, 0.0, 0.0, 1.0],
            state: 0,
            camera_center: [128.0, 128.0, 26.0],
            camera_at: [1.0, 0.0, 0.0],
            camera_left: [0.0, 1.0, 0.0],
            camera_up: [0.0, 0.0, 1.0],
            far: 96.0,
            control_flags: controls,
            flags: 0,
        }
    }

    fn wait_frames(frame: &TerrainFrame, extra: u64) {
        let start = frames(frame);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while frames(frame) < start.saturating_add(extra) {
            assert!(std::time::Instant::now() < deadline, "frame did not tick");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A look that turns an arrival to the identity rotation.
    const EAST: [f32; 3] = [1.0, 0.0, 0.0];

    fn look_of(first_name: &str) -> Arc<AvatarLook> {
        Arc::new(AvatarLook {
            first_name: first_name.to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: vec![4, 5],
            height: 1.9,
            hover: 0.0,
        })
    }

    fn attach(frame: &TerrainFrame, agent: Uuid) -> (u32, Arc<ViewerFeed>, Arc<AtomicBool>) {
        let feed = frame.new_feed();
        let seeds = Arc::new(AtomicBool::new(false));
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::clone(&seeds),
            circuit_open: Arc::new(AtomicBool::new(true)),
            look: look_of(&agent.as_u128().to_string()),
            teleport_flags: 1 << 7,
            rights: DeleteRights::default(),
            viewer_god: false,
        };
        let local_id = frame.attach(agent, link).unwrap().blocking_wait().unwrap();
        (local_id, feed, seeds)
    }

    /// Wait for a terse update in `feed`, then read the frame counter. The
    /// update was offered in a tick the counter already includes, so the
    /// reading bounds the frames that passed before it from above.
    fn frames_at_first_terse(frame: &TerrainFrame, feed: &ViewerFeed) -> u64 {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !feed.has_updates() {
            assert!(
                std::time::Instant::now() < deadline,
                "no terse update arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        frames(frame)
    }

    fn local_ids(blocks: &[[u8; crate::terse::AVATAR_TERSE_LEN]]) -> Vec<u32> {
        blocks
            .iter()
            .map(|block| u32::from_le_bytes(block[0..4].try_into().unwrap()))
            .collect()
    }

    /// `ScenePresence.Update` sends nothing until `SendInitialData` has run:
    /// the reply, the seeds, then four frames. A due update then goes to
    /// every attached viewer, the walker's own first.
    #[test]
    fn a_terse_update_waits_for_initial_data_and_reaches_every_viewer() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let walker = Uuid::from_u128(46);
        let watcher = Uuid::from_u128(47);
        let (first_id, _, _) = attach(&frame, walker);
        let (watcher_id, watcher_feed, _) = attach(&frame, watcher);
        assert_ne!(first_id, watcher_id);
        // Attaching again keeps the id and replaces the feed.
        let (walker_id, walker_feed, walker_seeds) = attach(&frame, walker);
        assert_eq!(walker_id, first_id);
        login(&frame, walker, pose_at([128.0, 128.0, 25.0]));
        login(&frame, watcher, pose_at([120.0, 128.0, 25.0]));
        reuse(&frame, walker);
        reuse(&frame, watcher);
        // Seeds without a reply: nothing.
        walker_seeds.store(true, Ordering::Release);
        wait_frames(&frame, 8);
        assert!(!walker_feed.has_updates());
        // The frame thread ticks on the wall clock, so frames are counted,
        // not slept: the counter is read before the reply is posted, and the
        // first test runs in the fifth frame after the reply is applied
        // (four frames of `SendInitialData`'s wait, which return early).
        let before = frames(&frame);
        frame.handshake_reply(walker, 0x7).unwrap();
        let seen = frames_at_first_terse(&frame, &walker_feed);
        assert!(
            seen >= before + 5,
            "the first frames return early ({} frames)",
            seen - before
        );
        // The first test is due against the zero last values.
        assert_eq!(local_ids(&walker_feed.take_terse(0)), [walker_id]);
        assert_eq!(local_ids(&watcher_feed.take_terse(0)), [walker_id]);
        // At rest, nothing more is due. The watcher never replied.
        wait_frames(&frame, 3);
        assert!(!walker_feed.has_updates());
        assert!(!watcher_feed.has_updates());
        // Walking starts: the velocity is due.
        let now = clock_ms(Instant::now());
        frame
            .agent_update(walker, walking_update(now, 2, CONTROL_AT_POS))
            .unwrap();
        wait_frames(&frame, 2);
        let blocks = walker_feed.take_terse(0);
        assert_eq!(local_ids(&blocks), [walker_id]);
        assert_ne!(
            &blocks[0][34..36],
            &[0xff, 0x7f],
            "the block carries a velocity"
        );
        assert!(watcher_feed.has_updates());
        // A child is not tested, and the next reply waits again.
        frame.set_child(walker, true).unwrap();
        wait_frames(&frame, 2);
        let _ = walker_feed.take_terse(0);
        let _ = watcher_feed.take_terse(0);
        wait_frames(&frame, 6);
        assert!(!walker_feed.has_updates());
        // Root again: the wait starts over at the next reply, so a due walk
        // is not sent for the frames `SendInitialData` takes. The reply is
        // posted before the arrival, which applies it first: had a tick run
        // between the arrival and the reply, the stop after the walk would
        // have been tested with the wait still over.
        let before = frames(&frame);
        frame.handshake_reply(walker, 0x7).unwrap();
        reuse(&frame, walker);
        // A turn is due on every frame until it is sent.
        let mut turn = walking_update(clock_ms(Instant::now()), 3, 0);
        turn.body_rotation = [
            0.0,
            0.0,
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
        ];
        frame.agent_update(walker, turn).unwrap();
        let seen = frames_at_first_terse(&frame, &walker_feed);
        assert!(
            seen >= before + 5,
            "the re-armed wait returns early ({} frames)",
            seen - before
        );
        assert_eq!(local_ids(&walker_feed.take_terse(0)), [walker_id]);
        // Leaving removes the viewer and its board entry.
        frame.remove(walker).unwrap().blocking_wait().unwrap();
        watcher_feed.offer_terse(1, walker_id);
        assert!(watcher_feed.take_terse(0).is_empty());
    }

    /// `BestAvatarResponsiveness` puts a viewer's own avatar on queue 0 and
    /// the other on queue 1, so its own update leaves first even when the
    /// other avatar's was offered earlier.
    #[test]
    fn each_viewer_takes_its_own_avatar_first() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let left = Uuid::from_u128(50);
        let right = Uuid::from_u128(51);
        let (left_id, left_feed, left_seeds) = attach(&frame, left);
        let (right_id, right_feed, right_seeds) = attach(&frame, right);
        for (agent, seeds) in [(left, &left_seeds), (right, &right_seeds)] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
            reuse(&frame, agent);
            seeds.store(true, Ordering::Release);
            frame.handshake_reply(agent, 0x7).unwrap();
        }
        wait_frames(&frame, 7);
        let _ = left_feed.take_terse(0);
        let _ = right_feed.take_terse(0);
        let turn = |agent: Uuid, sequence: u32, z: f32, w: f32| {
            let mut update = walking_update(clock_ms(Instant::now()), sequence, 0);
            update.body_rotation = [0.0, 0.0, z, w];
            frame.agent_update(agent, update).unwrap();
        };
        // The right avatar turns a frame before the left one.
        turn(
            right,
            2,
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
        );
        wait_frames(&frame, 1);
        turn(
            left,
            2,
            std::f32::consts::FRAC_1_SQRT_2,
            std::f32::consts::FRAC_1_SQRT_2,
        );
        wait_frames(&frame, 2);
        assert_eq!(local_ids(&left_feed.take_terse(0)), [left_id, right_id]);
        assert_eq!(local_ids(&right_feed.take_terse(0)), [right_id, left_id]);
        // And the other way round.
        turn(left, 3, 0.0, 1.0);
        wait_frames(&frame, 1);
        turn(right, 3, 0.0, 1.0);
        wait_frames(&frame, 2);
        assert_eq!(local_ids(&left_feed.take_terse(0)), [left_id, right_id]);
        assert_eq!(local_ids(&right_feed.take_terse(0)), [right_id, left_id]);
    }

    /// A login is a child agent in C# until `CompleteMovement`: the wait
    /// runs, but nothing is sent before the arrival samples the pose.
    #[test]
    fn nothing_is_sent_before_the_arrival() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(49);
        let (local_id, feed, seeds) = attach(&frame, agent);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        seeds.store(true, Ordering::Release);
        frame.handshake_reply(agent, 0x7).unwrap();
        wait_frames(&frame, 8);
        assert!(!feed.has_updates());
        reuse(&frame, agent);
        wait_frames(&frame, 2);
        assert_eq!(local_ids(&feed.take_terse(0)), [local_id]);
    }

    /// Q614: the money answers ride the frame queue. Both requests reach the
    /// requesting agent's own viewer feed: `EconomyData` carries the module's
    /// fields and the parcel region's `ObjectCapacity`, a matching balance
    /// request answers with `MoneyBalanceReply`, and a mismatched one alerts
    /// instead (`SampleMoneyModule` 344–347). A module named elsewhere,
    /// installed through `set_money_config`, lets both requests pass without
    /// a packet — its arrival never subscribed a handler.
    #[test]
    fn money_requests_answer_on_the_viewer_s_feed() {
        let mut scene = bare_scene();
        let agent = Uuid::from_u128(6140);
        let client_session = Uuid::from_u128(11);
        let transaction_id = Uuid::from_u128(12);
        let (feed, _circuit_open) = open_viewer(&mut scene, agent, true);
        // Whatever the attach queued is not this test's subject.
        let _ = feed.take_avatar_packets(usize::MAX);

        // A distinctive capacity proves the packet reads the parcel region,
        // not a constant: the region's own default is 15,000.
        scene.parcel_region.object_capacity = 777;
        apply(Inbound::EconomyDataRequest { agent }, &mut scene);
        apply(
            Inbound::MoneyBalanceRequest {
                agent,
                client_session,
                request_agent: agent,
                request_session: client_session,
                transaction_id,
            },
            &mut scene,
        );
        let mut economy = None;
        let mut reply = None;
        let mut alerts = Vec::new();
        for packet in feed.take_avatar_packets(usize::MAX) {
            match packet {
                AvatarPacket::EconomyData(data) => economy = Some(data),
                AvatarPacket::MoneyBalanceReply(r) => reply = Some(r),
                AvatarPacket::Alert(text) => alerts.push(text),
                other => panic!("unexpected packet: {other:?}"),
            }
        }
        let data = economy.expect("EconomyDataRequest answers EconomyData");
        assert_eq!(data.info.object_capacity, 777);
        assert_eq!(data.info.object_count, 0);
        // The three values the row names, with the shipped defaults around.
        assert_eq!(data.info.price_upload, 0);
        assert_eq!(data.info.price_group_create, -1);
        assert_eq!(data.info.price_public_object_decay, 4);
        assert_eq!(data.info.price_parcel_claim_factor, 1.0);
        assert_eq!(data.info.price_object_scale_factor, 10.0);
        assert_eq!(data.info.teleport_price_exponent, 2.0);
        assert_eq!(data.info.energy_efficiency, 1.0);
        let reply = reply.expect("a matching balance request answers a reply");
        assert_eq!(reply.money_data.agent_id, agent);
        assert_eq!(reply.money_data.transaction_id, transaction_id);
        assert!(reply.money_data.transaction_success);
        assert_eq!(reply.money_data.money_balance, 0);
        assert_eq!(reply.money_data.square_meters_credit, 0);
        assert_eq!(reply.money_data.square_meters_committed, 0);
        assert!(reply.money_data.description.is_empty());
        assert!(reply.transaction_info.item_description.is_empty());
        assert!(alerts.is_empty());

        // A mismatch alerts and does not answer.
        apply(
            Inbound::MoneyBalanceRequest {
                agent,
                client_session,
                request_agent: Uuid::from_u128(99),
                request_session: client_session,
                transaction_id,
            },
            &mut scene,
        );
        let packets = feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1);
        assert!(matches!(
            &packets[0],
            AvatarPacket::Alert(text) if text == crate::money::BALANCE_MISMATCH_ALERT
        ));

        // A module named elsewhere registers nothing: both requests pass.
        let (config_tx, _config_answer) = oneshot::channel();
        answer(
            Request::MoneyConfig {
                config: crate::money::MoneyModuleConfig {
                    enabled: false,
                    ..Default::default()
                },
                reply: config_tx,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        );
        apply(Inbound::EconomyDataRequest { agent }, &mut scene);
        apply(
            Inbound::MoneyBalanceRequest {
                agent,
                client_session,
                request_agent: agent,
                request_session: client_session,
                transaction_id,
            },
            &mut scene,
        );
        assert!(feed.take_avatar_packets(usize::MAX).is_empty());
    }

    /// Q614: the circuit's entry points — `economy_data_request` and
    /// `money_balance_request` — deliver the answers through the real frame
    /// thread onto the attached viewer's feed. The frame default is the
    /// shipped region, so the capacity is the parcel region's 15,000.
    #[test]
    fn money_requests_reach_the_feed_through_the_frame_thread() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(6141);
        let (_local_id, feed, _seeds) = attach(&frame, agent);
        let client_session = Uuid::from_u128(21);
        let transaction_id = Uuid::from_u128(22);
        frame.economy_data_request(agent).unwrap();
        frame
            .money_balance_request(agent, client_session, agent, client_session, transaction_id)
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut economy = None;
        let mut reply = None;
        while economy.is_none() || reply.is_none() {
            for packet in feed.take_avatar_packets(64) {
                match packet {
                    AvatarPacket::EconomyData(data) => economy = Some(data),
                    AvatarPacket::MoneyBalanceReply(r) => reply = Some(r),
                    _ => {}
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no money answer arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let data = economy.expect("EconomyDataRequest answers EconomyData");
        assert_eq!(data.info.object_capacity, 15_000);
        assert_eq!(data.info.price_group_create, -1);
        let reply = reply.expect("a matching balance request answers a reply");
        assert_eq!(reply.money_data.agent_id, agent);
        assert_eq!(reply.money_data.transaction_id, transaction_id);
        assert!(reply.money_data.transaction_success);
        assert_eq!(reply.money_data.money_balance, 0);
    }

    /// A group whose parts each carry a pay price, the first the root
    /// (`SceneObjectGroup.RootPart`). The uuids are what the viewer writes
    /// into `RequestPayPrice`'s `ObjectData.ObjectID`.
    fn priced_group(parts: &[(Uuid, [i32; 5])]) -> crate::ObjectGroup {
        let mut made = Vec::new();
        for (index, (uuid, pay_price)) in parts.iter().enumerate() {
            let mut part = crate::xml::blank_part();
            part.uuid = *uuid;
            part.pay_price = *pay_price;
            part.shape.pcode = 9;
            part.shape.scale = [1.0, 1.0, 1.0];
            part.link_num = index as i32;
            made.push(part);
        }
        crate::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: made,
        }
    }

    /// Q615: the pay price answer rides the frame queue. `requestPayPrice`
    /// (667–680) answers a `RequestPayPrice` with the root part's pay price:
    /// the default five −2s, a priced part's values, or a child part's
    /// linkset root's values with the child's id echoed. Any rooted
    /// resident's request answers — the handler checks no ownership — and
    /// answers that resident only: the neighbour sub-test's second rooted
    /// viewer proves the reply never lands on another open viewer's feed.
    /// A missing scene (no presence, a child agent) or a missing part (an
    /// unknown id, a removed group) sends nothing — and so does the all-zero
    /// price `SendPayPrice` skips (2341–2346) and a module named elsewhere,
    /// whose arrival never subscribed the handler (302).
    #[test]
    fn pay_price_requests_answer_on_the_viewer_s_feed() {
        let default_uuid = Uuid::from_u128(0x6150_0001);
        let priced_uuid = Uuid::from_u128(0x6150_0002);
        let root_uuid = Uuid::from_u128(0x6150_0003);
        let child_uuid = Uuid::from_u128(0x6150_0004);
        let zero_uuid = Uuid::from_u128(0x6150_0005);
        let mut scene = object_scene(
            vec![
                priced_group(&[
                    (root_uuid, [10, 20, 30, 40, 50]),
                    (child_uuid, [90, 91, 92, 93, 94]),
                ]),
                priced_group(&[(default_uuid, [-2; 5])]),
                priced_group(&[(priced_uuid, [7, 8, 9, 10, 11])]),
                priced_group(&[(zero_uuid, [0; 5])]),
            ],
            crate::culling::settings(false, false, 5000.0, 32.0),
        );
        let agent = Uuid::from_u128(6150);
        let feed = open_stored_viewer(&mut scene, agent);
        // `CompleteMovement` makes the arrival root (`arrive_at_rest`):
        // before it the presence is a child, as in C#, and
        // `LocateSceneClientIn` would find no scene.
        let (reply, _stored) = pending();
        assert!(answer(
            Request::Arrive {
                agent,
                pose: pose_at([128.0, 128.0, 25.0]),
                look_at: [1.0, 0.0, 0.0],
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        // Whatever the attach and the arrival queued is not this test's subject.
        let _ = feed.take_avatar_packets(usize::MAX);

        // The default price answers: the five −2s and the requested id.
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: default_uuid,
            },
            &mut scene,
        );
        let packets = feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1, "the default price answers");
        let AvatarPacket::PayPriceReply(reply) = &packets[0] else {
            panic!("unexpected packet: {:?}", packets[0]);
        };
        assert_eq!(reply.object_data.object_id, default_uuid);
        assert_eq!(reply.object_data.default_pay_price, -2);
        assert_eq!(reply_buttons(reply), [-2, -2, -2, -2]);

        // A priced part answers with its own price.
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: priced_uuid,
            },
            &mut scene,
        );
        let packets = feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1, "a priced part answers");
        let AvatarPacket::PayPriceReply(reply) = &packets[0] else {
            panic!("unexpected packet: {:?}", packets[0]);
        };
        assert_eq!(reply.object_data.object_id, priced_uuid);
        assert_eq!(reply.object_data.default_pay_price, 7);
        assert_eq!(reply_buttons(reply), [8, 9, 10, 11]);

        // A child part answers with the linkset root's price, echoing the
        // child's id — `task.ParentGroup.RootPart`, not the asked part.
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: child_uuid,
            },
            &mut scene,
        );
        let packets = feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1, "the child part answers");
        let AvatarPacket::PayPriceReply(reply) = &packets[0] else {
            panic!("unexpected packet: {:?}", packets[0]);
        };
        assert_eq!(reply.object_data.object_id, child_uuid);
        assert_eq!(reply.object_data.default_pay_price, 10);
        assert_eq!(reply_buttons(reply), [20, 30, 40, 50]);

        // The linkset root answers with its own price.
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: root_uuid,
            },
            &mut scene,
        );
        let packets = feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1, "the linkset root answers");
        let AvatarPacket::PayPriceReply(reply) = &packets[0] else {
            panic!("unexpected packet: {:?}", packets[0]);
        };
        assert_eq!(reply.object_data.object_id, root_uuid);
        assert_eq!(reply.object_data.default_pay_price, 10);
        assert_eq!(reply_buttons(reply), [20, 30, 40, 50]);

        // The all-zero price sends nothing: `SendPayPrice`'s guard (2341–2346).
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: zero_uuid,
            },
            &mut scene,
        );
        assert!(
            feed.take_avatar_packets(usize::MAX).is_empty(),
            "an all-zero price sends nothing"
        );

        // An unknown id sends nothing: the part is missing (674–676).
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: Uuid::from_u128(0x9999),
            },
            &mut scene,
        );
        assert!(
            feed.take_avatar_packets(usize::MAX).is_empty(),
            "a missing part sends nothing"
        );

        // A child agent is not a live root: `LocateSceneClientIn` (615–627)
        // finds no scene, and nothing is sent.
        apply(Inbound::Child { agent, child: true }, &mut scene);
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: default_uuid,
            },
            &mut scene,
        );
        assert!(
            feed.take_avatar_packets(usize::MAX).is_empty(),
            "a child agent sends nothing"
        );
        apply(
            Inbound::Child {
                agent,
                child: false,
            },
            &mut scene,
        );

        // An agent with a viewer but no presence has no scene here either.
        let stranger = Uuid::from_u128(6151);
        let stranger_feed = open_stored_viewer(&mut scene, stranger);
        let _ = stranger_feed.take_avatar_packets(usize::MAX);
        apply(
            Inbound::RequestPayPrice {
                agent: stranger,
                object_id: default_uuid,
            },
            &mut scene,
        );
        assert!(
            stranger_feed.take_avatar_packets(usize::MAX).is_empty(),
            "an agent without a presence sends nothing"
        );

        // Another live resident's request answers too: `requestPayPrice`
        // (667–680) has no ownership or permission check, so any rooted
        // agent in the scene reads any part's price.
        let neighbor = Uuid::from_u128(6152);
        let neighbor_feed = open_stored_viewer(&mut scene, neighbor);
        let (reply, _stored) = pending();
        assert!(answer(
            Request::Arrive {
                agent: neighbor,
                pose: pose_at([130.0, 130.0, 25.0]),
                look_at: [1.0, 0.0, 0.0],
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let _ = neighbor_feed.take_avatar_packets(usize::MAX);
        apply(
            Inbound::RequestPayPrice {
                agent: neighbor,
                object_id: default_uuid,
            },
            &mut scene,
        );
        let packets = neighbor_feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1, "another resident's request answers");
        let AvatarPacket::PayPriceReply(reply) = &packets[0] else {
            panic!("unexpected packet: {:?}", packets[0]);
        };
        assert_eq!(reply.object_data.object_id, default_uuid);
        assert_eq!(reply.object_data.default_pay_price, -2);
        // The neighbor's arrival broadcast to this viewer is not this test's
        // subject, but the reply must not ride it: the pin answers the
        // requesting client only (`client.SendPayPrice`, 679, out-packeting
        // that client's own queue), so a reply broadcast to every open
        // viewer would land here as a `PayPriceReply` on this feed.
        let arrival = feed.take_avatar_packets(usize::MAX);
        assert!(
            !arrival
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::PayPriceReply(_))),
            "the pay price reply reached another open viewer"
        );

        // A removed group is a missing part: the deleted-group filter
        // (SceneGraph.cs 1316–1334) drops it.
        let priced_root = scene.objects.root_of_uuid(priced_uuid).expect("admitted");
        assert!(scene.objects.remove_group(priced_root));
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: priced_uuid,
            },
            &mut scene,
        );
        assert!(
            feed.take_avatar_packets(usize::MAX).is_empty(),
            "a removed group sends nothing"
        );

        // A module named elsewhere registers nothing: its arrival never
        // subscribed the handler, so nothing is sent whatever the price.
        let (config_tx, _config_answer) = oneshot::channel();
        answer(
            Request::MoneyConfig {
                config: crate::money::MoneyModuleConfig {
                    enabled: false,
                    ..Default::default()
                },
                reply: config_tx,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        );
        apply(
            Inbound::RequestPayPrice {
                agent,
                object_id: default_uuid,
            },
            &mut scene,
        );
        assert!(
            feed.take_avatar_packets(usize::MAX).is_empty(),
            "a disabled module sends nothing"
        );
    }

    /// The four button values of a pay price reply, in order.
    fn reply_buttons(reply: &ferroan_protocol::msgs::PayPriceReply) -> Vec<i32> {
        reply
            .button_data
            .iter()
            .map(|button| button.pay_button)
            .collect()
    }

    /// Q627: the NPC presence. `Scene.AddNewAgent(npcAvatar,
    /// PresenceType.Npc)` (`NPCModule.cs` 228) seats a presence with no
    /// `viewers` entry, so it has no UDP session and no caps. The grid presence
    /// and grid-user reports are unreachable for it structurally: both report
    /// call sites sit inside a circuit's login loop
    /// (`crates/ferroan-region/src/main.rs` 2076, 2124) and a presence with no
    /// viewer has no circuit to reach them, which is what the two detectors
    /// also do by hand — `PresenceDetector.OnMakeRootAgent` and
    /// `ActivityDetector`'s each return on `sp.IsNPC` before reporting
    /// (`PresenceDetector.cs` 64–87, `ActivityDetector.cs` 67–93). A viewer
    /// login seated beside the NPC stays `User`.
    #[test]
    fn an_npc_seats_a_presence_with_no_viewer_circuit() {
        let mut scene = bare_scene();
        let user = Uuid::from_u128(6270);
        let npc = Uuid::from_u128(6271);
        let (feed, _circuit_open) = open_viewer(&mut scene, user, true);
        // The login beside the NPC: an attach alone seats no presence.
        let (login_tx, login) = pending();
        assert!(answer(
            Request::Pose {
                agent: user,
                pose: pose_at([128.0, 128.0, 25.0]),
                owner: Uuid::nil(),
                reply: login_tx,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(
            login.blocking_wait().unwrap(),
            pose_at([128.0, 128.0, 25.0])
        );
        // Whatever the attach and the login queued is not this test's subject.
        let _ = feed.take_avatar_packets(usize::MAX);

        let (reply, stored) = pending();
        assert!(answer(
            Request::AddNpc {
                agent: npc,
                pose: pose_at([128.0, 130.0, 25.0]),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        // The answer is the record the frame thread kept.
        assert_eq!(
            stored.blocking_wait().unwrap(),
            Some(pose_at([128.0, 130.0, 25.0]))
        );

        let avatar = scene.presences.get(&npc).expect("the NPC is seated");
        assert_eq!(avatar.presence, crate::npc::PresenceType::Npc);
        // Not a neighbour view child, and not yet root: the actor is held until
        // arrival samples it, as a login pose is, because the pin's
        // `AddNewAgent` creates the presence and `CompleteMovement` — P5.41 —
        // makes it root. A seat that started the actor would report the NPC as
        // arrived before its create finished.
        assert!(!avatar.body.child_agent());
        assert!(avatar.body.is_child());
        // No viewer entry, so no local id, no session and no circuit.
        assert!(!scene.viewers.contains_key(&npc));
        assert!(!scene.viewer_order().iter().any(|(other, _)| *other == npc));
        // The login beside it is still a user.
        assert_eq!(
            scene.presences.get(&user).unwrap().presence,
            crate::npc::PresenceType::User
        );
        // Seating an NPC puts nothing on the viewer's feed: the presence is
        // absent from what a viewer would be told about the region.
        assert!(feed.take_avatar_packets(usize::MAX).is_empty());
    }

    /// Q627: `AddRegion` registers `INPCModule` only while `Enabled`
    /// (`NPCModule.cs` 78–82), so a region whose `[NPC]` section is missing or
    /// false has no create path, and the seat refuses: the answer is `None` and
    /// nothing is seated. The same seat on the shipped section seats. The
    /// refusal is not a bound, so it reports no limit id.
    #[test]
    fn an_npc_module_off_seats_nothing() {
        for (config, seated) in [
            (crate::npc::NpcModuleConfig::disabled(), false),
            (
                crate::npc::NpcModuleConfig {
                    enabled: false,
                    ..crate::npc::NpcModuleConfig::default()
                },
                false,
            ),
            (crate::npc::NpcModuleConfig::default(), true),
        ] {
            let mut scene = bare_scene();
            let npc = Uuid::from_u128(6272);
            // The request takes the config by value, so the message keeps its
            // own copy of the spelling.
            let label = format!("{config:?}");
            let (config_tx, installed) = pending();
            assert!(answer(
                Request::NpcConfig {
                    config,
                    reply: config_tx,
                },
                &mut scene,
                None,
                &[],
                0,
                no_physics(),
            ));
            installed.blocking_wait().unwrap();

            let (reply, stored) = pending();
            assert!(answer(
                Request::AddNpc {
                    agent: npc,
                    pose: pose_at([128.0, 130.0, 25.0]),
                    reply,
                },
                &mut scene,
                None,
                &[],
                0,
                no_physics(),
            ));
            assert_eq!(
                stored.blocking_wait().unwrap(),
                seated.then_some(pose_at([128.0, 130.0, 25.0])),
                "the module is enabled {label}"
            );
            assert_eq!(
                scene.presences.contains_key(&npc),
                seated,
                "the module is enabled {label}"
            );
        }
    }

    /// Q627 through the real path: the resolved section is installed on the
    /// frame thread before logins (`main.rs` calls `set_npc_config` once at
    /// startup), and the seat answers back through that thread. With the module
    /// off the answer is `None`; with the shipped section it is the kept
    /// record. A `set_npc_config` that never reached the module would answer
    /// the same both times.
    #[test]
    fn the_frame_thread_seats_an_npc_only_while_the_module_is_on() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let npc = Uuid::from_u128(6273);

        frame
            .set_npc_config(crate::npc::NpcModuleConfig::disabled())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(
            frame
                .add_npc(npc, pose_at([130.0, 130.0, 25.0]))
                .unwrap()
                .blocking_wait()
                .unwrap(),
            None,
            "a disabled module seats nothing"
        );

        frame
            .set_npc_config(crate::npc::NpcModuleConfig::default())
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(
            frame
                .add_npc(npc, pose_at([130.0, 130.0, 25.0]))
                .unwrap()
                .blocking_wait()
                .unwrap(),
            Some(pose_at([130.0, 130.0, 25.0])),
            "the shipped section seats"
        );
    }

    /// The agent ids of the full updates, appearances, animations, kills and
    /// create-update replies, in the order a feed holds them.
    fn packet_kinds(feed: &ViewerFeed) -> Vec<(char, u128)> {
        feed.take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                AvatarPacket::Full(full) => Some(('F', full.agent.as_u128())),
                AvatarPacket::Appearance { agent, .. } => Some(('A', agent.as_u128())),
                AvatarPacket::Animations { agent, .. } => Some(('M', agent.as_u128())),
                AvatarPacket::Kill(ids) => Some(('K', u128::from(ids[0]))),
                AvatarPacket::CreateUpdate(packet) => {
                    Some(('C', packet.agent_data.agent_id.as_u128()))
                }
                // The frame thread's clock decides when a minimap list, a stats
                // report or a heal tick's send falls (Q572: 1344–1358).
                // The money answers (Q614, Q615) fall on a viewer's own
                // request, never on an arrival.
                AvatarPacket::CameraConstraint(_)
                | AvatarPacket::Coarse(_)
                | AvatarPacket::Alert(_)
                | AvatarPacket::AgentAlert(_)
                | AvatarPacket::SimStats(_)
                | AvatarPacket::EconomyData(_)
                | AvatarPacket::MoneyBalanceReply(_)
                // A given offer's instant message (Q625) falls on the
                // recipient alone, never on an arrival.
                | AvatarPacket::InstantMessage(_)
                | AvatarPacket::Health(_)
                | AvatarPacket::PayPriceReply(_) => None,
            })
            .collect()
    }

    /// `CompleteMovement` sends the newcomer's full update, then its
    /// appearance and its animations, to each viewer already there, a
    /// child's included. The newcomer learns of the
    /// other root at its `SendInitialData`: the reply, the seeds, four frames.
    #[test]
    fn an_arrival_is_announced_and_the_newcomer_hears_of_the_others() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let first = Uuid::from_u128(60);
        let second = Uuid::from_u128(61);
        let (_, first_feed, _) = attach(&frame, first);
        login(&frame, first, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, first);
        // Its own full update and appearance are the circuit's; its
        // animations follow them (`SendAnimPackToAgent`).
        assert_eq!(packet_kinds(&first_feed), [('M', 60)]);
        // A viewer whose avatar is away here (a child) hears of arrivals
        // too: `CompleteMovement` loops over every presence.
        let child = Uuid::from_u128(59);
        let (_, child_feed, _) = attach(&frame, child);
        login(&frame, child, pose_at([130.0, 128.0, 25.0]));
        reuse(&frame, child);
        frame.set_child(child, true).unwrap();
        let _ = first_feed.take_avatar_packets(usize::MAX);
        let _ = child_feed.take_avatar_packets(usize::MAX);
        let (_, second_feed, second_seeds) = attach(&frame, second);
        login(&frame, second, pose_at([120.0, 128.0, 25.0]));
        // The newcomer turns to the arrival look before it is announced.
        let look = [0.99, 0.042, 0.0];
        let arrived = frame
            .arrive(second, pose_at([1.0, 1.0, 1.0]), look)
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(arrived.rotation, look_rotation(look));
        assert_eq!(packet_kinds(&child_feed), [('F', 61), ('A', 61), ('M', 61)]);
        let announced = first_feed.take_avatar_packets(usize::MAX);
        assert_eq!(announced.len(), 3);
        let AvatarPacket::Full(full) = &announced[0] else {
            panic!("the full update comes first");
        };
        assert_eq!(full.agent, second);
        assert_eq!(full.position, [120.0, 128.0, 25.0]);
        assert_eq!(full.velocity, [0.0; 3]);
        assert_eq!(full.collision_plane, UNIT_W);
        assert_eq!(full.rotation, look_rotation(look));
        assert_eq!(full.look.first_name, "61");
        assert!(matches!(
            &announced[1],
            AvatarPacket::Appearance { agent, .. } if *agent == second
        ));
        // A new set: `STAND` sequence 1, no object.
        let standing = vec![Anim {
            animation: crate::animation::STAND,
            sequence: 1,
            object_id: Uuid::nil(),
        }];
        assert_eq!(
            announced[2],
            AvatarPacket::Animations {
                agent: second,
                animations: standing.clone()
            }
        );
        assert_eq!(
            second_feed.take_avatar_packets(usize::MAX),
            [AvatarPacket::Animations {
                agent: second,
                animations: standing
            }]
        );
        // The wait: the reply and the seeds, then four frames. The frame
        // thread ticks on the wall clock, so the test does not count frames
        // by sleeping. The counter is read before the reply is posted, so
        // every frame of the wait comes after that reading; the packets are
        // queued in a tick that is already counted when the counter is read
        // after them.
        second_seeds.store(true, Ordering::Release);
        let before = frames(&frame);
        frame.handshake_reply(second, 0x7).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let sent = loop {
            let kinds = packet_kinds(&second_feed);
            if !kinds.is_empty() {
                break kinds;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "SendInitialData never ran"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        let seen = frames(&frame);
        assert_eq!(sent, [('F', 60), ('A', 60), ('M', 60)]);
        assert!(
            seen >= before + 4,
            "SendInitialData ran {} frames after the reply, before the fourth",
            seen - before
        );
        // Once only.
        wait_frames(&frame, 3);
        assert!(packet_kinds(&second_feed).is_empty());
        assert!(packet_kinds(&first_feed).is_empty());
        assert!(packet_kinds(&child_feed).is_empty());
    }

    /// `SendOtherAgentsAvatarFullToMe` names root agents only.
    #[test]
    fn initial_data_skips_a_child_and_an_avatar_not_yet_arrived() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let child = Uuid::from_u128(62);
        let waiting = Uuid::from_u128(63);
        let newcomer = Uuid::from_u128(64);
        attach(&frame, child);
        login(&frame, child, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, child);
        frame.set_child(child, true).unwrap();
        attach(&frame, waiting);
        login(&frame, waiting, pose_at([128.0, 128.0, 25.0]));
        let (_, feed, seeds) = attach(&frame, newcomer);
        login(&frame, newcomer, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, newcomer);
        assert_eq!(packet_kinds(&feed), [('M', newcomer.as_u128())]);
        seeds.store(true, Ordering::Release);
        frame.handshake_reply(newcomer, 0x7).unwrap();
        wait_frames(&frame, 7);
        assert!(packet_kinds(&feed).is_empty());
    }

    /// `RemoveClient` kills a root on every remaining viewer and drops the
    /// terse update still waiting for it there. A child leaves no kill.
    #[test]
    fn a_root_that_leaves_is_killed_on_the_others_and_a_child_is_not() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let staying = Uuid::from_u128(65);
        let leaving = Uuid::from_u128(66);
        let child = Uuid::from_u128(67);
        let (_, feed, _) = attach(&frame, staying);
        let (leaving_id, _, _) = attach(&frame, leaving);
        let (child_id, _, _) = attach(&frame, child);
        for agent in [staying, leaving, child] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
            reuse(&frame, agent);
        }
        frame.set_child(child, true).unwrap();
        let _ = feed.take_avatar_packets(usize::MAX);
        feed.offer_terse(1, leaving_id);
        frame.remove(leaving).unwrap().blocking_wait().unwrap();
        assert_eq!(packet_kinds(&feed), [('K', u128::from(leaving_id))]);
        assert!(
            !feed.has_updates(),
            "the kill drops the waiting terse update"
        );
        frame.remove(child).unwrap().blocking_wait().unwrap();
        assert!(
            packet_kinds(&feed).is_empty(),
            "no kill for child {child_id}"
        );
    }

    /// `MakeChildAgent` kills the avatar on root viewers with no child in the
    /// destination. Out of view range, `HasMovedAway(false)` first kills it
    /// on every other viewer and every other root on its own viewer.
    #[test]
    fn a_hop_away_kills_where_the_destination_is_unknown() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let hopper = Uuid::from_u128(68);
        let knows = Uuid::from_u128(69);
        let unaware = Uuid::from_u128(70);
        let (hopper_id, hopper_feed, _) = attach(&frame, hopper);
        let (knows_id, knows_feed, _) = attach(&frame, knows);
        let (unaware_id, unaware_feed, _) = attach(&frame, unaware);
        for agent in [hopper, knows, unaware] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
            reuse(&frame, agent);
        }
        for feed in [&hopper_feed, &knows_feed, &unaware_feed] {
            let _ = feed.take_avatar_packets(usize::MAX);
        }
        frame.set_child(hopper, true).unwrap();
        let near = MovedAway {
            near: true,
            known_by: vec![knows],
        };
        frame
            .moved_away(hopper, near)
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(packet_kinds(&knows_feed).is_empty());
        assert_eq!(packet_kinds(&unaware_feed), [('K', u128::from(hopper_id))]);
        assert!(packet_kinds(&hopper_feed).is_empty());
        let far = MovedAway {
            near: false,
            known_by: vec![knows],
        };
        frame
            .moved_away(hopper, far)
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(packet_kinds(&knows_feed), [('K', u128::from(hopper_id))]);
        assert_eq!(
            packet_kinds(&unaware_feed),
            [('K', u128::from(hopper_id)), ('K', u128::from(hopper_id))]
        );
        assert_eq!(
            packet_kinds(&hopper_feed),
            [('K', u128::from(knows_id)), ('K', u128::from(unaware_id))]
        );
    }

    /// GridUser's logout reads the walked position and `Lookat`, the camera
    /// at axis with Z dropped and normalised.
    #[test]
    fn leaving_reports_the_position_and_the_flattened_look() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(48);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, agent);
        let mut update = walking_update(clock_ms(Instant::now()), 2, 0);
        // Not a unit axis: C# stores it as sent (TB86).
        update.camera_at = [0.3, 0.7, 0.2];
        frame.agent_update(agent, update).unwrap();
        wait_frames(&frame, 2);
        let stored = read(&frame, agent);
        let leaving = frame
            .remove(agent)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap();
        assert_eq!(leaving.position, stored.position);
        assert_eq!(leaving.look_at, look_at([0.3, 0.7, 0.2]));
    }

    #[test]
    fn the_frame_thread_returns_the_height() {
        let mut plain = Vec::new();
        plain.extend_from_slice(&16i32.to_le_bytes());
        plain.extend_from_slice(&16i32.to_le_bytes());
        for _ in 0..256 {
            plain.extend_from_slice(&21.0f32.to_le_bytes());
        }
        let map = Heightmap::from_blob(22, &plain, 16, 16).unwrap();
        let frame = TerrainFrame::start(map).unwrap();
        let ground = frame.ground(4.0, 4.0).unwrap().blocking_wait().unwrap();
        assert_eq!(ground, 21.0);
        assert!((landed_z(10.0, ground) - (21.0 + 0.01 + 0.8)).abs() < f32::EPSILON);
        assert_eq!(frame.layers().unwrap().blocking_wait().unwrap().len(), 1);
    }

    /// A scene driven by hand, without the frame thread, so the frame count
    /// is exact.
    fn bare_scene() -> Scene {
        let (backup_tx, backup_rx) = backup_channel();
        let (take_tx, take_rx) = take_channel();
        let (test_cross_tx, test_cross_rx) = cross_channel();
        Scene {
            presences: HashMap::new(),
            viewers: HashMap::new(),
            board: AvatarBoard::default(),
            local_ids: Arc::default(),
            watch: Arc::new(ChildWatch::new()),
            parcels: None,
            parcel_out: None,
            parcel_region: crate::parcels::ParcelRegion::default(),
            give_out: None,
            im_region_id: Uuid::nil(),
            im_parent_estate_id: inventory_transfer::DEFAULT_PARENT_ESTATE_ID,
            money: crate::money::MoneyModule::default(),
            npc: crate::npc::NpcModule::default(),
            groups: Arc::default(),
            parcel_seq: HashMap::new(),
            objects: Arc::default(),
            fly_slow: false,
            use_trash_on_delete: true,
            interest: crate::culling::CullSettings {
                enabled: false,
                interval_ms: 5000.0,
                distance: 32.0,
                region_x: 256,
                region_y: 256,
                viewer_cache: true,
            },
            water_height: rez::DEFAULT_WATER_HEIGHT,
            water_pending: None,
            inertia_pending: Vec::new(),
            inertia_forwarded: Vec::new(),
            allow_damage: false,
            damage_listener: None,
            rez_follow: Mutex::new(Vec::new()),
            rez_follow_hold: false,
            physics_enabled: true,
            held_rays: Vec::new(),
            camera_supported: false,
            camera_out: Vec::new(),
            camera_waiting: Vec::new(),
            physics_placed: HashMap::new(),
            held_bodies: Vec::new(),
            pending_rays: 0,
            held_answered_pose: None,
            time_dilation: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            appearance: HashMap::new(),
            save_tx: None,
            script_clock: FrameScriptClock::idle(),
            backup: crate::persist::BackupPolicy {
                use_backup: false,
                periodic: false,
                ..crate::persist::BackupPolicy::default()
            },
            backup_tx,
            _backup_hold: Some(backup_rx),
            backup_stopped: false,
            take_tx,
            _take_hold: Some(take_rx),
            take_waiting: Arc::new(AtomicUsize::new(0)),
            cross_tx: test_cross_tx,
            _cross_hold: Some(test_cross_rx),
            crossings: HashMap::new(),
            // An empty ini leaves the module inert: no `[Wind]` section, as
            // the pin's `Initialise` leaves `m_enabled` false.
            wind: crate::wind::WindModule::new(&Config::default(), "", None),
        }
    }

    fn open_viewer(
        scene: &mut Scene,
        agent: Uuid,
        open: bool,
    ) -> (Arc<ViewerFeed>, Arc<AtomicBool>) {
        // ViaLogin. SendInitialData does not request a second overlay.
        open_viewer_flags(scene, agent, open, 1 << 7)
    }

    /// A viewer attached with `IsViewerUIGod`: the parcel-hide exception.
    fn open_viewer_god(
        scene: &mut Scene,
        agent: Uuid,
        open: bool,
    ) -> (Arc<ViewerFeed>, Arc<AtomicBool>) {
        open_viewer_god_flags(scene, agent, open, 1 << 7, true)
    }

    fn open_viewer_flags(
        scene: &mut Scene,
        agent: Uuid,
        open: bool,
        teleport_flags: u32,
    ) -> (Arc<ViewerFeed>, Arc<AtomicBool>) {
        open_viewer_god_flags(scene, agent, open, teleport_flags, false)
    }

    fn open_viewer_god_flags(
        scene: &mut Scene,
        agent: Uuid,
        open: bool,
        teleport_flags: u32,
        god: bool,
    ) -> (Arc<ViewerFeed>, Arc<AtomicBool>) {
        let feed = Arc::new(ViewerFeed::new(scene.board.clone()));
        let circuit_open = Arc::new(AtomicBool::new(open));
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(AtomicBool::new(false)),
            circuit_open: Arc::clone(&circuit_open),
            look: look_of(&agent.as_u128().to_string()),
            teleport_flags,
            rights: DeleteRights::default(),
            viewer_god: god,
        };
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Attach { agent, link, reply },
            scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        (feed, circuit_open)
    }

    /// Handshake, seeds, then four frames. The fourth runs `SendInitialData`.
    /// Zero teleport flags request another land pass. ViaLogin does not.
    /// A second reply after that frame does not request another pass.
    #[test]
    fn send_initial_data_requests_land_only_when_teleport_flags_are_zero() {
        for flags in [0, 1 << 7] {
            let mut scene = bare_scene();
            let agent = Uuid::from_u128(1);
            let (feed, _) = open_viewer_flags(&mut scene, agent, true, flags);
            scene
                .viewers
                .get(&agent)
                .unwrap()
                .link
                .seeds_sent
                .store(true, Ordering::Release);
            apply(Inbound::HandshakeReply { agent, flags: 0x7 }, &mut scene);
            for _ in 0..3 {
                update_presences(&mut scene);
                assert!(!feed.take_land_pass());
            }
            update_presences(&mut scene);
            assert_eq!(feed.take_land_pass(), flags == 0);
            // A second reply must not re-arm the gate. One frame cannot
            // reach SendInitialData; four frames can.
            apply(Inbound::HandshakeReply { agent, flags: 0x7 }, &mut scene);
            for _ in 0..4 {
                update_presences(&mut scene);
                assert!(!feed.take_land_pass());
            }
        }
    }

    /// A scene with the wind module built from `text` as the region ini.
    fn wind_scene(text: &str) -> Scene {
        let mut scene = bare_scene();
        let config = ferroan_config::Config::parse(text).unwrap();
        scene.wind = crate::wind::WindModule::new(&config, "Test Region", None);
        scene
    }

    /// The frame's wind update reaches every open viewer's feed on the
    /// module's rate: frame 0 is due, then every `rate` frames. The packet is
    /// the wind `LayerData` (type 0x37), and SimpleRandomWind changes the
    /// matrix every update, so consecutive sends differ. A closed viewer and
    /// a region without `[Wind]` get nothing.
    #[test]
    fn the_frame_sends_the_wind_packet_on_its_rate_to_every_open_viewer() {
        let mut scene = wind_scene("[Wind]\nenabled = true\nwind_update_rate = 3\n");
        let agent = Uuid::from_u128(7);
        let (feed, _) = open_viewer(&mut scene, agent, true);
        scene.send_wind();
        let first = feed.take_wind().expect("the first frame is due");
        assert_eq!(first.kind, 0x37);
        assert!(first.data.len() > 4);
        // Frames 1 and 2 of rate 3 are not due.
        scene.send_wind();
        assert!(feed.take_wind().is_none());
        scene.send_wind();
        assert!(feed.take_wind().is_none());
        // Frame 3 is due, and the changed matrix gives new bytes.
        scene.send_wind();
        let second = feed.take_wind().expect("frame 3 is due");
        assert_ne!(second.data, first.data);

        // A closed viewer gets nothing.
        let mut closed_scene = wind_scene("[Wind]\nenabled = true\n");
        let closed = Uuid::from_u128(8);
        let (feed, _) = open_viewer_flags(&mut closed_scene, closed, false, 1 << 7);
        closed_scene.send_wind();
        assert!(feed.take_wind().is_none());

        // No `[Wind]` section: the module stays inert.
        let mut scene = bare_scene();
        let agent = Uuid::from_u128(9);
        let (feed, _) = open_viewer(&mut scene, agent, true);
        scene.send_wind();
        assert!(feed.take_wind().is_none());
    }

    /// The tick's own hook: the test above calls `send_wind` directly, and
    /// this one runs `tick` the way the frame thread does, so the OnFrame
    /// line inside `tick` — the hook the whole row depends on — is covered.
    /// Removing that line turns this test red and leaves the one above green.
    #[test]
    fn the_frame_tick_runs_the_wind_hook_to_the_open_viewer() {
        let mut scene = wind_scene("[Wind]\nenabled = true\nwind_update_rate = 1\n");
        let agent = Uuid::from_u128(7);
        let (feed, _) = open_viewer(&mut scene, agent, true);
        // Rate 1: every tick is due, and the matrix changes each update.
        let frames = tick(&mut scene, None, 0);
        let first = feed.take_wind().expect("the tick's wind frame is due");
        assert_eq!(first.kind, 0x37);
        assert!(first.data.len() > 4);
        tick(&mut scene, None, frames);
        let second = feed.take_wind().expect("the next tick is due");
        assert_ne!(second.data, first.data);
    }

    /// One owned cube with a wind volume created for its UUID, in a scene
    /// whose `[Weather]` store is on. Every path that drops a group from the
    /// scene ends the volume with it, as `DeleteSceneObject`'s removal event
    /// does at the pin.
    fn wind_volume_scene(die_at_edge: bool) -> (Scene, Uuid, Uuid) {
        let owner = Uuid::from_u128(1);
        let root_uuid = Uuid::from_u128(0x41);
        let mut group = cube(0x41, [128.0, 128.0, 25.0]);
        group.parts[0].owner_id = owner;
        group.parts[0].last_owner_id = owner;
        group.parts[0].die_at_edge = die_at_edge;
        let mut scene = object_scene(
            vec![group],
            crate::culling::settings(false, true, 5000.0, 32.0),
        );
        let config =
            ferroan_config::Config::parse("[Wind]\nenabled = true\n[Weather]\nenabled = true\n")
                .unwrap();
        scene.wind = crate::wind::WindModule::new(&config, "Test Region", None);
        let spec = crate::wind_volumes::WindVolumeSpec {
            shape: crate::wind_volumes::WindVolumeShape::Sphere,
            center: [128.0, 128.0, 25.0],
            radius: 10.0,
            falloff_start: 0.5,
            height: 0.0,
            lifetime_seconds: 60.0,
            velocity: [1.0, 0.0, 0.0],
        };
        assert_eq!(scene.wind.wind_volumes().create(root_uuid, owner, &spec), 1);
        (scene, root_uuid, owner)
    }

    /// The viewer and presence the take and delete paths check rights
    /// against: an attached viewer for `agent`, posed at the cube.
    fn wind_owner_present(scene: &mut Scene, owner: Uuid) -> Arc<ViewerFeed> {
        let feed = open_stored_viewer(scene, owner);
        let (reply, pose) = pending();
        assert!(answer(
            Request::Pose {
                agent: owner,
                pose: pose_at([128.0, 128.0, 25.0]),
                owner: Uuid::nil(),
                reply,
            },
            scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let _ = pose.blocking_wait();
        feed
    }

    /// A deleted root ends the wind volumes of its UUID, as
    /// `DeleteSceneObject`'s removal event ends them.
    #[test]
    fn a_deleted_object_ends_its_wind_volumes() {
        let (mut scene, root_uuid, owner) = wind_volume_scene(false);
        let _feed = wind_owner_present(&mut scene, owner);
        let root_local = scene.objects.root_of_uuid(root_uuid).unwrap();
        apply(
            Inbound::DeRezDelete {
                agent: owner,
                destination_id: Uuid::nil(),
                local_ids: vec![root_local],
            },
            &mut scene,
        );
        assert_eq!(scene.wind.wind_volumes().count(), 0);
    }

    /// A Delete without trash goes through `delete_without_trash`, and its
    /// wind volumes end with that delete too.
    #[test]
    fn a_trashless_delete_ends_its_wind_volumes() {
        let (mut scene, root_uuid, owner) = wind_volume_scene(false);
        scene.use_trash_on_delete = false;
        let _feed = wind_owner_present(&mut scene, owner);
        let root = scene.objects.root_of_uuid(root_uuid).unwrap();
        apply(
            Inbound::DeRezDelete {
                agent: owner,
                destination_id: Uuid::nil(),
                local_ids: vec![root],
            },
            &mut scene,
        );
        assert!(scene.objects.view(root).is_none());
        assert_eq!(scene.wind.wind_volumes().count(), 0);
    }

    /// A group that crosses out is deleted by the crossing, and its wind
    /// volumes end with that delete.
    #[test]
    fn a_crossed_out_group_ends_its_wind_volumes() {
        let (mut scene, root_uuid, _owner) = wind_volume_scene(false);
        let root = scene.objects.root_of_uuid(root_uuid).unwrap();
        scene.start_crossing(root, [264.0, 128.0, 40.0]);
        assert!(scene.crossings.contains_key(&root));
        scene.finish_crossing(root, true);
        assert!(scene.objects.view(root).is_none());
        assert_eq!(scene.wind.wind_volumes().count(), 0);
    }

    /// A die-at-edge root is deleted where it stands, with a kill, and its
    /// wind volumes end with the delete.
    #[test]
    fn a_die_at_edge_group_ends_its_wind_volumes() {
        let (mut scene, root_uuid, _owner) = wind_volume_scene(true);
        let root = scene.objects.root_of_uuid(root_uuid).unwrap();
        scene.start_crossing(root, [264.0, 128.0, 40.0]);
        assert!(scene.objects.view(root).is_none());
        assert_eq!(scene.wind.wind_volumes().count(), 0);
    }

    /// A Take without a copy deletes the group in the frame, and its wind
    /// volumes end with the delete.
    #[test]
    fn a_taken_group_ends_its_wind_volumes() {
        let (mut scene, root_uuid, owner) = wind_volume_scene(false);
        let _feed = wind_owner_present(&mut scene, owner);
        let root = scene.objects.root_of_uuid(root_uuid).unwrap();
        apply(
            Inbound::DeRezTake {
                agent: owner,
                take_copy: false,
                destination_id: Uuid::nil(),
                local_ids: vec![root],
            },
            &mut scene,
        );
        assert!(scene.objects.view(root).is_none());
        assert_eq!(scene.wind.wind_volumes().count(), 0);
    }

    /// The follow-up after arrival, the zero-flag gate and a GlobalID change
    /// each queue one element. `Arrive` itself queues none. Heights are the
    /// samples stored at land load, so the bytes match the Q61a files. A held
    /// login, a same-parcel move, the teleport itself and a child send nothing.
    #[tokio::test]
    async fn parcel_properties_follow_arrival_the_gate_and_a_walk() {
        let parcels = loaded_region_parcels().await;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/parcel-properties");
        let arrival = std::fs::read(root.join("arrival.bin")).unwrap();
        let walk = std::fs::read(root.join("walk.bin")).unwrap();

        let mut scene = scene_with(&parcels);
        let sent = record_parcels(&mut scene);
        let agent = Uuid::from_u128(1);
        let _ = open_viewer_flags(&mut scene, agent, true, 1 << 7);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Pose {
                agent,
                pose: pose_at([128.0, 128.0, 25.0]),
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        note_parcel_crossings(&mut scene);
        assert!(sent.lock().unwrap().is_empty());
        arrive_in(&mut scene, agent, [128.0, 128.0, 25.0]);
        assert!(sent.lock().unwrap().is_empty());
        scene.send_parcel_at(agent);
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            std::slice::from_ref(&arrival)
        );
        // The walk runs after initial data. Flags are not zero, so this
        // queues no second element.
        arm_initial(&mut scene, agent);
        assert_eq!(sent.lock().unwrap().len(), 1);

        scene.presences.get_mut(&agent).unwrap().pose.position = [120.0, 128.0, 25.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(sent.lock().unwrap().len(), 1);

        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Teleport {
                agent,
                request: LocalTeleport {
                    position: [6.0, 2.0, 30.0],
                    look_at: [1.0, 0.0, 0.0],
                    half_height: 1.0,
                    default_landing: [128.0, 128.0, 23.0],
                    size_x: 256.0,
                    size_y: 256.0,
                    flags: 0,
                },
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(sent.lock().unwrap().len(), 1);
        note_parcel_crossings(&mut scene);
        {
            let queued = sent.lock().unwrap();
            assert_eq!(queued.len(), 2);
            assert!(
                queued[1]
                    .windows(b"<key>Name</key><string>West</string>".len())
                    .any(|window| window == b"<key>Name</key><string>West</string>")
            );
            assert!(
                queued[1]
                    .windows(b"<key>SequenceID</key><integer />".len())
                    .any(|window| window == b"<key>SequenceID</key><integer />")
            );
        }

        scene.presences.get_mut(&agent).unwrap().pose.position = [10.0, 2.0, 30.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(sent.lock().unwrap().last().unwrap(), &walk);
        note_parcel_crossings(&mut scene);
        assert_eq!(sent.lock().unwrap().len(), 3);

        scene
            .presences
            .get_mut(&agent)
            .unwrap()
            .body
            .set_child(true);
        scene.presences.get_mut(&agent).unwrap().pose.position = [128.0, 128.0, 25.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(sent.lock().unwrap().len(), 3);

        let mut gated = scene_with(&parcels);
        let gated_sent = record_parcels(&mut gated);
        let root_agent = Uuid::from_u128(2);
        let (feed, _) = open_viewer_flags(&mut gated, root_agent, true, 0);
        arrive_in(&mut gated, root_agent, [128.0, 128.0, 25.0]);
        assert!(gated_sent.lock().unwrap().is_empty());
        gated.send_parcel_at(root_agent);
        arm_initial(&mut gated, root_agent);
        {
            let queued = gated_sent.lock().unwrap();
            assert_eq!(queued.len(), 2);
            assert_eq!(queued[0], arrival);
            assert_eq!(queued[1], arrival);
        }
        assert!(feed.take_land_pass());

        let mut login = scene_with(&parcels);
        let login_sent = record_parcels(&mut login);
        let login_agent = Uuid::from_u128(3);
        let (feed, _) = open_viewer_flags(&mut login, login_agent, true, 1 << 7);
        arrive_in(&mut login, login_agent, [128.0, 128.0, 25.0]);
        assert!(login_sent.lock().unwrap().is_empty());
        login.send_parcel_at(login_agent);
        arm_initial(&mut login, login_agent);
        assert_eq!(login_sent.lock().unwrap().as_slice(), &[arrival]);
        assert!(!feed.take_land_pass());
    }

    /// The send path reads the installed region and the admitted groups.
    /// Bonus 2 makes West's max prims 7. Restrict pushing sets the push
    /// override. The two-part group on West is the owner's count.
    #[tokio::test]
    async fn a_west_send_uses_bonus_push_override_and_the_stored_tally() {
        let parcels = loaded_region_parcels().await;
        let owner = parcels.at_metres(6.0, 2.0).unwrap().owner;
        let mut scene = scene_with(&parcels);
        scene.parcel_region =
            crate::parcels::ParcelRegion::from_handshake(1 << 22, 2.0, 15_000, false, false);
        let mut root = crate::xml::blank_part();
        root.owner_id = owner;
        root.group_position = [6.0, 2.0, 30.0];
        root.shape.pcode = 9;
        let child = crate::xml::blank_part();
        scene.groups = Arc::new(vec![crate::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        }]);
        let sent = record_parcels(&mut scene);
        let agent = Uuid::from_u128(9);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Pose {
                agent,
                pose: pose_at([6.0, 2.0, 30.0]),
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        {
            let avatar = scene.presences.get_mut(&agent).unwrap();
            avatar.body.set_actor(true);
            avatar.body.set_child(false);
        }
        scene.send_parcel_at(agent);
        let xml = String::from_utf8(sent.lock().unwrap()[0].clone()).unwrap();
        assert!(
            xml.contains("<key>Name</key><string>West</string>"),
            "{xml}"
        );
        // The stored West is 48 m², so bonus 2 is 22. A 16 m² West is 7.
        assert!(
            xml.contains("<key>MaxPrims</key><integer>22</integer>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>ParcelPrimBonus</key><real>2</real>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>RegionPushOverride</key><boolean>1</boolean>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>OwnerPrims</key><integer>2</integer>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>TotalPrims</key><integer>2</integer>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>SimWideTotalPrims</key><integer>2</integer>"),
            "{xml}"
        );
        assert!(xml.contains("<key>SelectedPrims</key><integer />"), "{xml}");
    }

    /// West at 7.8 m, East at 8.2 m. The step is 0.4 m, so no element is
    /// queued and the last significant position stays put. 8.4 m is 0.6 m
    /// from that position and does queue East. A longer step while initial
    /// data is still owed also queues nothing.
    #[tokio::test]
    async fn a_crossing_under_half_a_metre_sends_nothing() {
        let parcels = loaded_region_parcels().await;
        let mut scene = scene_with(&parcels);
        let sent = record_parcels(&mut scene);
        let agent = Uuid::from_u128(11);
        let _ = open_viewer_flags(&mut scene, agent, true, 1 << 7);
        arrive_in(&mut scene, agent, [7.8, 2.0, 30.0]);
        assert!(sent.lock().unwrap().is_empty());
        scene.send_parcel_at(agent);
        let arrived = sent.lock().unwrap().len();
        assert_eq!(arrived, 1);
        scene.presences.get_mut(&agent).unwrap().pose.position = [8.4, 2.0, 30.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(sent.lock().unwrap().len(), arrived);
        assert_eq!(
            scene.presences.get(&agent).unwrap().last_move,
            [7.8, 2.0, 30.0]
        );
        scene.presences.get_mut(&agent).unwrap().pose.position = [7.8, 2.0, 30.0];
        arm_initial(&mut scene, agent);
        assert_eq!(sent.lock().unwrap().len(), arrived);

        scene.presences.get_mut(&agent).unwrap().pose.position = [8.2, 2.0, 30.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(sent.lock().unwrap().len(), arrived);
        assert_eq!(
            scene.presences.get(&agent).unwrap().last_move,
            [7.8, 2.0, 30.0]
        );

        scene.presences.get_mut(&agent).unwrap().pose.position = [8.4, 2.0, 30.0];
        note_parcel_crossings(&mut scene);
        let queued = sent.lock().unwrap();
        assert_eq!(queued.len(), arrived + 1);
        assert!(
            queued
                .last()
                .unwrap()
                .windows(b"<key>Name</key><string>East</string>".len())
                .any(|window| window == b"<key>Name</key><string>East</string>")
        );
    }

    /// A return-slot child at the zero-flag gate gets the land pass and no
    /// element. Either the child check on the send or the root check on the
    /// gate is enough to keep the element out.
    #[tokio::test]
    async fn a_child_at_the_gate_gets_a_land_pass_and_no_element() {
        let parcels = loaded_region_parcels().await;
        let mut scene = scene_with(&parcels);
        let sent = record_parcels(&mut scene);
        let agent = Uuid::from_u128(12);
        let (feed, _) = open_viewer_flags(&mut scene, agent, true, 0);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Pose {
                agent,
                pose: pose_at([6.0, 2.0, 30.0]),
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        scene
            .presences
            .get_mut(&agent)
            .unwrap()
            .body
            .set_child(true);
        arm_initial(&mut scene, agent);
        assert!(sent.lock().unwrap().is_empty());
        assert!(feed.take_land_pass());
    }

    /// The constructor samples the heightmap it is given. A flat map sampled
    /// afterwards is a different box, and the frame keeps the first one.
    #[tokio::test]
    async fn with_object_settings_stores_the_load_time_box() {
        let height = crate::InitialTerrain::PinheadIsland
            .generate(256, 256)
            .unwrap();
        let raw = region_parcel_map().await;
        let mut expected = region_parcel_map().await;
        expected.update_geometry(Some(&height));
        let mut later = region_parcel_map().await;
        let flat = crate::Heightmap::from_cells(256, 256, vec![3.0; 256 * 256]);
        later.update_geometry(Some(&flat));
        let frame = TerrainFrame::with_object_settings(
            Some(height),
            Some(raw),
            Arc::default(),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let stored = frame.parcels().unwrap();
        assert_eq!(stored.parcels().len(), expected.parcels().len());
        let mut differed = false;
        for ((got, want), flat_parcel) in stored
            .parcels()
            .iter()
            .zip(expected.parcels())
            .zip(later.parcels())
        {
            assert_eq!(got.aabb_min, want.aabb_min, "{}", got.name);
            assert_eq!(got.aabb_max, want.aabb_max, "{}", got.name);
            if got.aabb_min != flat_parcel.aabb_min || got.aabb_max != flat_parcel.aabb_max {
                differed = true;
            }
        }
        assert!(differed);
    }

    /// One cell, the two-parcel span and a snap reuse the land sequence.
    /// An out-of-range bound sends nothing.
    #[tokio::test]
    async fn a_parcel_request_sends_the_captured_cell_and_span() {
        let parcels = loaded_region_parcels().await;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/parcel-properties");
        let cell = std::fs::read(root.join("request-cell.bin")).unwrap();
        let west = std::fs::read(root.join("request-span-west.bin")).unwrap();
        let east = std::fs::read(root.join("request-span-east.bin")).unwrap();
        let mut scene = scene_with(&parcels);
        let sent = record_parcels(&mut scene);
        let agent = uuid::uuid!("4f0c8d2e-7a51-4b8e-9c3d-2e6f1a0b7c55");
        let ask = |scene: &mut Scene, query: crate::parcels::PropertiesRequest| {
            let (reply, _answer) = oneshot::channel();
            assert!(answer(
                Request::ParcelProperties {
                    agent,
                    query,
                    reply
                },
                scene,
                None,
                &[],
                0,
                no_physics(),
            ));
        };
        ask(
            &mut scene,
            crate::parcels::PropertiesRequest {
                west: 5.0,
                south: 1.0,
                east: 6.0,
                north: 2.0,
                sequence_id: 7,
                snap_selection: false,
            },
        );
        assert_eq!(sent.lock().unwrap().as_slice(), &[cell]);
        sent.lock().unwrap().clear();
        ask(
            &mut scene,
            crate::parcels::PropertiesRequest {
                west: 4.0,
                south: 0.0,
                east: 12.0,
                north: 4.0,
                sequence_id: 8,
                snap_selection: false,
            },
        );
        assert_eq!(sent.lock().unwrap().as_slice(), &[west, east]);
        sent.lock().unwrap().clear();
        ask(
            &mut scene,
            crate::parcels::PropertiesRequest {
                west: 5.0,
                south: 1.0,
                east: 6.0,
                north: 2.0,
                sequence_id: 0,
                snap_selection: true,
            },
        );
        let snap = sent.lock().unwrap()[0].clone();
        let xml = String::from_utf8(snap).unwrap();
        assert!(
            xml.contains("<key>SequenceID</key><integer>8</integer>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>SnapSelection</key><boolean>1</boolean>"),
            "{xml}"
        );
        sent.lock().unwrap().clear();
        ask(
            &mut scene,
            crate::parcels::PropertiesRequest {
                west: -1.0,
                south: 0.0,
                east: 4.0,
                north: 4.0,
                sequence_id: 9,
                snap_selection: false,
            },
        );
        assert!(sent.lock().unwrap().is_empty());
    }

    /// A request stores sequence 8. Arrival stores 0, so the next snap reads 0.
    #[tokio::test]
    async fn an_arrival_resets_the_parcel_sequence_before_a_snap() {
        let parcels = loaded_region_parcels().await;
        let mut scene = scene_with(&parcels);
        let sent = record_parcels(&mut scene);
        let agent = uuid::uuid!("4f0c8d2e-7a51-4b8e-9c3d-2e6f1a0b7c55");
        let ask = |scene: &mut Scene, sequence_id: i32, snap_selection: bool| {
            let (reply, _answer) = oneshot::channel();
            assert!(answer(
                Request::ParcelProperties {
                    agent,
                    query: crate::parcels::PropertiesRequest {
                        west: 128.0,
                        south: 128.0,
                        east: 132.0,
                        north: 132.0,
                        sequence_id,
                        snap_selection,
                    },
                    reply,
                },
                scene,
                None,
                &[],
                0,
                no_physics(),
            ));
        };
        ask(&mut scene, 8, false);
        let requested = String::from_utf8(sent.lock().unwrap()[0].clone()).unwrap();
        assert!(
            requested.contains("<key>SequenceID</key><integer>8</integer>"),
            "{requested}"
        );
        sent.lock().unwrap().clear();
        arrive_in(&mut scene, agent, [128.0, 128.0, 25.0]);
        assert!(sent.lock().unwrap().is_empty());
        scene.send_parcel_at(agent);
        assert_eq!(sent.lock().unwrap().len(), 1);
        sent.lock().unwrap().clear();
        ask(&mut scene, 0, true);
        let snap = String::from_utf8(sent.lock().unwrap()[0].clone()).unwrap();
        assert!(snap.contains("<key>SequenceID</key><integer />"), "{snap}");
        assert!(
            !snap.contains("<key>SequenceID</key><integer>8</integer>"),
            "{snap}"
        );
    }

    /// Arrival uses the same text bound as a request and a walk (D127).
    #[tokio::test]
    async fn an_oversized_arrival_is_refused() {
        let mut map = region_parcel_map().await;
        let local_id = map.at_metres(128.0, 128.0).unwrap().local_id;
        map.set_description(local_id, "x".repeat(9_000));
        let parcels = Arc::new(map);
        let mut scene = scene_with(&parcels);
        let sent = record_parcels(&mut scene);
        let agent = Uuid::from_u128(21);
        let _ = open_viewer_flags(&mut scene, agent, true, 1 << 7);
        arrive_in(&mut scene, agent, [128.0, 128.0, 25.0]);
        assert!(sent.lock().unwrap().is_empty());
        let _guard = crate::parcels::limits_lock();
        let before = crate::parcels::limit_hits("parcel.text", "refuse");
        scene.send_parcel_at(agent);
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(
            crate::parcels::limit_hits("parcel.text", "refuse"),
            before + 1
        );
        drop(_guard);
    }

    fn scene_with(parcels: &Arc<crate::parcels::ParcelMap>) -> Scene {
        let mut scene = bare_scene();
        scene.parcels = Some(Arc::clone(parcels));
        scene
    }

    fn record_parcels(scene: &mut Scene) -> Arc<std::sync::Mutex<Vec<Vec<u8>>>> {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = Arc::clone(&sent);
        scene.parcel_out = Some(Arc::new(move |_agent, element| {
            record.lock().unwrap().push(element.to_vec());
        }));
        sent
    }

    fn arm_initial(scene: &mut Scene, agent: Uuid) {
        scene
            .viewers
            .get(&agent)
            .unwrap()
            .link
            .seeds_sent
            .store(true, Ordering::Release);
        apply(Inbound::HandshakeReply { agent, flags: 0x7 }, scene);
        for _ in 0..4 {
            update_presences(scene);
        }
    }

    async fn region_parcel_map() -> crate::parcels::ParcelMap {
        let copy = crate::test_store::CopiedStore::new("regionstore/objects.db");
        let pool = ferroan_db::Pool::open(
            ferroan_db::Backend::Sqlite,
            &copy.connection(),
            &["RegionStore"],
        )
        .await
        .unwrap();
        sqlx::raw_sql(include_str!("../../../fixtures/regionstore/parcels.sql"))
            .execute(pool.sqlite().unwrap())
            .await
            .unwrap();
        pool.close().await;
        let region = uuid::uuid!("11111111-1111-1111-1111-111111111111");
        let estate = uuid::uuid!("4f0c8d2e-7a51-4b8e-9c3d-2e6f1a0b7c55");
        crate::parcels::open_parcels_at(
            Some(&copy.connection()),
            region,
            [256, 256],
            estate,
            1_795_674_348,
        )
        .await
        .unwrap()
    }

    async fn loaded_region_parcels() -> Arc<crate::parcels::ParcelMap> {
        let mut map = region_parcel_map().await;
        let height = crate::InitialTerrain::PinheadIsland
            .generate(256, 256)
            .unwrap();
        map.update_geometry(Some(&height));
        assert_eq!(map.at_metres(128.0, 128.0).unwrap().name, "Your Parcel");
        assert_eq!(map.at_metres(120.0, 128.0).unwrap().name, "Your Parcel");
        assert_eq!(map.at_metres(6.0, 2.0).unwrap().name, "West");
        // East is the 4 m cell at x = 8..12. Metre 12 is the next cell.
        assert_eq!(map.at_metres(10.0, 2.0).unwrap().name, "East");
        Arc::new(map)
    }

    /// A Default-flag child gets terrain, the other root, and does not move.
    /// The same generation's login pose keeps it. Another generation replaces it.
    #[test]
    fn a_view_child_sends_initial_data_and_does_not_move() {
        let mut scene = bare_scene();
        let child = Uuid::from_u128(4);
        let root = Uuid::from_u128(5);
        let start = [-56.0, 128.0, 6.916];
        arrive_in(&mut scene, root, [16.0, 128.0, 25.0]);
        open_viewer_flags(&mut scene, root, true, 1 << 7);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::ViewChild {
                agent: child,
                pose: pose_at(start),
                owner: Uuid::from_u128(9),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Pose {
                agent: child,
                pose: pose_at([1.0, 1.0, 1.0]),
                owner: Uuid::from_u128(9),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(scene.presences.get(&child).unwrap().pose.position, start);
        let (feed, _) = open_viewer_flags(&mut scene, child, true, 0);
        scene
            .viewers
            .get(&child)
            .unwrap()
            .link
            .seeds_sent
            .store(true, Ordering::Release);
        apply(
            Inbound::HandshakeReply {
                agent: child,
                flags: 0x7,
            },
            &mut scene,
        );
        for _ in 0..3 {
            update_presences(&mut scene);
            assert!(!feed.take_land_pass());
        }
        update_presences(&mut scene);
        assert!(feed.take_land_pass());
        let packets = feed.take_avatar_packets(usize::MAX);
        assert!(
            packets
                .iter()
                .any(|packet| { matches!(packet, AvatarPacket::Full(full) if full.agent == root) })
        );
        for _ in 0..4 {
            update_presences(&mut scene);
            step_avatars(&mut scene.presences, None);
        }
        let avatar = scene.presences.get(&child).unwrap();
        assert_eq!(avatar.pose.position, start);
        assert!(avatar.body.child_agent());
        assert!(!avatar.body.has_actor());
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Pose {
                agent: child,
                pose: pose_at([1.0, 1.0, 1.0]),
                owner: Uuid::from_u128(8),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let replaced = scene.presences.get(&child).unwrap();
        assert_eq!(replaced.pose.position, [1.0, 1.0, 1.0]);
        assert!(!replaced.body.child_agent());
        assert_eq!(replaced.owner, Uuid::from_u128(8));
    }

    /// Replacing a live root kills it on the other viewer and keeps the
    /// viewer entry. Seating the same view child again does not kill.
    #[test]
    fn a_view_child_replacing_a_root_kills_it_on_the_other_viewer() {
        let mut scene = bare_scene();
        let leaving = Uuid::from_u128(4);
        let staying = Uuid::from_u128(5);
        let old_owner = Uuid::from_u128(1);
        let new_owner = Uuid::from_u128(2);
        arrive_in(&mut scene, leaving, [200.0, 128.0, 25.0]);
        arrive_in(&mut scene, staying, [16.0, 128.0, 25.0]);
        scene.presences.get_mut(&leaving).unwrap().owner = old_owner;
        let (leaving_feed, _) = open_viewer_flags(&mut scene, leaving, true, 1 << 7);
        let (staying_feed, _) = open_viewer_flags(&mut scene, staying, true, 1 << 7);
        let leaving_id = scene.viewers.get(&leaving).unwrap().local_id;
        let _ = leaving_feed.take_avatar_packets(usize::MAX);
        let _ = staying_feed.take_avatar_packets(usize::MAX);
        let (reply, answer_rx) = oneshot::channel();
        assert!(answer(
            Request::ViewChild {
                agent: leaving,
                pose: pose_at([-56.0, 128.0, 6.916]),
                owner: new_owner,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(
            answer_rx.blocking_recv().unwrap().position,
            [-56.0, 128.0, 6.916]
        );
        assert_eq!(packet_kinds(&staying_feed), [('K', u128::from(leaving_id))]);
        assert!(packet_kinds(&leaving_feed).is_empty());
        assert_eq!(scene.viewers.get(&leaving).unwrap().local_id, leaving_id);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Remove {
                agent: leaving,
                owner: Some(old_owner),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let _ = staying_feed.take_avatar_packets(usize::MAX);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::ViewChild {
                agent: leaving,
                pose: pose_at([-56.0, 128.0, 6.916]),
                owner: new_owner,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert!(packet_kinds(&staying_feed).is_empty());
    }

    /// Replacing a child the other viewer never saw does not send KillObject.
    /// Pin8 kills only a root.
    #[test]
    fn a_view_child_replacing_a_child_sends_no_kill() {
        let mut scene = bare_scene();
        let staying = Uuid::from_u128(5);
        let child = Uuid::from_u128(6);
        arrive_in(&mut scene, staying, [16.0, 128.0, 25.0]);
        let (staying_feed, _) = open_viewer_flags(&mut scene, staying, true, 1 << 7);
        let _ = staying_feed.take_avatar_packets(usize::MAX);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::ViewChild {
                agent: child,
                pose: pose_at([-56.0, 128.0, 6.916]),
                owner: Uuid::from_u128(1),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let (_child_feed, _) = open_viewer_flags(&mut scene, child, true, 0);
        for _ in 0..4 {
            update_presences(&mut scene);
            step_avatars(&mut scene.presences, None);
        }
        assert!(
            packet_kinds(&staying_feed)
                .iter()
                .all(|(kind, _)| *kind != 'K')
        );
        let _ = staying_feed.take_avatar_packets(usize::MAX);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::ViewChild {
                agent: child,
                pose: pose_at([-40.0, 128.0, 6.916]),
                owner: Uuid::from_u128(2),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert!(
            packet_kinds(&staying_feed)
                .iter()
                .all(|(kind, _)| *kind != 'K'),
            "the other viewer was sent KillObject for a child it never saw"
        );
    }

    fn child_move(
        scene: &mut Scene,
        agent: Uuid,
        position: [f32; 3],
        camera: [f32; 3],
        far: f32,
    ) -> Option<ChildViewStored> {
        let (reply, answer) = oneshot::channel();
        assert!(super::answer(
            Request::ChildPosition {
                agent,
                update: ChildViewUpdate {
                    position,
                    camera,
                    far,
                },
                reply,
            },
            scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        answer.blocking_recv().unwrap()
    }

    /// Before `SendInitialData` the reprioritization flag is busy, so a move
    /// is stored and does not reprioritize. Afterwards the 15 s stamp wraps
    /// in the tick subtract (TB155, D113), so the time gate passes and the
    /// 32 m distance gate decides.
    #[test]
    fn a_child_position_stores_the_pose_and_reprioritizes_past_32_metres() {
        let mut scene = bare_scene();
        let child = Uuid::from_u128(4);
        let start = [-56.0, 128.0, 6.916];
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::ViewChild {
                agent: child,
                pose: pose_at(start),
                owner: Uuid::from_u128(9),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let camera = [1.0, 2.0, 3.0];
        let before = child_move(&mut scene, child, [10.0, 128.0, 6.916], camera, 255.0).unwrap();
        assert!(!before.reprioritized);
        assert_eq!(before.pose.position, [10.0, 128.0, 6.916]);
        assert_eq!(before.camera, camera);
        assert_eq!(before.pose.draw_distance, 255.0);
        let seated = scene.presences.get(&child).unwrap();
        assert!(seated.interest.busy);

        let (feed, _) = open_viewer_flags(&mut scene, child, true, 0);
        scene
            .viewers
            .get(&child)
            .unwrap()
            .link
            .seeds_sent
            .store(true, Ordering::Release);
        apply(
            Inbound::HandshakeReply {
                agent: child,
                flags: 0x7,
            },
            &mut scene,
        );
        for _ in 0..4 {
            update_presences(&mut scene);
        }
        assert!(feed.take_land_pass());
        let stamped = scene.presences.get(&child).unwrap();
        assert!(!stamped.interest.busy);
        assert_eq!(stamped.interest.last_position, [10.0, 128.0, 6.916]);

        let near = child_move(&mut scene, child, [20.0, 128.0, 6.916], camera, 255.0).unwrap();
        assert!(!near.reprioritized);
        assert_eq!(near.pose.position, [20.0, 128.0, 6.916]);
        assert_eq!(
            scene.presences.get(&child).unwrap().interest.last_position,
            [10.0, 128.0, 6.916]
        );

        let far = child_move(&mut scene, child, [42.0, 128.0, 6.916], camera, 10.0).unwrap();
        assert!(far.reprioritized);
        assert_eq!(far.pose.position, [42.0, 128.0, 6.916]);
        assert_eq!(far.pose.draw_distance, 32.0);
        assert_eq!(
            scene.presences.get(&child).unwrap().interest.last_position,
            [42.0, 128.0, 6.916]
        );

        let held = child_move(&mut scene, child, [90.0, 128.0, 6.916], camera, 255.0).unwrap();
        assert!(!held.reprioritized);
        assert_eq!(held.pose.position, [90.0, 128.0, 6.916]);
    }

    #[test]
    fn check_reprioritization_follows_the_pin8_gates() {
        let mut sample = InterestSample {
            now_ms: 100_000,
            deleted: false,
            active: true,
            busy: false,
            culling: false,
            region_x: 256.0,
            region_y: 256.0,
            position: [32.0, 0.0, 0.0],
            draw: 255.0,
            last_ms: 0,
            last_position: [0.0, 0.0, 0.0],
            last_draw: -1000.0,
            interval_ms: REPRIORITIZE_INTERVAL_MS as f32,
            distance: REPRIORITIZE_DISTANCE,
        };
        assert!(reprioritize_due(&sample));
        sample.busy = true;
        assert!(!reprioritize_due(&sample));
        sample.busy = false;
        sample.active = false;
        assert!(!reprioritize_due(&sample));
        sample.active = true;
        sample.deleted = true;
        assert!(!reprioritize_due(&sample));
        sample.deleted = false;
        sample.last_ms = sample.now_ms;
        assert!(!reprioritize_due(&sample));
        sample.last_ms = sample.now_ms - REPRIORITIZE_INTERVAL_MS;
        sample.position = [31.0, 0.0, 0.0];
        assert!(!reprioritize_due(&sample));
        sample.position = [32.0, 0.0, 0.0];
        assert!(reprioritize_due(&sample));
        sample.last_ms = sample.now_ms + REPRIORITIZE_INITIAL_DELAY_MS;
        sample.position = [10.0, 0.0, 0.0];
        assert!(!reprioritize_due(&sample));
        sample.position = [32.0, 0.0, 0.0];
        assert!(reprioritize_due(&sample));
        sample.culling = true;
        sample.last_ms = sample.now_ms;
        sample.position = [1.0, 0.0, 0.0];
        sample.draw = 64.0;
        assert!(reprioritize_due(&sample));
        sample.draw = 255.0;
        sample.last_draw = 200.0;
        assert!(!reprioritize_due(&sample));
        sample.last_ms = sample.now_ms - REPRIORITIZE_INTERVAL_MS;
        sample.position = [32.0, 0.0, 0.0];
        assert!(reprioritize_due(&sample));
    }

    /// The region installs the interval and the distance. Three seconds and
    /// 40 m is due at the shipped 2000 ms, and not due at 10000 ms. A
    /// configured distance below 32 m is raised, so 20 m does not fire.
    #[test]
    fn the_reprioritization_interval_comes_from_the_region() {
        let mut scene = bare_scene();
        let child = Uuid::from_u128(4);
        let start = [10.0, 128.0, 6.916];
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::ViewChild {
                agent: child,
                pose: pose_at(start),
                owner: Uuid::from_u128(9),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let (_feed, _) = open_viewer_flags(&mut scene, child, true, 0);
        {
            let avatar = scene.presences.get_mut(&child).unwrap();
            avatar.interest.busy = false;
            avatar.interest.last_ms = scene_now_ms() - 3_000;
            avatar.interest.last_position = start;
            avatar.interest.last_draw = avatar.pose.draw_distance;
        }
        scene.watch.set_reprioritize(10_000.0, 32.0);
        let held = child_move(
            &mut scene,
            child,
            [50.0, 128.0, 6.916],
            [1.0, 2.0, 3.0],
            255.0,
        )
        .unwrap();
        assert!(!held.reprioritized);
        scene.watch.set_reprioritize(2_000.0, 10.0);
        let short = child_move(
            &mut scene,
            child,
            [30.0, 128.0, 6.916],
            [1.0, 2.0, 3.0],
            255.0,
        )
        .unwrap();
        assert!(!short.reprioritized);
        let due = child_move(
            &mut scene,
            child,
            [50.0, 128.0, 6.916],
            [1.0, 2.0, 3.0],
            255.0,
        )
        .unwrap();
        assert!(due.reprioritized);
    }

    fn arrive_in(scene: &mut Scene, agent: Uuid, position: [f32; 3]) {
        let (reply, _answer) = oneshot::channel();
        let request = Request::Arrive {
            agent,
            pose: pose_at(position),
            look_at: EAST,
            reply,
        };
        assert!(answer(request, scene, None, &[], 0, no_physics()));
    }

    /// The minimap packets a feed holds, dropping the rest.
    fn dots(feed: &ViewerFeed) -> Vec<crate::coarse::CoarseLocations> {
        feed.take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                AvatarPacket::Coarse(coarse) => Some(coarse),
                _ => None,
            })
            .collect()
    }

    fn cell(scene: &Scene, agent: Uuid) -> [u8; 3] {
        crate::coarse::location(scene.presences[&agent].pose.position)
    }

    /// The avatar updates the next stats report scales (`m_agentUpdates`).
    fn agent_updates(scene: &Scene) -> i32 {
        crate::sim_stats::lock(&scene.script_clock.stats)
            .close(std::time::Instant::now())
            .agent_updates
    }

    /// `AddAgentUpdates` at each avatar update send: an arrival counts every
    /// open viewer it reaches and its own (`SendInitialAvatarDataToAllAgents`),
    /// `SendInitialData` counts two for each other root it shows (the terse
    /// update `SendAttachmentsToAgentNF` begins with, then `count++` in
    /// `SendOtherAgentsAvatarFullToMe`), and a due terse update counts each
    /// open viewer it is offered to (`SendTerseUpdateToAgent`). A report
    /// takes the count and starts again from zero.
    #[test]
    fn avatar_update_sends_count_their_recipients() {
        let mut scene = bare_scene();
        let first = Uuid::from_u128(70);
        let second = Uuid::from_u128(71);
        let _ = open_viewer(&mut scene, first, true);
        let _ = open_viewer(&mut scene, second, true);
        assert_eq!(agent_updates(&scene), 0);
        arrive_in(&mut scene, first, [128.0, 128.0, 25.0]);
        assert_eq!(agent_updates(&scene), 2, "the other viewer and its own");
        assert_eq!(agent_updates(&scene), 0, "the report reset it");
        arrive_in(&mut scene, second, [120.0, 128.0, 25.0]);
        assert_eq!(agent_updates(&scene), 2);
        arm_initial(&mut scene, second);
        assert_eq!(
            agent_updates(&scene),
            2,
            "the other root shown: its attachment terse update and count++"
        );
        // The newcomer's first tested frame owes a terse update: both
        // viewers, its own included. A still avatar then owes none.
        update_presences(&mut scene);
        assert_eq!(agent_updates(&scene), 2);
        update_presences(&mut scene);
        assert_eq!(agent_updates(&scene), 0);
        scene.presences.get_mut(&second).unwrap().pose.position = [100.0, 128.0, 25.0];
        update_presences(&mut scene);
        assert_eq!(agent_updates(&scene), 2);
    }

    /// `SendTerseUpdateToAgent` returns before `AddAgentUpdates` for a client
    /// that is not active (`ScenePresence.cs` 4189–4206): a moving avatar
    /// counts its own open viewer, not a circuit still waiting to open.
    #[test]
    fn a_terse_update_skips_a_viewer_not_yet_open() {
        let mut scene = bare_scene();
        let moving = Uuid::from_u128(80);
        let waiting = Uuid::from_u128(81);
        let _ = open_viewer(&mut scene, moving, true);
        let (feed, _open) = open_viewer(&mut scene, waiting, false);
        arrive_in(&mut scene, moving, [128.0, 128.0, 25.0]);
        arm_initial(&mut scene, moving);
        let _ = agent_updates(&scene);
        scene.presences.get_mut(&moving).unwrap().pose.position = [100.0, 128.0, 25.0];
        update_presences(&mut scene);
        assert_eq!(agent_updates(&scene), 1, "its own viewer only");
        assert!(feed.take_terse(i32::MAX).is_empty());
    }

    /// C# has no presence for a viewer before its `UseCircuitCode`: an
    /// arrival and a departure meanwhile tell it nothing, and its own
    /// `SendInitialData` then sends the other root once.
    #[test]
    fn a_viewer_not_yet_open_hears_of_the_others_once_at_its_initial_data() {
        let mut scene = bare_scene();
        let there = Uuid::from_u128(90);
        let leaving = Uuid::from_u128(91);
        let coming = Uuid::from_u128(92);
        let _ = open_viewer(&mut scene, there, true);
        let _ = open_viewer(&mut scene, leaving, true);
        let (feed, open) = open_viewer(&mut scene, coming, false);
        arrive_in(&mut scene, there, [128.0, 128.0, 25.0]);
        arrive_in(&mut scene, leaving, [129.0, 128.0, 25.0]);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Remove {
                agent: leaving,
                owner: None,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert!(packet_kinds(&feed).is_empty());
        open.store(true, Ordering::Release);
        arrive_in(&mut scene, coming, [130.0, 128.0, 25.0]);
        // Its own animations, from `CompleteMovement`.
        assert_eq!(packet_kinds(&feed), [('M', coming.as_u128())]);
        scene.send_initial_data(coming);
        assert_eq!(
            packet_kinds(&feed),
            [
                ('F', there.as_u128()),
                ('A', there.as_u128()),
                ('M', there.as_u128())
            ]
        );
    }

    /// An avatar on a `SeeAVs`-off parcel is sent, then killed, to a viewer
    /// on another parcel. That viewer gets no appearance and no animation.
    /// A viewer on the same parcel gets the full update, the appearance and
    /// the animations. `SendInitialData` uses the same split.
    #[tokio::test]
    async fn a_hidden_parcel_kills_the_avatar_for_a_viewer_outside_it() {
        let parcels = region_parcel_map().await;
        assert!(!parcels.at_metres(10.0, 2.0).unwrap().see_avs);
        assert!(parcels.at_metres(128.0, 128.0).unwrap().see_avs);
        assert_eq!(
            parcels.at_metres(10.0, 2.0).unwrap().id,
            parcels.at_metres(11.0, 2.0).unwrap().id
        );
        let parcels = Arc::new(parcels);
        let mut scene = scene_with(&parcels);
        let outside = Uuid::from_u128(70);
        let inside = Uuid::from_u128(71);
        let also = Uuid::from_u128(72);
        let (outside_feed, _) = open_viewer(&mut scene, outside, true);
        let (inside_feed, _) = open_viewer(&mut scene, inside, true);
        let (also_feed, _) = open_viewer(&mut scene, also, true);
        arrive_in(&mut scene, outside, [128.0, 128.0, 25.0]);
        // That arrival was announced on the other open circuits.
        let _ = outside_feed.take_avatar_packets(usize::MAX);
        let _ = inside_feed.take_avatar_packets(usize::MAX);
        let _ = also_feed.take_avatar_packets(usize::MAX);
        arrive_in(&mut scene, inside, [10.0, 2.0, 25.0]);
        let inside_local = scene.viewers[&inside].local_id;
        assert_eq!(
            packet_kinds(&outside_feed),
            [('F', inside.as_u128()), ('K', u128::from(inside_local))]
        );
        // A normal login does not send the avatars already there
        // (`SendOtherAgentsAvatarFullToMe` runs only for a cross).
        assert_eq!(packet_kinds(&inside_feed), [('M', inside.as_u128())]);
        // No parcel yet is `UUID.Zero`, which differs, so this viewer is killed too.
        assert_eq!(
            packet_kinds(&also_feed),
            [('F', inside.as_u128()), ('K', u128::from(inside_local))]
        );
        let dance = Uuid::from_u128(0xda);
        apply(
            Inbound::Animations {
                agent: inside,
                changes: vec![(dance, true)],
            },
            &mut scene,
        );
        scene.send_animation_packs();
        assert!(packet_kinds(&outside_feed).is_empty());
        assert!(packet_kinds(&also_feed).is_empty());
        assert_eq!(
            packet_kinds(&inside_feed)
                .iter()
                .filter(|(kind, id)| *kind == 'M' && *id == inside.as_u128())
                .count(),
            1
        );
        arrive_in(&mut scene, also, [11.0, 2.0, 25.0]);
        let also_local = scene.viewers[&also].local_id;
        assert_eq!(
            packet_kinds(&inside_feed),
            [
                ('F', also.as_u128()),
                ('A', also.as_u128()),
                ('M', also.as_u128())
            ]
        );
        assert_eq!(
            packet_kinds(&outside_feed),
            [('F', also.as_u128()), ('K', u128::from(also_local))]
        );
        assert_eq!(packet_kinds(&also_feed), [('M', also.as_u128())]);
        scene.send_initial_data(outside);
        assert_eq!(
            packet_kinds(&outside_feed),
            [
                ('F', inside.as_u128()),
                ('K', u128::from(inside_local)),
                ('F', also.as_u128()),
                ('K', u128::from(also_local))
            ]
        );
        scene.send_initial_data(inside);
        assert_eq!(
            packet_kinds(&inside_feed),
            [
                ('F', outside.as_u128()),
                ('A', outside.as_u128()),
                ('M', outside.as_u128()),
                ('F', also.as_u128()),
                ('A', also.as_u128()),
                ('M', also.as_u128())
            ]
        );
    }

    /// `ParcelCrossCheck` when a root walks off a `SeeAVs`-off parcel and
    /// back. The outside viewer was sent a kill at login. The walk onto the
    /// visible parcel sends `SendViewTo` (full, appearance, animations).
    /// The walk back sends `KillObject` and no appearance.
    #[tokio::test]
    async fn a_walk_across_the_hidden_boundary_shows_then_kills() {
        let parcels = Arc::new(region_parcel_map().await);
        let hidden = parcels.at_metres(10.0, 2.0).unwrap();
        let shown = parcels.at_metres(128.0, 128.0).unwrap();
        assert!(!hidden.see_avs);
        assert!(shown.see_avs);
        assert_ne!(hidden.id, shown.id);
        let mut scene = scene_with(&parcels);
        let outside = Uuid::from_u128(73);
        let walker = Uuid::from_u128(74);
        let (outside_feed, _) = open_viewer(&mut scene, outside, true);
        let (walker_feed, _) = open_viewer(&mut scene, walker, true);
        arrive_in(&mut scene, outside, [128.0, 128.0, 25.0]);
        let _ = outside_feed.take_avatar_packets(usize::MAX);
        let _ = walker_feed.take_avatar_packets(usize::MAX);
        arrive_in(&mut scene, walker, [10.0, 2.0, 25.0]);
        let walker_local = scene.viewers[&walker].local_id;
        assert_eq!(
            packet_kinds(&outside_feed),
            [('F', walker.as_u128()), ('K', u128::from(walker_local))]
        );
        let _ = walker_feed.take_avatar_packets(usize::MAX);
        arm_initial(&mut scene, walker);
        let _ = outside_feed.take_avatar_packets(usize::MAX);
        let _ = walker_feed.take_avatar_packets(usize::MAX);

        scene.presences.get_mut(&walker).unwrap().pose.position = [128.0, 128.0, 25.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(
            packet_kinds(&outside_feed),
            [
                ('F', walker.as_u128()),
                ('A', walker.as_u128()),
                ('M', walker.as_u128())
            ]
        );
        assert!(
            scene.presences[&walker].parcel == Some(shown.id)
                && !scene.presences[&walker].parcel_hide
        );

        scene.presences.get_mut(&walker).unwrap().pose.position = [10.0, 2.0, 25.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(
            packet_kinds(&outside_feed),
            [('K', u128::from(walker_local))]
        );
        assert!(scene.presences[&walker].parcel_hide);
    }

    /// Two roots swap parcels in one frame. `UpdatePresences` finishes one
    /// `Update`, including the setter's `ParcelCrossCheck`, before the next
    /// presence. A leaves the hidden parcel and B enters it. B receives
    /// `SendViewTo` for A. Writing both ids first would leave A killed on B.
    #[tokio::test]
    async fn a_swap_of_parcels_in_one_frame_shows_the_avatar_that_left() {
        let parcels = Arc::new(region_parcel_map().await);
        let hidden = parcels.at_metres(10.0, 2.0).unwrap();
        let shown = parcels.at_metres(128.0, 128.0).unwrap();
        assert!(!hidden.see_avs);
        assert!(shown.see_avs);
        assert_ne!(hidden.id, shown.id);
        let mut scene = scene_with(&parcels);
        let leaving = Uuid::from_u128(85);
        let entering = Uuid::from_u128(86);
        let (leaving_feed, _) = open_viewer(&mut scene, leaving, true);
        let (entering_feed, _) = open_viewer(&mut scene, entering, true);
        arrive_in(&mut scene, leaving, [10.0, 2.0, 25.0]);
        arrive_in(&mut scene, entering, [128.0, 128.0, 25.0]);
        let entering_local = scene.viewers[&entering].local_id;
        let _ = leaving_feed.take_avatar_packets(usize::MAX);
        let _ = entering_feed.take_avatar_packets(usize::MAX);
        arm_initial(&mut scene, leaving);
        arm_initial(&mut scene, entering);
        let _ = leaving_feed.take_avatar_packets(usize::MAX);
        let _ = entering_feed.take_avatar_packets(usize::MAX);

        scene.presences.get_mut(&leaving).unwrap().pose.position = [128.0, 128.0, 25.0];
        scene.presences.get_mut(&entering).unwrap().pose.position = [10.0, 2.0, 25.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(
            packet_kinds(&entering_feed),
            [
                ('F', leaving.as_u128()),
                ('A', leaving.as_u128()),
                ('M', leaving.as_u128())
            ]
        );
        assert_eq!(
            packet_kinds(&leaving_feed),
            [('K', u128::from(entering_local))]
        );
        assert!(!scene.hides_from(leaving, entering));
        assert!(scene.presences[&entering].parcel_hide);
        assert!(!scene.presences[&leaving].parcel_hide);
    }

    /// The viewer-side `IsViewerUIGod` exception (`ScenePresence.cs` 2522 and
    /// the other hide checks): a god viewer is sent the hidden avatar's full
    /// update, appearance and animations instead of a kill, at arrival, in
    /// `SendInitialData` and in the animation pack. The subject's own god
    /// flag does not lift the hide: C# reads the receiver's flag.
    #[tokio::test]
    async fn a_viewer_god_sees_the_hidden_avatar_and_a_god_subject_stays_hidden() {
        let parcels = Arc::new(region_parcel_map().await);
        assert!(!parcels.at_metres(10.0, 2.0).unwrap().see_avs);
        assert!(parcels.at_metres(128.0, 128.0).unwrap().see_avs);
        let mut scene = scene_with(&parcels);
        let god = Uuid::from_u128(90);
        let plain = Uuid::from_u128(91);
        let hidden_one = Uuid::from_u128(92);
        let (god_feed, _) = open_viewer_god(&mut scene, god, true);
        let (plain_feed, _) = open_viewer(&mut scene, plain, true);
        // The subject is a god too: its own flag must not lift the hide.
        let (hidden_feed, _) = open_viewer_god(&mut scene, hidden_one, true);
        arrive_in(&mut scene, hidden_one, [10.0, 2.0, 25.0]);
        let hidden_local = scene.viewers[&hidden_one].local_id;
        // Arrival: the god viewer is shown the avatar, the plain one killed.
        assert_eq!(
            packet_kinds(&god_feed),
            [
                ('F', hidden_one.as_u128()),
                ('A', hidden_one.as_u128()),
                ('M', hidden_one.as_u128())
            ]
        );
        assert_eq!(
            packet_kinds(&plain_feed),
            [('F', hidden_one.as_u128()), ('K', u128::from(hidden_local))]
        );
        let _ = god_feed.take_avatar_packets(usize::MAX);
        let _ = plain_feed.take_avatar_packets(usize::MAX);
        let _ = hidden_feed.take_avatar_packets(usize::MAX);
        // `SendInitialData` for the god viewer: the same show, no kill.
        scene.send_initial_data(god);
        assert_eq!(
            packet_kinds(&god_feed),
            [
                ('F', hidden_one.as_u128()),
                ('A', hidden_one.as_u128()),
                ('M', hidden_one.as_u128())
            ]
        );
        // The animation pack reaches the god viewer, not the plain one.
        let dance = Uuid::from_u128(0xda);
        apply(
            Inbound::Animations {
                agent: hidden_one,
                changes: vec![(dance, true)],
            },
            &mut scene,
        );
        scene.send_animation_packs();
        assert_eq!(packet_kinds(&god_feed), [('M', hidden_one.as_u128())]);
        assert!(packet_kinds(&plain_feed).is_empty());
        // The hide reads the receiver's flag: the god subject stays hidden
        // from the plain viewer.
        assert!(!scene.hides_from(hidden_one, god));
        assert!(scene.hides_from(hidden_one, plain));
    }

    /// `ParcelCrossCheck`'s subject god test (`ScenePresence.cs` 7531): a god
    /// walker leaving a hidden parcel is not killed on the avatar it left,
    /// and it is shown to the one it passes (`viewsToSendto`). A plain
    /// walker takes the kill on the avatar it left and sends none.
    #[tokio::test]
    async fn a_god_walker_keeps_the_hidden_avatar_and_is_shown_to_the_one_it_leaves() {
        let parcels = Arc::new(region_parcel_map().await);
        let hidden = parcels.at_metres(10.0, 2.0).unwrap();
        let shown = parcels.at_metres(128.0, 128.0).unwrap();
        assert!(!hidden.see_avs);
        assert!(shown.see_avs);
        for god_walker in [true, false] {
            let mut scene = scene_with(&parcels);
            let walker = Uuid::from_u128(93);
            let left_behind = Uuid::from_u128(94);
            let (walker_feed, _) = if god_walker {
                open_viewer_god(&mut scene, walker, true)
            } else {
                open_viewer(&mut scene, walker, true)
            };
            let (left_feed, _) = open_viewer(&mut scene, left_behind, true);
            arrive_in(&mut scene, walker, [10.0, 2.0, 25.0]);
            arrive_in(&mut scene, left_behind, [11.0, 2.0, 25.0]);
            let left_local = scene.viewers[&left_behind].local_id;
            let _ = walker_feed.take_avatar_packets(usize::MAX);
            let _ = left_feed.take_avatar_packets(usize::MAX);
            arm_initial(&mut scene, walker);
            let _ = walker_feed.take_avatar_packets(usize::MAX);
            let _ = left_feed.take_avatar_packets(usize::MAX);
            // Walk off the hidden parcel.
            scene.presences.get_mut(&walker).unwrap().pose.position = [128.0, 128.0, 25.0];
            note_parcel_crossings(&mut scene);
            if god_walker {
                // The god keeps the avatar it left: no kill reaches it, and
                // the walker is shown to the one it passed.
                assert!(packet_kinds(&walker_feed).is_empty());
                assert_eq!(
                    packet_kinds(&left_feed),
                    [
                        ('F', walker.as_u128()),
                        ('A', walker.as_u128()),
                        ('M', walker.as_u128())
                    ]
                );
            } else {
                // The plain walker loses the avatar it left, and sends none.
                assert_eq!(packet_kinds(&walker_feed), [('K', u128::from(left_local))]);
                assert!(packet_kinds(&left_feed).is_empty());
            }
        }
    }

    /// `ParcelCrossCheck`'s viewer god test on a crossing in
    /// (`ScenePresence.cs` 7482–7489): the plain outside viewer is killed on
    /// the walker, the god outside viewer is not (`!p.IsViewerUIGod`), and
    /// the walker sees the god avatar (`viewsToSendme`).
    #[tokio::test]
    async fn a_god_outside_viewer_is_not_killed_when_a_walker_crosses_in() {
        let parcels = Arc::new(region_parcel_map().await);
        let hidden = parcels.at_metres(10.0, 2.0).unwrap();
        let shown = parcels.at_metres(128.0, 128.0).unwrap();
        assert!(!hidden.see_avs);
        assert!(shown.see_avs);
        let mut scene = scene_with(&parcels);
        let walker = Uuid::from_u128(95);
        let god_out = Uuid::from_u128(96);
        let plain_out = Uuid::from_u128(97);
        let (walker_feed, _) = open_viewer(&mut scene, walker, true);
        let (god_feed, _) = open_viewer_god(&mut scene, god_out, true);
        let (plain_feed, _) = open_viewer(&mut scene, plain_out, true);
        // All three stand on the visible parcel; the walker crosses in.
        arrive_in(&mut scene, walker, [128.0, 128.0, 25.0]);
        arrive_in(&mut scene, god_out, [130.0, 128.0, 25.0]);
        arrive_in(&mut scene, plain_out, [132.0, 128.0, 25.0]);
        let walker_local = scene.viewers[&walker].local_id;
        let _ = walker_feed.take_avatar_packets(usize::MAX);
        let _ = god_feed.take_avatar_packets(usize::MAX);
        let _ = plain_feed.take_avatar_packets(usize::MAX);
        arm_initial(&mut scene, walker);
        let _ = walker_feed.take_avatar_packets(usize::MAX);
        let _ = god_feed.take_avatar_packets(usize::MAX);
        let _ = plain_feed.take_avatar_packets(usize::MAX);
        // Walk onto the hidden parcel.
        scene.presences.get_mut(&walker).unwrap().pose.position = [10.0, 2.0, 25.0];
        note_parcel_crossings(&mut scene);
        assert_eq!(packet_kinds(&plain_feed), [('K', u128::from(walker_local))]);
        assert!(packet_kinds(&god_feed).is_empty());
        assert_eq!(
            packet_kinds(&walker_feed),
            [
                ('F', god_out.as_u128()),
                ('A', god_out.as_u128()),
                ('M', god_out.as_u128())
            ]
        );
    }

    /// `HasMovedAway(true)` (`ScenePresence.cs` 7592): a god leaver returns
    /// before the same-parcel kills, so it keeps the avatars on its hidden
    /// parcel. A plain leaver is killed on them.
    #[tokio::test]
    async fn a_god_leaver_keeps_the_avatars_on_its_hidden_parcel() {
        let parcels = Arc::new(region_parcel_map().await);
        assert!(!parcels.at_metres(10.0, 2.0).unwrap().see_avs);
        for god_leaver in [true, false] {
            let mut scene = scene_with(&parcels);
            let leaver = Uuid::from_u128(98);
            let same_parcel = Uuid::from_u128(99);
            let (leaver_feed, _) = if god_leaver {
                open_viewer_god(&mut scene, leaver, true)
            } else {
                open_viewer(&mut scene, leaver, true)
            };
            let (same_feed, _) = open_viewer(&mut scene, same_parcel, true);
            arrive_in(&mut scene, leaver, [10.0, 2.0, 25.0]);
            arrive_in(&mut scene, same_parcel, [11.0, 2.0, 25.0]);
            let same_local = scene.viewers[&same_parcel].local_id;
            let _ = leaver_feed.take_avatar_packets(usize::MAX);
            let _ = same_feed.take_avatar_packets(usize::MAX);
            scene.kill_same_parcel_on_leaver(leaver);
            if god_leaver {
                assert!(packet_kinds(&leaver_feed).is_empty());
            } else {
                assert_eq!(packet_kinds(&leaver_feed), [('K', u128::from(same_local))]);
            }
        }
    }

    /// `HasMovedAway(true)` kills every other root on the leaver's hidden
    /// parcel, on the leaver's viewer. The provisional child flag keeps the
    /// parcel (`EntityTransferModule.cs` 1418). The near hop then clears it,
    /// so a later arrival on that parcel is killed here instead of shown.
    /// `MakeChildAgent` also zeroes the parcel (`ScenePresence.cs` 1787–1790).
    #[tokio::test]
    async fn a_near_hop_kills_same_parcel_roots_and_clears_the_parcel() {
        let parcels = Arc::new(region_parcel_map().await);
        assert!(!parcels.at_metres(10.0, 2.0).unwrap().see_avs);
        assert_eq!(
            parcels.at_metres(10.0, 2.0).unwrap().id,
            parcels.at_metres(11.0, 2.0).unwrap().id
        );
        let mut scene = scene_with(&parcels);
        let staying = Uuid::from_u128(75);
        let leaving = Uuid::from_u128(76);
        let coming = Uuid::from_u128(77);
        let (staying_feed, _) = open_viewer(&mut scene, staying, true);
        let (leaving_feed, _) = open_viewer(&mut scene, leaving, true);
        let (coming_feed, _) = open_viewer(&mut scene, coming, true);
        arrive_in(&mut scene, staying, [10.0, 2.0, 25.0]);
        arrive_in(&mut scene, leaving, [11.0, 2.0, 25.0]);
        let staying_local = scene.viewers[&staying].local_id;
        let _ = staying_feed.take_avatar_packets(usize::MAX);
        let _ = leaving_feed.take_avatar_packets(usize::MAX);
        let _ = coming_feed.take_avatar_packets(usize::MAX);

        apply(
            Inbound::Child {
                agent: leaving,
                child: true,
            },
            &mut scene,
        );
        assert_eq!(
            scene.presences[&leaving].parcel,
            Some(parcels.at_metres(11.0, 2.0).unwrap().id)
        );
        assert!(scene.presences[&leaving].parcel_hide);
        assert!(packet_kinds(&leaving_feed).is_empty());

        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::MovedAway {
                agent: leaving,
                away: MovedAway {
                    near: true,
                    known_by: vec![staying],
                },
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert_eq!(
            packet_kinds(&leaving_feed),
            [('K', u128::from(staying_local))]
        );
        assert!(scene.presences[&leaving].parcel.is_none());
        assert!(!scene.presences[&leaving].parcel_hide);

        arrive_in(&mut scene, coming, [10.0, 2.0, 25.0]);
        let coming_local = scene.viewers[&coming].local_id;
        assert_eq!(
            packet_kinds(&leaving_feed),
            [('F', coming.as_u128()), ('K', u128::from(coming_local))]
        );

        let rooted = Uuid::from_u128(78);
        let _ = open_viewer(&mut scene, rooted, true);
        arrive_in(&mut scene, rooted, [10.0, 2.0, 25.0]);
        assert!(scene.presences[&rooted].parcel_hide);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::MakeChild {
                agent: rooted,
                reply
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert!(scene.presences[&rooted].parcel.is_none());
        assert!(!scene.presences[&rooted].parcel_hide);
    }

    const EVERY: u64 = COARSE_EVERY_FRAMES;

    /// `Scene.Update` counts the frame, then sends on `Frame % 50 == 0`.
    #[test]
    fn minimap_dots_go_out_on_every_fiftieth_frame_only() {
        let mut scene = bare_scene();
        let agent = Uuid::from_u128(80);
        let (feed, _) = open_viewer(&mut scene, agent, true);
        arrive_in(&mut scene, agent, [128.0, 128.0, 25.0]);
        let _ = feed.take_avatar_packets(usize::MAX);
        let mut frames = 0;
        let mut sent_on = Vec::new();
        for _ in 0..151 {
            frames = tick(&mut scene, None, frames);
            if !dots(&feed).is_empty() {
                sent_on.push(frames);
            }
        }
        assert_eq!(sent_on, [50, 100, 150]);
    }

    /// One list of roots in attach order goes to every open viewer, a child
    /// included; each finds itself through `You`, and `Prey` is -1.
    #[test]
    fn each_viewer_gets_the_roots_and_its_own_index() {
        let mut scene = bare_scene();
        let first = Uuid::from_u128(81);
        let second = Uuid::from_u128(82);
        let child = Uuid::from_u128(83);
        let waiting = Uuid::from_u128(84);
        let (first_feed, _) = open_viewer(&mut scene, first, true);
        let (second_feed, _) = open_viewer(&mut scene, second, true);
        let (child_feed, _) = open_viewer(&mut scene, child, true);
        let (waiting_feed, _) = open_viewer(&mut scene, waiting, true);
        arrive_in(&mut scene, first, [128.0, 128.0, 25.0]);
        arrive_in(&mut scene, second, [131.6, 40.2, 27.96]);
        arrive_in(&mut scene, child, [10.0, 10.0, 25.0]);
        apply(
            Inbound::Child {
                agent: child,
                child: true,
            },
            &mut scene,
        );
        let frames = (0..EVERY).fold(0, |frames, _| tick(&mut scene, None, frames));
        assert_eq!(frames, EVERY);
        let expected = vec![cell(&scene, first), cell(&scene, second)];
        assert_eq!(expected[1][..2], [131, 40]);
        for (feed, you) in [
            (&first_feed, 0),
            (&second_feed, 1),
            (&child_feed, -1),
            (&waiting_feed, -1),
        ] {
            let got = dots(feed);
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].agents, [first, second]);
            assert_eq!(got[0].locations, expected);
            assert_eq!((got[0].you, got[0].prey), (you, -1));
        }
    }

    /// C# has no client before `UseCircuitCode`: a viewer whose circuit is
    /// not open gets no dots, and its first list comes after it opens.
    #[test]
    fn a_viewer_gets_dots_only_once_its_circuit_is_open() {
        let mut scene = bare_scene();
        let there = Uuid::from_u128(85);
        let coming = Uuid::from_u128(86);
        let _ = open_viewer(&mut scene, there, true);
        arrive_in(&mut scene, there, [128.0, 128.0, 25.0]);
        let (feed, open) = open_viewer(&mut scene, coming, false);
        let mut frames = (0..2 * EVERY).fold(0, |frames, _| tick(&mut scene, None, frames));
        assert!(dots(&feed).is_empty());
        open.store(true, Ordering::Release);
        frames = (0..EVERY).fold(frames, |frames, _| tick(&mut scene, None, frames));
        assert_eq!(frames, 3 * EVERY);
        let got = dots(&feed);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].agents, [there]);
        assert_eq!(got[0].you, -1, "not root until it arrives");
    }

    /// An empty list goes once; a root that leaves drops out of the next one.
    #[test]
    fn an_empty_list_goes_once_and_a_leaver_drops_out() {
        let mut scene = bare_scene();
        let staying = Uuid::from_u128(87);
        let leaving = Uuid::from_u128(88);
        let (feed, _) = open_viewer(&mut scene, staying, true);
        let mut frames = 0;
        let mut lists = Vec::new();
        for _ in 0..3 * EVERY {
            frames = tick(&mut scene, None, frames);
            lists.extend(dots(&feed));
        }
        assert_eq!(lists.len(), 1, "the empty list goes once");
        assert!(lists[0].agents.is_empty() && lists[0].locations.is_empty());
        assert_eq!(lists[0].you, -1);
        let _ = open_viewer(&mut scene, leaving, true);
        arrive_in(&mut scene, staying, [128.0, 128.0, 25.0]);
        arrive_in(&mut scene, leaving, [129.0, 128.0, 25.0]);
        frames = (0..EVERY).fold(frames, |frames, _| tick(&mut scene, None, frames));
        assert_eq!(dots(&feed)[0].agents, [staying, leaving]);
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Remove {
                agent: leaving,
                owner: None,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let _ = (0..EVERY).fold(frames, |frames, _| tick(&mut scene, None, frames));
        let got = dots(&feed);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].agents, [staying]);
        assert_eq!(got[0].you, 0);
    }

    #[test]
    fn the_frame_ticks_and_stores_the_login_pose() {
        let frame = TerrainFrame::start_without_map().unwrap();
        assert!(!frame.has_map());
        assert!(matches!(frame.ground(1.0, 1.0), Err(TerrainError::NoMap)));
        let agent = Uuid::from_u128(7);
        let pose = pose_at([4.0, 5.0, 26.0]);
        assert_eq!(login(&frame, agent, pose), pose);
        assert_eq!(read(&frame, agent).position, [4.0, 5.0, 26.0]);
        let before = frames(&frame);
        std::thread::sleep(Duration::from_millis(400));
        let after = frames(&frame);
        assert!(after > before, "frames {before} -> {after}");
        assert!(after < 10, "frames {after}");
        assert_eq!(FRAME_TIME, 0.0909);
        assert_eq!(read(&frame, agent).position, [4.0, 5.0, 26.0]);
        let released = reuse(&frame, agent);
        assert_eq!(released.position, [4.0, 5.0, 26.0]);
        std::thread::sleep(Duration::from_millis(400));
        let snapped = read(&frame, agent);
        assert_eq!(snapped.position, [4.0, 5.0, AVATAR_SIZE_Z]);
        assert_eq!(snapped.velocity, [0.0, 0.0, 0.0]);
        assert_eq!(snapped.rotation, pose.rotation);
    }

    /// Physics off skips the worker. The frame still counts, the pending ray
    /// stays, and a sample still returns.
    #[test]
    fn a_disabled_interval_skips_the_worker_and_keeps_the_frame() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let started = wait_for_physics_steps(&frame, 4);
        assert!(started.total_steps >= 4);
        // `\0false\0` is false from a true start, as `bool.TryParse` reads it.
        assert!(
            !frame
                .set_physics("\0false\0")
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        let frozen = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        let frames_at_disable = frames(&frame);
        assert_eq!(
            frame.note_pending_ray().unwrap().blocking_wait().unwrap(),
            1
        );
        std::thread::sleep(Duration::from_millis(400));
        let frames_after = frames(&frame);
        let pose = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        assert!(
            frames_after > frames_at_disable,
            "frames {frames_at_disable} -> {frames_after}"
        );
        assert_eq!(pose.total_steps, frozen.total_steps);
        assert_eq!(frame.pending_rays().unwrap().blocking_wait().unwrap(), 1);
        let (tx, rx) = std::sync::mpsc::channel();
        let pending = frame.sample_physics().unwrap();
        std::thread::spawn(move || {
            let _ = tx.send(pending.blocking_wait());
        });
        let sampled = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("sample did not return")
            .unwrap()
            .expect("sample");
        assert_eq!(sampled.total_steps, frozen.total_steps);
        assert!(!frame.set_physics("nope").unwrap().blocking_wait().unwrap());
    }

    /// A disabled frame does not publish a new dilation sample. The viewer
    /// feed keeps the last non-unit word (`Scene.TimeDilation`).
    #[test]
    fn a_disabled_frame_keeps_the_last_dilation() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let _started = wait_for_physics_steps(&frame, 1);
        let feed = frame.new_feed();
        assert!(!frame.set_physics("false").unwrap().blocking_wait().unwrap());
        let kept = 0.75f32.to_bits();
        frame.time_dilation.store(kept, Ordering::Release);
        assert_eq!(feed.time_dilation().to_bits(), kept);
        let frames_at_disable = frames(&frame);
        std::thread::sleep(Duration::from_millis(400));
        let frames_after = frames(&frame);
        assert!(
            frames_after > frames_at_disable,
            "frames {frames_at_disable} -> {frames_after}"
        );
        assert_eq!(
            feed.time_dilation().to_bits(),
            kept,
            "a disabled frame published a new dilation"
        );
    }

    /// The estate request reaches the worker only when the commands module
    /// is present. Absent, the flag and the step count stay.
    #[test]
    fn estate_debug_reaches_the_worker_only_with_the_commands_module() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let started = wait_for_physics_steps(&frame, 4);
        assert!(started.total_steps >= 4);
        assert!(
            frame
                .estate_debug(false, true)
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        std::thread::sleep(Duration::from_millis(250));
        let still = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        assert!(still.total_steps > started.total_steps);
        assert!(
            !frame
                .estate_debug(true, true)
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        let frozen = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let pose = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        assert_eq!(pose.total_steps, frozen.total_steps);
        assert!(
            !frame
                .estate_debug(false, false)
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        std::thread::sleep(Duration::from_millis(250));
        let still_off = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        assert_eq!(still_off.total_steps, frozen.total_steps);
        assert!(
            frame
                .estate_debug(true, false)
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        let resumed = wait_for_physics_steps(&frame, frozen.total_steps + 2);
        assert!(resumed.total_steps >= frozen.total_steps + 2);
    }

    /// The off interval holds a real ray, a real body and the old pose. The
    /// estate request turns physics on. The next successful simulate answers
    /// the ray and inserts the body before the step.
    #[test]
    fn an_enabled_heartbeat_clears_the_ray_the_off_interval_held() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let _started = wait_for_physics_steps(&frame, 2);
        assert!(
            !frame
                .estate_debug(true, true)
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        assert_eq!(
            frame.note_pending_ray().unwrap().blocking_wait().unwrap(),
            1
        );
        let placed = PlacedBody {
            flags: ferroan_physics::FlagBody {
                physical: true,
                phantom: false,
                volume_detect: false,
                selected: false,
                kinematic: false,
            },
            position: [80.0, 40.0, 30.5],
            half: [0.5, 0.5, 0.5],
        };
        let ray = frame.queue_script_ray().unwrap();
        let body = frame.queue_body(placed).unwrap();
        let (ray_tx, ray_rx) = std::sync::mpsc::channel();
        let (body_tx, body_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = ray_tx.send(ray.blocking_wait());
        });
        std::thread::spawn(move || {
            let _ = body_tx.send(body.blocking_wait());
        });
        std::thread::sleep(Duration::from_millis(300));
        let frozen = frame.last_physics_pose().unwrap().blocking_wait().unwrap();
        assert_eq!(frame.pending_rays().unwrap().blocking_wait().unwrap(), 1);
        assert!(
            ray_rx.try_recv().is_err(),
            "ray answered while physics was off"
        );
        assert!(
            body_rx.try_recv().is_err(),
            "body answered while physics was off"
        );
        assert_eq!(
            frame
                .last_physics_pose()
                .unwrap()
                .blocking_wait()
                .unwrap()
                .total_steps,
            frozen.total_steps
        );
        assert!(
            frame
                .estate_debug(true, false)
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        let ray_answer = ray_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("ray after re-enable")
            .expect("ray")
            .expect("ray answer");
        let body_answer = body_rx
            .recv_timeout(Duration::from_millis(200))
            .expect("body on the same heartbeat")
            .expect("body")
            .expect("body answer");
        // The frame keeps stepping after the replies, so a later pose read
        // can already be past the answering heartbeat on a slow host. Read
        // the pose of the heartbeat that answered instead.
        let answered = frame
            .held_answered_pose()
            .unwrap()
            .blocking_wait()
            .unwrap()
            .expect("a heartbeat answered the held work");
        assert_eq!(
            answered.total_steps,
            frozen.total_steps + i64::from(answered.last_count),
            "replies waited past the first resumed heartbeat"
        );
        assert!(!ray_answer.hit);
        assert!(
            body_answer.position[2] < 30.5,
            "z {}",
            body_answer.position[2]
        );
        assert!(answered.total_steps > frozen.total_steps);
        assert_eq!(frame.pending_rays().unwrap().blocking_wait().unwrap(), 0);
    }

    #[test]
    fn a_held_queue_past_the_request_bound_is_refused() {
        let frame = TerrainFrame::start_without_map().unwrap();
        assert!(
            !frame
                .estate_debug(true, true)
                .unwrap()
                .blocking_wait()
                .unwrap()
        );
        for _ in 0..REQUEST_QUEUE {
            frame.queue_script_ray().unwrap();
        }
        let pending = frame.queue_script_ray().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(pending.blocking_wait());
        });
        let refused = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("refusal")
            .expect("frame");
        assert_eq!(refused, Err(Refusal::Full));
    }

    #[test]
    fn the_next_tick_is_due_one_frame_after_the_last_without_drift() {
        let due = Instant::now();
        // A tick that started a little late keeps the schedule.
        let late = due + Duration::from_millis(30);
        assert_eq!(next_tick(due, late), due + frame_wait());
        // One that started more than a frame late runs again at once.
        let overrun = due + Duration::from_millis(200);
        assert_eq!(next_tick(due, overrun), overrun);
        // Ten on-time ticks are ten frames from the first, not ten frames plus the work.
        let mut next = due;
        for _ in 0..10 {
            next = next_tick(next, next);
        }
        assert_eq!(next, due + frame_wait() * 10);
    }

    #[test]
    fn a_full_scene_inbound_channel_reports_the_limit() {
        let (tx, _rx) = mpsc::sync_channel(SCENE_INBOUND);
        for index in 0..SCENE_INBOUND {
            push_inbound(
                &tx,
                Inbound::AlwaysRun {
                    agent: Uuid::from_u128(index as u128),
                    always_run: true,
                },
            )
            .unwrap();
        }
        let error = push_inbound(
            &tx,
            Inbound::Agent {
                agent: Uuid::from_u128(999),
                update: walking_update(1_000, 1, 0),
            },
        )
        .unwrap_err();
        assert!(matches!(error, TerrainError::InboundFull));
        assert!(ferroan_diag::metrics().contains("region.scene-inbound"));
    }

    #[test]
    fn posts_without_an_answer_are_applied_before_a_later_query() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(12);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        // Many posts share one wake. Each is applied before the query that follows.
        for sequence in 1..=100 {
            frame
                .agent_update(
                    agent,
                    walking_update(1_000 + u64::from(sequence) * 30, sequence, CONTROL_AT_POS),
                )
                .unwrap();
        }
        frame.set_always_run(agent, true).unwrap();
        frame
            .agent_update(agent, walking_update(5_000, 101, CONTROL_AT_POS))
            .unwrap();
        let stored = motion(&frame, agent);
        assert!(stored.always_run);
        assert!((stored.target_velocity[0] - 4.096).abs() < 1.0e-4);
        assert_eq!(read(&frame, agent).draw_distance, 96.0);
        // A missing avatar is left alone and the post still succeeds.
        frame
            .agent_update(Uuid::from_u128(99), walking_update(5_100, 1, 0))
            .unwrap();
        frame.set_always_run(Uuid::from_u128(99), true).unwrap();
        assert!(
            frame
                .motion(Uuid::from_u128(99))
                .unwrap()
                .blocking_wait()
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_removed_presence_is_gone_and_a_new_login_starts_fresh() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(13);
        let other = Uuid::from_u128(14);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        login(&frame, other, pose_at([130.0, 128.0, 25.0]));
        reuse(&frame, agent);
        frame
            .agent_update(agent, walking_update(1_000, 500, CONTROL_AT_POS))
            .unwrap();
        frame.set_always_run(agent, true).unwrap();
        teleport(&frame, agent, local([40.0, 200.0, 30.0], [1.0, 0.0, 0.0]));
        // A post queued just before the removal is applied, then the record goes.
        frame
            .agent_update(agent, walking_update(1_100, 501, CONTROL_AT_POS))
            .unwrap();
        assert!(
            frame
                .remove(agent)
                .unwrap()
                .blocking_wait()
                .unwrap()
                .is_some()
        );
        assert!(
            frame
                .remove(agent)
                .unwrap()
                .blocking_wait()
                .unwrap()
                .is_none()
        );
        assert!(
            frame
                .presence(agent)
                .unwrap()
                .blocking_wait()
                .unwrap()
                .is_none()
        );
        assert!(!places(&frame, &[agent, other]).contains_key(&agent));
        assert!(
            frame
                .departure(agent)
                .unwrap()
                .blocking_wait()
                .unwrap()
                .is_none()
        );
        assert!(!flying(&frame, agent));
        // The other avatar stays.
        assert_eq!(places(&frame, &[other]).len(), 1);

        // A re-login gets the pose it posts, a new filter (sequence 1 is kept)
        // and no always-run.
        let fresh = login(&frame, agent, pose_at([10.0, 20.0, 25.0]));
        assert_eq!(fresh.position, [10.0, 20.0, 25.0]);
        assert_eq!(fresh.draw_distance, 255.0);
        let view = motion(&frame, agent);
        assert!(!view.always_run);
        assert_eq!(view.target_velocity, [0.0, 0.0, 0.0]);
        frame
            .agent_update(agent, walking_update(2_000, 1, CONTROL_AT_POS))
            .unwrap();
        let walking = motion(&frame, agent);
        assert_eq!(walking.control_flags, CONTROL_AT_POS);
        assert!(walking.target_velocity[0] > 0.0);
        assert_eq!(read(&frame, agent).position, [10.0, 20.0, 25.0]);
    }

    #[test]
    fn an_arrival_with_no_record_stores_the_pose_with_an_actor() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(17);
        // No seat was posted first: the one arrival call stores and releases.
        let stored = frame
            .arrive(agent, pose_at([20.0, 30.0, 40.0]), EAST)
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert_eq!(stored.position, [20.0, 30.0, 40.0]);
        frame
            .agent_update(
                agent,
                walking_update(1_000, 1, CONTROL_FLY | CONTROL_AT_POS),
            )
            .unwrap();
        assert!(flying(&frame, agent));
        wait_frames(&frame, 2);
        assert!(read(&frame, agent).position[0] > 20.0);
    }

    #[test]
    fn answered_calls_do_not_wait_behind_a_full_inbound_queue() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(18);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, agent);
        // A flood of posts with no answer may fill the inbound queue. The
        // answered calls do not use it, so none of them is refused.
        for sequence in 0..(SCENE_INBOUND as u32 * 4) {
            let _ = frame.agent_update(agent, walking_update(1_000, sequence + 1, 0));
        }
        let moved = teleport(&frame, agent, local([40.0, 40.0, 40.0], [1.0, 0.0, 0.0]));
        assert_eq!(moved.pose.position, [40.0, 40.0, 40.0]);
        assert_eq!(reuse(&frame, agent).position, [40.0, 40.0, 40.0]);
        assert_eq!(places(&frame, &[agent]).len(), 1);
    }

    #[test]
    fn a_departure_reports_the_kept_camera_and_a_usable_body_rotation() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(19);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, agent);
        let mut first = walking_update(1_000, 1, 0);
        first.body_rotation = [0.0, 0.0, 0.6, 0.8];
        first.head_rotation = [0.0, 0.0, 0.0, 1.0];
        first.camera_center = [100.0, 100.0, 30.0];
        frame.agent_update(agent, first).unwrap();
        // Movement significant (controls change), camera not (moved 0.005),
        // and a body rotation that is not usable.
        let mut second = walking_update(1_100, 2, CONTROL_AT_POS);
        second.body_rotation = [0.0, 0.0, 0.0, 0.0];
        second.head_rotation = [0.0, 0.0, 0.6, 0.8];
        second.camera_center = [100.005, 100.0, 30.0];
        frame.agent_update(agent, second).unwrap();
        frame.set_always_run(agent, true).unwrap();
        let departure = frame
            .departure(agent)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap();
        assert!(departure.always_run);
        assert!(!departure.flying);
        assert_eq!(departure.camera_center, [100.0, 100.0, 30.0]);
        assert_eq!(departure.body_rotation, [0.0, 0.0, 0.6, 0.8]);
        assert_eq!(departure.head_rotation, [0.0, 0.0, 0.6, 0.8]);
    }

    /// `CopyTo` reads the live animator: the heartbeat walks an arrival
    /// whose actor touched the ground after its first forward update.
    /// `MakeChildAgent` resets the set, and a return's `CopyFrom` replaces it.
    #[test]
    fn the_departure_carries_the_live_animator_and_a_return_copies_it() {
        use crate::animation::{
            Anim, AnimationTransfer, MOTION_FLYING, MOTION_ON_SURFACE, STAND, default_animation,
        };
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(23);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, agent);
        let depart = |frame: &TerrainFrame| {
            frame
                .departure(agent)
                .unwrap()
                .blocking_wait()
                .unwrap()
                .unwrap()
                .animations
        };
        let standing = depart(&frame);
        assert_eq!(standing.default_animation.unwrap().animation, STAND);
        assert_eq!(standing.default_animation.unwrap().sequence, 1);
        assert_eq!(standing.motion_state, MOTION_ON_SURFACE);

        frame
            .agent_update(agent, walking_update(1_000, 1, CONTROL_AT_POS))
            .unwrap();
        wait_frames(&frame, 4);
        let walking = depart(&frame);
        let walk = walking.default_animation.unwrap();
        assert_eq!(walk.animation, default_animation("WALK").unwrap());
        assert_eq!(walk.object_id, agent);
        assert_eq!(walking.animation_state, Some(walk));
        assert!(walking.animations.is_empty());
        assert_eq!(walking.motion_state, MOTION_ON_SURFACE);

        frame.set_child(agent, true).unwrap();
        frame
            .moved_away(
                agent,
                MovedAway {
                    near: true,
                    known_by: Vec::new(),
                },
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        let reset = depart(&frame);
        assert_eq!(reset.default_animation.unwrap().animation, STAND);
        assert_eq!(reset.default_animation.unwrap().sequence, 1);

        let fly = default_animation("FLY").unwrap();
        let extra = Anim {
            animation: Uuid::from_u128(500),
            sequence: 41,
            object_id: Uuid::from_u128(501),
        };
        let mut back = standing_return([128.0, 128.0, 40.0]);
        back.data.animations = AnimationTransfer {
            animations: vec![extra],
            default_animation: Some(Anim {
                animation: fly,
                sequence: 40,
                object_id: Uuid::from_u128(502),
            }),
            animation_state: None,
            motion_state: MOTION_FLYING,
        };
        complete(&frame, agent, back);
        let copied = depart(&frame);
        let expected = Anim {
            animation: fly,
            sequence: 40,
            object_id: Uuid::nil(),
        };
        assert_eq!(copied.default_animation, Some(expected));
        assert_eq!(copied.animation_state, Some(expected));
        assert_eq!(copied.animations, [extra]);
        assert_eq!(copied.motion_state, MOTION_FLYING);
    }

    #[test]
    fn a_landing_is_the_position_chat_reads() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let speaker = Uuid::from_u128(1);
        let listener = Uuid::from_u128(2);
        login(&frame, speaker, pose_at([128.0, 128.0, 25.0]));
        login(&frame, listener, pose_at([130.0, 128.0, 25.0]));
        teleport(&frame, speaker, local([40.0, 200.0, 30.0], [1.0, 0.0, 0.0]));
        let found = places(&frame, &[speaker, listener]);
        let speaker_at = found.get(&speaker).copied().unwrap();
        let listener_at = found.get(&listener).copied().unwrap();
        assert_eq!(speaker_at[0], 40.0);
        assert_eq!(speaker_at[1], 200.0);
        assert!(z_is_written_or_snapped(speaker_at[2], 30.0));
        assert_eq!(listener_at[0], 130.0);
        assert_eq!(listener_at[1], 128.0);
        assert!(z_is_written_or_snapped(listener_at[2], 25.0));
        assert!(places(&frame, &[Uuid::from_u128(9)]).is_empty());
    }

    #[test]
    fn a_local_teleport_and_a_hop_completion_write_the_pose() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(3);
        login(
            &frame,
            agent,
            Presence {
                position: [128.0, 128.0, 25.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [1.0, 0.0, 0.0],
                control_flags: 4,
                draw_distance: 64.0,
            },
        );
        let moved = teleport(&frame, agent, local([40.0, 200.0, 30.0], [0.0, 0.0, 1.0]));
        assert_eq!(moved.pose.position, [40.0, 200.0, 30.0]);
        assert_eq!(moved.look_at, [1.0, 0.0, 0.0]);
        assert_eq!(moved.flags, 16);
        assert_eq!(moved.pose.rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(moved.pose.velocity, [0.0, 0.0, 0.0]);
        assert_eq!(moved.pose.control_flags, 4);
        assert_eq!(moved.pose.draw_distance, 64.0);
        let lifted = teleport(&frame, agent, local([10.0, 10.0, 1.0], [1.0, 0.0, 0.0]));
        let ground = 21.0 + 0.95 + 0.1;
        assert!((lifted.pose.position[2] - ground).abs() < 0.001);
        assert_eq!(lifted.pose.position[0], 10.0);
        let emergency = teleport(&frame, agent, local([-1.0, 10.0, 30.0], [1.0, 0.0, 0.0]));
        assert_eq!(emergency.pose.position, [128.0, 128.0, 128.0]);
        let sentinel = teleport(&frame, agent, local([128.0, 128.0, 22.5], [0.0, 0.0, 4.0]));
        assert_eq!(sentinel.pose.position, [128.0, 128.0, 30.0]);
        assert_eq!(sentinel.look_at, [1.0, 0.0, 0.0]);
        let low = teleport(&frame, agent, local([40.0, 40.0, -500.0], [1.0, 0.0, 0.0]));
        assert!((low.pose.position[2] - ground).abs() < 0.001);
        let high = teleport(
            &frame,
            agent,
            local([40.0, 40.0, 60_000.0], [1.0, 0.0, 0.0]),
        );
        assert_eq!(high.pose.position[2], MAX_HEIGHT);
        let tilted = teleport(&frame, agent, local([40.0, 40.0, 30.0], [0.2, -0.4, 9.0]));
        assert_eq!(tilted.look_at, [0.2, -0.4, 0.0]);
        let yaw = teleport(&frame, agent, local([50.0, 50.0, 40.0], [0.0, 1.0, 0.0]));
        assert_eq!(yaw.pose.position, [50.0, 50.0, 40.0]);
        let quarter = std::f32::consts::FRAC_1_SQRT_2;
        assert!((yaw.pose.rotation[2] - quarter).abs() < 1e-5);
        assert!((yaw.pose.rotation[3] - quarter).abs() < 1e-5);
        assert_eq!(yaw.pose.rotation[0], 0.0);
        assert_eq!(yaw.pose.rotation[1], 0.0);
        assert_eq!(motion(&frame, agent).body_rotation, yaw.pose.rotation);

        let traveller = Uuid::from_u128(4);
        login(&frame, traveller, pose_at([8.0, 8.0, 22.0]));
        let completed = complete(&frame, traveller, standing_return([128.0, 128.0, 30.0]));
        assert_eq!(completed.position, [128.0, 128.0, 30.0]);
        assert_eq!(completed.velocity, [0.0, 0.0, 0.0]);
        assert_eq!(completed.control_flags, 0);
        assert_eq!(completed.draw_distance, 255.0);
        let chat = places(&frame, &[traveller])
            .get(&traveller)
            .copied()
            .unwrap();
        assert_eq!(chat[0], 128.0);
        assert_eq!(chat[1], 128.0);
        assert!(z_is_written_or_snapped(chat[2], 30.0));
    }

    #[test]
    fn a_flying_avatar_teleports_with_is_flying() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(15);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        // Before the arrival samples the pose there is no actor, so no flight.
        frame
            .agent_update(agent, walking_update(1_000, 1, CONTROL_FLY))
            .unwrap();
        assert!(!flying(&frame, agent));
        assert_eq!(
            teleport(&frame, agent, local([40.0, 40.0, 40.0], [1.0, 0.0, 0.0])).flags,
            16
        );
        reuse(&frame, agent);
        assert!(flying(&frame, agent));
        let flown = teleport(&frame, agent, local([50.0, 50.0, 60.0], [1.0, 0.0, 0.0]));
        assert_eq!(flown.flags, 16 | TELEPORT_IS_FLYING);
        // Still flying on the landing: the fly flag stays.
        assert!(motion(&frame, agent).flying);
        frame
            .agent_update(agent, walking_update(2_000, 2, 0))
            .unwrap();
        assert!(!flying(&frame, agent));
        let walked = teleport(&frame, agent, local([60.0, 60.0, 30.0], [1.0, 0.0, 0.0]));
        assert_eq!(walked.flags, 16);
        // A child has no actor and does not fly.
        frame
            .agent_update(agent, walking_update(3_000, 3, CONTROL_FLY))
            .unwrap();
        frame.set_child(agent, true).unwrap();
        assert!(!flying(&frame, agent));
        assert!(!flying(&frame, Uuid::from_u128(99)));
    }

    /// `TeleportWithMomentum` stands a ground sitter up (`StandUp(false)`,
    /// `ScenePresence.cs` lines 1867–1868) before it moves the avatar, so the
    /// arrival plays `STAND`, not the ground sit.
    #[test]
    fn a_local_teleport_stands_a_ground_sitter_up() {
        use crate::animation::{STAND, default_animation};
        use crate::motion::CONTROL_SIT_ON_GROUND;
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(24);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, agent);
        frame
            .agent_update(agent, walking_update(1_000, 1, CONTROL_SIT_ON_GROUND))
            .unwrap();
        let default = |frame: &TerrainFrame| {
            frame
                .departure(agent)
                .unwrap()
                .blocking_wait()
                .unwrap()
                .unwrap()
                .animations
                .default_animation
                .unwrap()
                .animation
        };
        assert!(motion(&frame, agent).sit_ground);
        assert_eq!(
            default(&frame),
            default_animation("SIT_GROUND_CONSTRAINED").unwrap()
        );
        let moved = teleport(&frame, agent, local([40.0, 40.0, 40.0], [1.0, 0.0, 0.0]));
        assert_eq!(moved.flags, 16);
        assert!(!motion(&frame, agent).sit_ground);
        assert_eq!(default(&frame), STAND);
    }

    /// The `AvatarAnimation` sets a feed holds, dropping the rest.
    fn animations_in(feed: &ViewerFeed) -> Vec<(Uuid, Vec<Anim>)> {
        feed.take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                AvatarPacket::Animations { agent, animations } => Some((agent, animations)),
                _ => None,
            })
            .collect()
    }

    /// Wait until `feed` holds an animation set, then take them all.
    fn next_animations(feed: &ViewerFeed) -> Vec<(Uuid, Vec<Anim>)> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let seen = animations_in(feed);
            if !seen.is_empty() {
                return seen;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no animation pack arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A closed viewer link: attached, but its `UseCircuitCode` has not come.
    fn attach_closed(frame: &TerrainFrame, agent: Uuid) -> Arc<ViewerFeed> {
        let feed = frame.new_feed();
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(AtomicBool::new(false)),
            circuit_open: Arc::new(AtomicBool::new(false)),
            look: look_of("closed"),
            teleport_flags: 1 << 7,
            rights: DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(agent, link).unwrap().blocking_wait().unwrap();
        feed
    }

    /// `SendAnimPack` (`ForEachScenePresence`): a root's new movement state
    /// goes to its own viewer and every other open one, children included,
    /// as soon as the update that changed it applies; the release stands on
    /// the heartbeat with the next number. A child's animator sends nothing,
    /// and nothing goes to a viewer whose circuit is not open.
    #[test]
    fn a_walk_and_its_stop_reach_every_open_viewer_children_included() {
        use crate::animation::{STAND, default_animation};
        let frame = TerrainFrame::start_without_map().unwrap();
        let walker = Uuid::from_u128(110);
        let watcher = Uuid::from_u128(111);
        let child = Uuid::from_u128(112);
        let (_, walker_feed, _) = attach(&frame, walker);
        let (_, watcher_feed, _) = attach(&frame, watcher);
        let (_, child_feed, _) = attach(&frame, child);
        let closed_feed = attach_closed(&frame, Uuid::from_u128(113));
        for agent in [walker, watcher, child] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
            reuse(&frame, agent);
        }
        frame.set_child(child, true).unwrap();
        wait_frames(&frame, 3);
        let feeds = [&walker_feed, &watcher_feed, &child_feed];
        for feed in feeds {
            let _ = feed.take_avatar_packets(usize::MAX);
        }
        frame
            .agent_update(walker, walking_update(1_000, 1, CONTROL_AT_POS))
            .unwrap();
        // The answer comes after the post has applied, and so sent.
        let _ = frames(&frame);
        let walk = {
            let seen = animations_in(&walker_feed);
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].0, walker);
            assert_eq!(seen[0].1.len(), 1);
            seen[0].1[0]
        };
        assert_eq!(walk.animation, default_animation("WALK").unwrap());
        assert_eq!(walk.object_id, walker);
        for feed in [&watcher_feed, &child_feed] {
            assert_eq!(animations_in(feed), [(walker, vec![walk])]);
        }
        frame
            .agent_update(walker, walking_update(1_100, 2, 0))
            .unwrap();
        let stand = Anim {
            animation: STAND,
            sequence: walk.sequence + 1,
            object_id: walker,
        };
        assert_eq!(next_animations(&walker_feed), [(walker, vec![stand])]);
        for feed in [&watcher_feed, &child_feed] {
            assert_eq!(animations_in(feed), [(walker, vec![stand])]);
        }
        frame
            .agent_update(child, walking_update(1_000, 1, CONTROL_AT_POS))
            .unwrap();
        wait_frames(&frame, 3);
        for feed in feeds {
            assert!(animations_in(feed).is_empty());
        }
        assert!(animations_in(&closed_feed).is_empty());
    }

    /// `HandleAgentAnimation`: one pack per packet to every open viewer, with
    /// the started animation after the default and no object, and one even
    /// when nothing changed. A child is refused: no change and no pack.
    #[test]
    fn a_viewer_animation_packet_sends_one_pack_and_a_child_is_refused() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let dancer = Uuid::from_u128(120);
        let watcher = Uuid::from_u128(121);
        let (_, dancer_feed, _) = attach(&frame, dancer);
        let (_, watcher_feed, _) = attach(&frame, watcher);
        for agent in [dancer, watcher] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
            reuse(&frame, agent);
        }
        wait_frames(&frame, 3);
        for feed in [&dancer_feed, &watcher_feed] {
            let _ = feed.take_avatar_packets(usize::MAX);
        }
        let dance = Uuid::from_u128(0xda);
        frame.agent_animation(dancer, vec![(dance, true)]).unwrap();
        let _ = frames(&frame);
        let started = animations_in(&dancer_feed);
        assert_eq!(started.len(), 1);
        let set = &started[0].1;
        assert_eq!(set.len(), 2);
        assert_eq!(set[1].animation, dance);
        assert_eq!(set[1].object_id, Uuid::nil());
        assert_eq!(animations_in(&watcher_feed), started);
        frame.agent_animation(dancer, vec![(dance, false)]).unwrap();
        frame.agent_animation(dancer, Vec::new()).unwrap();
        let _ = frames(&frame);
        let default = vec![set[0]];
        let stopped = vec![(dancer, default.clone()), (dancer, default)];
        assert_eq!(animations_in(&dancer_feed), stopped);
        assert_eq!(animations_in(&watcher_feed), stopped);

        frame.set_child(dancer, true).unwrap();
        frame.agent_animation(dancer, vec![(dance, true)]).unwrap();
        let _ = frames(&frame);
        frame.set_child(dancer, false).unwrap();
        frame.agent_animation(dancer, Vec::new()).unwrap();
        let _ = frames(&frame);
        // The refused start left the set as it was.
        assert_eq!(animations_in(&watcher_feed), [(dancer, vec![set[0]])]);
    }

    /// The checked `enableflyslow` reaches every avatar: one already there
    /// and one that arrives later.
    #[test]
    fn the_region_fly_slow_setting_reaches_the_avatars() {
        use crate::animation::default_animation;
        let frame = TerrainFrame::start_without_map().unwrap();
        let fly = |agent: Uuid| {
            reuse(&frame, agent);
            frame
                .agent_update(
                    agent,
                    walking_update(1_000, 1, CONTROL_FLY | CONTROL_AT_POS),
                )
                .unwrap();
            frame
                .departure(agent)
                .unwrap()
                .blocking_wait()
                .unwrap()
                .unwrap()
                .animations
                .default_animation
                .unwrap()
                .animation
        };
        let before = Uuid::from_u128(25);
        login(&frame, before, pose_at([128.0, 128.0, 40.0]));
        assert_eq!(fly(before), default_animation("FLY").unwrap());
        let early = Uuid::from_u128(26);
        login(&frame, early, pose_at([128.0, 128.0, 40.0]));
        frame.set_fly_slow(true).unwrap().blocking_wait().unwrap();
        let later = Uuid::from_u128(27);
        login(&frame, later, pose_at([128.0, 128.0, 40.0]));
        let slow = default_animation("FLYSLOW").unwrap();
        assert_eq!(fly(early), slow);
        assert_eq!(fly(later), slow);
    }

    #[test]
    fn a_hop_completion_takes_the_returning_agent_data() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(16);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, agent);
        // Before departure: walking, far 96, always-run on.
        frame
            .agent_update(agent, walking_update(1_000, 1, CONTROL_AT_POS))
            .unwrap();
        frame.set_always_run(agent, true).unwrap();
        frame.set_child(agent, true).unwrap();
        let yaw = std::f32::consts::FRAC_1_SQRT_2;
        let stored = complete(
            &frame,
            agent,
            HopReturn {
                position: [20.0, 30.0, 40.0],
                look_at: [0.0, 1.0, 0.0],
                data: ReturnData {
                    velocity: [3.0, 0.0, 0.0],
                    far: 200.0,
                    body_rotation: [0.0, 0.0, 1.0, 0.0],
                    head_rotation: [0.0, 0.0, 0.25, 0.75],
                    control_flags: CONTROL_FLY,
                    always_run: false,
                    animations: crate::animation::AnimationTransfer::default(),
                },
            },
        );
        assert_eq!(stored.position, [20.0, 30.0, 40.0]);
        assert_eq!(stored.draw_distance, 200.0);
        assert_eq!(stored.control_flags, CONTROL_FLY);
        // The new root actor starts at rest, facing the look.
        assert_eq!(stored.velocity, [0.0, 0.0, 0.0]);
        assert!((stored.rotation[2] - yaw).abs() < 1e-5);
        assert!((stored.rotation[3] - yaw).abs() < 1e-5);
        let view = motion(&frame, agent);
        assert!(!view.always_run);
        assert!(view.flying);
        assert_eq!(view.head_rotation, [0.0, 0.0, 0.25, 0.75]);
        assert_eq!(view.target_velocity, [0.0, 0.0, 0.0]);
        assert_eq!(view.draw_distance, 200.0);
        // The actor flies once the arrival packet has sampled the pose.
        assert!(!flying(&frame, agent));
        assert_eq!(reuse(&frame, agent).position, [20.0, 30.0, 40.0]);
        assert!(flying(&frame, agent));
        // A far below 32 is clamped as `DrawDistance` is.
        let mut near = standing_return([20.0, 30.0, 40.0]);
        near.data.far = 8.0;
        assert_eq!(complete(&frame, agent, near).draw_distance, 32.0);
    }

    #[test]
    fn a_return_rests_and_a_child_is_not_stepped() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(21);
        login(
            &frame,
            agent,
            Presence {
                position: [8.0, 8.0, 25.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [2.0, 0.0, 0.0],
                control_flags: 0,
                draw_distance: 64.0,
            },
        );
        frame.set_child(Uuid::from_u128(99), true).unwrap();
        frame
            .agent_update(agent, walking_update(1_000, 1, CONTROL_AT_POS))
            .unwrap();
        assert!(motion(&frame, agent).target_velocity[0] > 0.0);
        let completed = complete(&frame, agent, standing_return([128.0, 128.0, 30.0]));
        assert_eq!(completed.position, [128.0, 128.0, 30.0]);
        assert_eq!(completed.velocity, [0.0, 0.0, 0.0]);
        assert_eq!(motion(&frame, agent).target_velocity, [0.0, 0.0, 0.0]);
        wait_frames(&frame, 2);
        let later = read(&frame, agent);
        assert_eq!(later.position[0], 128.0);
        assert_eq!(later.position[1], 128.0);
        assert_eq!(later.velocity, [0.0, 0.0, 0.0]);
        assert!(z_is_written_or_snapped(later.position[2], 30.0));
        frame
            .agent_update(agent, walking_update(2_000, 2, CONTROL_AT_POS))
            .unwrap();
        assert!(motion(&frame, agent).target_velocity[0] > 0.0);
        frame.set_child(agent, true).unwrap();
        let parked = read(&frame, agent).position;
        wait_frames(&frame, 2);
        assert_eq!(read(&frame, agent).position, parked);
        let reused = reuse(&frame, agent);
        assert_eq!(reused.velocity, [0.0, 0.0, 0.0]);
        assert_eq!(reused.position[0], parked[0]);
        assert_eq!(reused.position[1], parked[1]);
        assert_eq!(motion(&frame, agent).target_velocity, [0.0, 0.0, 0.0]);
        wait_frames(&frame, 2);
        let home = read(&frame, agent);
        assert_eq!(home.position[0], parked[0]);
        assert_eq!(home.position[1], parked[1]);
        assert_eq!(home.velocity, [0.0, 0.0, 0.0]);
    }

    /// QR29: the circuit reports the completion's position to GridUser and
    /// Presence, then samples it for `AgentMovementComplete`. Ticks in between
    /// must not move it, or the return lands at the snapped height.
    #[test]
    fn a_hop_completion_holds_the_landing_until_the_arrival_samples_it() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(29);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        reuse(&frame, agent);
        frame.set_child(agent, true).unwrap();
        let landing = [128.0, 128.0, 30.0];
        assert_eq!(
            complete(&frame, agent, standing_return(landing)).position,
            landing
        );
        wait_frames(&frame, 3);
        assert_eq!(read(&frame, agent).position, landing);
        // A walk posted before the sample is dropped by the arrival.
        frame
            .agent_update(agent, walking_update(3_000, 3, CONTROL_AT_POS))
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(read(&frame, agent).position, landing);
        let sampled = reuse(&frame, agent);
        assert_eq!(sampled.position, landing);
        assert_eq!(sampled.velocity, [0.0, 0.0, 0.0]);
        assert_eq!(motion(&frame, agent).target_velocity, [0.0, 0.0, 0.0]);
        // After the sample the actor is stepped again.
        wait_frames(&frame, 2);
        let stepped = read(&frame, agent).position;
        assert_eq!([stepped[0], stepped[1]], [128.0, 128.0]);
        assert_eq!(stepped[2], AVATAR_SIZE_Z);
    }

    #[test]
    fn a_teleport_stops_the_command_and_keeps_always_run() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(11);
        login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        frame
            .agent_update(agent, walking_update(1_000, 1, CONTROL_AT_POS))
            .unwrap();
        frame.set_always_run(agent, true).unwrap();
        assert!(motion(&frame, agent).target_velocity[0] > 0.0);
        teleport(&frame, agent, local([40.0, 200.0, 30.0], [1.0, 0.0, 0.0]));
        let stopped = motion(&frame, agent);
        assert_eq!(stopped.target_velocity, [0.0, 0.0, 0.0]);
        assert!(stopped.always_run);
        assert_eq!(read(&frame, agent).velocity, [0.0, 0.0, 0.0]);
    }

    /// `DeRezObjects`: the owner, a root, and `IsAttachment` (false for a stored
    /// group). Both open viewers get the immediate kill and the delayed kill.
    /// With trash on (the shipped default) every admitted delete journals a
    /// copy job; this test pins the check, the kills and the removal, and the
    /// silent denial — a denied delete names nothing, as only a denied
    /// TakeCopy alerts (2997–3013).
    #[test]
    fn delete_fans_out_two_kills_and_refuses_the_rest() {
        use std::sync::Arc;

        use crate::client_flags::OBJECT_MANIPULATE;
        use crate::terse::ViewerUpdate;
        use crate::xml::blank_part;
        use crate::{ObjectGroup, ObjectPart};

        let owner = Uuid::from_u128(1);
        let watcher_agent = Uuid::from_u128(2);
        let stranger = Uuid::from_u128(3);
        let god = Uuid::from_u128(4);
        let friend = Uuid::from_u128(5);
        let member = Uuid::from_u128(6);
        let group_id = Uuid::from_u128(0x70);

        let part = |id: u128, owner_id: Uuid| {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(id);
            part.owner_id = owner_id;
            part.last_owner_id = owner_id;
            part
        };
        let grouped = |parts: Vec<ObjectPart>| ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts,
        };
        let mut child = part(0x22, owner);
        child.link_num = 2;
        let mut worn = part(0x31, owner);
        worn.shape.pcode = 9;
        worn.shape.state = 4;
        let mut deeded = part(0x71, group_id);
        deeded.group_id = group_id;
        let groups = vec![
            grouped(vec![part(0x41, owner)]),
            grouped(vec![part(0x21, owner), child]),
            grouped(vec![worn]),
            grouped(vec![part(0x51, owner)]),
            grouped(vec![part(0x61, owner)]),
            grouped(vec![deeded]),
        ];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let agents = [owner, watcher_agent, stranger, god, friend, member];
        let feeds: Vec<_> = agents
            .iter()
            .map(|agent| attach(&frame, *agent).1)
            .collect();
        for agent in agents {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let local = |id: u128| {
            let id = Uuid::from_u128(id);
            frame
                .objects
                .groups
                .iter()
                .flat_map(|group| &group.parts)
                .find(|part| part.uuid == id)
                .unwrap()
                .local_id
        };
        let drain = |feed: &crate::terse::ViewerFeed| {
            while !feed.take_avatar_packets(64).is_empty() {}
            feed.begin_update_pass();
            while feed.take_update().is_some() {}
        };
        let kills = |feed: &crate::terse::ViewerFeed, root: u32| {
            let mut immediate = 0;
            loop {
                let batch = feed.take_avatar_packets(64);
                if batch.is_empty() {
                    break;
                }
                immediate += batch
                    .iter()
                    .filter(
                        |packet| matches!(packet, AvatarPacket::Kill(ids) if ids.contains(&root)),
                    )
                    .count();
            }
            feed.begin_update_pass();
            let mut delayed = 0;
            while let Some(update) = feed.take_update() {
                if let ViewerUpdate::Kill { local_id } = update
                    && local_id == root
                {
                    delayed += 1;
                }
            }
            (immediate, delayed)
        };
        for feed in &feeds {
            drain(feed);
        }

        let stranger_root = local(0x41);
        frame
            .derez_delete(stranger, Uuid::nil(), vec![stranger_root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(kills(&feeds[0], stranger_root), (0, 0));
        assert_eq!(kills(&feeds[1], stranger_root), (0, 0));
        assert!(frame.objects.describe(stranger_root).is_some());
        assert!(
            alert_texts(&feeds[0]).is_empty(),
            "a denied delete is silent"
        );
        assert!(alert_texts(&feeds[2]).is_empty());

        let link_root = local(0x21);
        let link_child = local(0x22);
        frame
            .derez_delete(owner, Uuid::nil(), vec![link_child])
            .unwrap();
        let _ = frames(&frame);
        assert!(frame.objects.describe(link_root).is_some());
        assert!(frame.objects.describe(link_child).is_some());
        assert_eq!(kills(&feeds[0], link_root), (0, 0));
        assert_eq!(kills(&feeds[1], link_root), (0, 0));

        frame
            .derez_delete(owner, Uuid::nil(), vec![link_root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(kills(&feeds[0], link_root), (1, 1));
        assert_eq!(kills(&feeds[1], link_root), (1, 1));
        assert!(frame.objects.describe(link_root).is_none());

        let worn_root = local(0x31);
        frame
            .derez_delete(owner, Uuid::nil(), vec![worn_root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(kills(&feeds[0], worn_root), (1, 1));
        assert_eq!(kills(&feeds[1], worn_root), (1, 1));
        assert!(frame.objects.describe(worn_root).is_none());

        let god_root = local(0x51);
        frame
            .set_delete_rights(
                god,
                DeleteRights {
                    is_god: true,
                    ..DeleteRights::default()
                },
            )
            .unwrap();
        frame
            .derez_delete(god, Uuid::nil(), vec![god_root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(kills(&feeds[0], god_root), (1, 1));
        assert_eq!(kills(&feeds[1], god_root), (1, 1));
        assert!(frame.objects.describe(god_root).is_none());

        let friend_root = local(0x61);
        let mut friend_rights = DeleteRights::default();
        friend_rights.friend_roots.insert(Uuid::from_u128(0x61));
        frame.set_delete_rights(friend, friend_rights).unwrap();
        frame
            .derez_delete(friend, Uuid::nil(), vec![friend_root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(kills(&feeds[0], friend_root), (1, 1));
        assert_eq!(kills(&feeds[1], friend_root), (1, 1));
        assert!(frame.objects.describe(friend_root).is_none());

        let deeded_root = local(0x71);
        let mut member_rights = DeleteRights::default();
        member_rights.groups.insert(group_id, OBJECT_MANIPULATE);
        frame.set_delete_rights(member, member_rights).unwrap();
        frame
            .derez_delete(member, Uuid::nil(), vec![deeded_root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(kills(&feeds[0], deeded_root), (1, 1));
        assert_eq!(kills(&feeds[1], deeded_root), (1, 1));
        assert!(frame.objects.describe(deeded_root).is_none());
    }

    /// A Delete with trash (Q213): the admitted group joins the copy queue the
    /// way an admitted Take does (`takeDeleteGroups`, `Scene.Inventory.cs`
    /// 2962–2966). The job carries the Delete action and the destination this
    /// call passed (zero here; `a_delete_carries_the_packet_destination_into_
    /// the_job` passes one), the root leaves the scene, and both viewers hold
    /// the immediate and the delayed kill. The adjust's full update is gone —
    /// the immediate kill drops it, as `SendKillObject` drops the queued
    /// updates.
    #[test]
    fn a_trashed_delete_journals_the_action_and_kills_and_removes() {
        use crate::ObjectGroup;
        use crate::xml::blank_part;
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(1);
        let watcher = Uuid::from_u128(2);
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x41);
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.name = "Own Box".into();
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        part.shape.pcode = 9;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let feeds = [attach(&frame, owner).1, attach(&frame, watcher).1];
        for agent in [owner, watcher] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let mut inbox = frame.take_inbox().unwrap();
        for feed in &feeds {
            drain_feed(feed);
        }
        let root = take_local(&frame, 0x41);
        frame.derez_delete(owner, Uuid::nil(), vec![root]).unwrap();
        let _ = frames(&frame);
        assert_eq!(take_kills(&feeds[0], root), (1, 1));
        assert_eq!(take_kills(&feeds[1], root), (1, 1));
        assert!(frame.objects.describe(root).is_none());
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, owner);
        assert_eq!(job.action, crate::take::DerezAction::Delete);
        assert_eq!(job.destination, Uuid::nil());
        assert_eq!(job.groups.len(), 1);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x41));
        assert!(inbox.try_recv().is_err());
    }

    /// A delete carries the packet's `DestinationID` into the copy job, the way
    /// a take does. `CreateItemForObject` reads it for a delete twice — the
    /// guard on the second Trash lookup at 813–818 and the folder itself at
    /// 869–871 — so a frame that zeroed it would send every delete down the
    /// zero-destination arm and put the copy where the viewer did not ask.
    #[test]
    fn a_delete_carries_the_packet_destination_into_the_job() {
        use crate::ObjectGroup;
        use crate::xml::blank_part;
        use ferroan_types::PERM_ALL_AND_EXPORT;

        let owner = Uuid::from_u128(1);
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x51);
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.name = "Trashed Box".into();
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.shape.pcode = 9;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let feed = attach(&frame, owner).1;
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let mut inbox = frame.take_inbox().unwrap();
        drain_feed(&feed);
        let root = take_local(&frame, 0x51);
        let destination = Uuid::from_u128(0x77);
        frame.derez_delete(owner, destination, vec![root]).unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, owner);
        assert_eq!(job.action, crate::take::DerezAction::Delete);
        assert_eq!(
            job.destination, destination,
            "the viewer's destination reaches the job instead of zero"
        );
        assert_eq!(job.groups.len(), 1);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x51));
        assert!(inbox.try_recv().is_err());
    }

    /// A Delete without trash (Q213): the setting is off and the deleter owns
    /// the object, so the group joins `deleteGroups` (2964–2965) and is removed
    /// at once — no copy job rides, the store row is queued for deletion
    /// through the backup channel (`DeleteSceneObject`'s `RemoveObject`), and
    /// both viewers hold the two kills. A removed group is hidden from every
    /// later backup, so the row stays gone.
    #[test]
    fn a_delete_without_trash_queues_the_row_delete_without_a_job() {
        use crate::ObjectGroup;
        use crate::xml::blank_part;
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(1);
        let watcher = Uuid::from_u128(2);
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x41);
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.name = "Own Box".into();
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        part.shape.pcode = 9;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let feeds = [attach(&frame, owner).1, attach(&frame, watcher).1];
        for agent in [owner, watcher] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let mut inbox = frame.take_inbox().unwrap();
        frame.set_use_trash_on_delete(false).unwrap();
        let _ = frames(&frame);
        for feed in &feeds {
            drain_feed(feed);
        }
        let root = take_local(&frame, 0x41);
        frame.derez_delete(owner, Uuid::nil(), vec![root]).unwrap();
        let _ = frames(&frame);
        assert!(
            inbox.try_recv().is_err(),
            "no copy job rides a plain delete"
        );
        assert_eq!(take_kills(&feeds[0], root), (1, 1));
        assert_eq!(take_kills(&feeds[1], root), (1, 1));
        assert!(frame.objects.describe(root).is_none());
        let mut backup = frame.take_backup_inbox().unwrap();
        let queued = backup.try_recv().unwrap();
        assert_eq!(queued.batch.delete, vec![Uuid::from_u128(0x41)]);
        assert!(queued.batch.save.is_empty());
        assert!(!queued.finish);
    }

    /// The god arm of the trash decision (2962): `sp.IsGod &&
    /// grp.OwnerID.NotEqual(sp.UUID)` sends another owner's object down the
    /// copy path even with the setting off — the item goes to the object
    /// owner's Lost and Found, and the prim leaves with the two kills on every
    /// open viewer, the god included.
    #[test]
    fn a_god_delete_trashes_another_s_object_even_without_the_setting() {
        use crate::ObjectGroup;
        use crate::xml::blank_part;
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(1);
        let watcher = Uuid::from_u128(2);
        let god = Uuid::from_u128(4);
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x41);
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.name = "Own Box".into();
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        part.shape.pcode = 9;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let owner_feed = attach(&frame, owner).1;
        let watcher_feed = attach(&frame, watcher).1;
        let god_feed = attach(&frame, god).1;
        for agent in [owner, watcher, god] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        frame
            .set_delete_rights(
                god,
                DeleteRights {
                    is_god: true,
                    ..DeleteRights::default()
                },
            )
            .unwrap();
        frame.set_use_trash_on_delete(false).unwrap();
        let _ = frames(&frame);
        let mut inbox = frame.take_inbox().unwrap();
        for feed in [&owner_feed, &watcher_feed, &god_feed] {
            drain_feed(feed);
        }
        let root = take_local(&frame, 0x41);
        frame.derez_delete(god, Uuid::nil(), vec![root]).unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, god);
        assert_eq!(job.action, crate::take::DerezAction::Delete);
        for feed in [&owner_feed, &watcher_feed, &god_feed] {
            assert_eq!(take_kills(feed, root), (1, 1));
        }
        assert!(frame.objects.describe(root).is_none());
    }

    /// A freshly rezzed prim can be deleted (Q213 closes the gap the P2.5c1
    /// record handed over): the delete check resolves the runtime part as its
    /// own root, the way the take check does. Before it did, `live_linkset`
    /// never answered for a runtime part and the delete was refused.
    #[test]
    fn a_freshly_rezzed_prim_can_be_deleted() {
        use crate::rez;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(70);
        let parcels = crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29),
        );
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::new(vec![]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let mut inbox = frame.take_inbox().unwrap();
        drain_feed(&feed);
        frame.object_add(owner, rez::tests_request(0.5, 0)).unwrap();
        wait_until(&frame, |f| !f.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        drain_feed(&feed);

        frame
            .derez_delete(owner, Uuid::nil(), vec![local_id])
            .unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.action, crate::take::DerezAction::Delete);
        assert_eq!(job.groups[0].parts[0].local_id, local_id);
        assert!(frame.objects.describe(local_id).is_none());
        assert!(!frame.objects.runtime_ids().contains(&local_id));
        assert_eq!(take_kills(&feed, local_id), (1, 1));
    }

    /// A Delete without trash on a freshly rezzed prim (Q213): the review
    /// asked for the one combination the two delete tests left open. The
    /// uuid resolves through `parts_of`, which answers a runtime part as its
    /// own root, the row delete rides the backup queue for that uuid, the
    /// prim leaves the scene with both kills, and no copy job rides.
    #[test]
    fn a_rezzed_prim_deleted_without_trash_leaves_the_scene_and_the_store() {
        use crate::rez;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(70);
        let parcels = crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29),
        );
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::new(vec![]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let mut inbox = frame.take_inbox().unwrap();
        let mut backup = frame.take_backup_inbox().unwrap();
        frame.set_use_trash_on_delete(false).unwrap();
        let _ = frames(&frame);
        drain_feed(&feed);
        frame.object_add(owner, rez::tests_request(0.5, 0)).unwrap();
        wait_until(&frame, |f| !f.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let uuid = frame
            .objects
            .parts_of(local_id)
            .map(|(_, root)| root.uuid)
            .expect("the runtime part resolves");
        drain_feed(&feed);

        frame
            .derez_delete(owner, Uuid::nil(), vec![local_id])
            .unwrap();
        let _ = frames(&frame);
        assert!(
            inbox.try_recv().is_err(),
            "no copy job rides a plain delete"
        );
        assert!(frame.objects.describe(local_id).is_none());
        assert!(!frame.objects.runtime_ids().contains(&local_id));
        assert_eq!(take_kills(&feed, local_id), (1, 1));
        let queued = backup.try_recv().expect("the row delete rides the queue");
        assert_eq!(queued.batch.delete, vec![uuid]);
        assert!(queued.batch.save.is_empty());
        assert!(!queued.finish);
    }

    /// The `UpdateCreateInventoryItem` reply's recipient
    /// (`CopyBundleToInventory` 623–640): the deleter's own client when the
    /// item owner is the deleter, the item owner's presence otherwise, and
    /// nobody when that presence is gone — C#'s `notifyUser?.` swallows the
    /// absent presence the way the frame swallows an absent viewer.
    #[test]
    fn the_create_update_reply_reaches_the_resolved_recipient() {
        let owner = Uuid::from_u128(1);
        let stranger = Uuid::from_u128(2);
        let absent = Uuid::from_u128(9);
        let frame = TerrainFrame::start_without_map().unwrap();
        let feeds = [attach(&frame, owner).1, attach(&frame, stranger).1];
        for agent in [owner, stranger] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let item = |owner_id: Uuid| crate::CreateUpdateItem {
            item_id: Uuid::from_u128(0x100),
            asset_id: Uuid::from_u128(0x200),
            folder: Uuid::from_u128(0x300),
            creator_id: Uuid::from_u128(3),
            owner_id,
            group_id: Uuid::nil(),
            group_owned: false,
            base_mask: 0x8e00f,
            owner_mask: 0x8e00f,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0x80000,
            asset_type: 6,
            inv_type: 6,
            flags: 0,
            sale_type: 0,
            sale_price: 0,
            name: "box".into(),
            description: String::new(),
            creation_date: 1_700_000_000,
        };
        let replies = |feed: &crate::terse::ViewerFeed| {
            feed.take_avatar_packets(64)
                .into_iter()
                .filter_map(|packet| match packet {
                    AvatarPacket::CreateUpdate(update) => Some((
                        update.agent_data.agent_id,
                        update.inventory_data[0].owner_id,
                        update.inventory_data[0].item_id,
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for feed in &feeds {
            drain_feed(feed);
        }
        // The deleter's own delete: the item owner is the deleter, and the
        // reply rides the deleter's feed.
        frame.inventory_create_update(owner, item(owner)).unwrap();
        let _ = frames(&frame);
        assert_eq!(
            replies(&feeds[0]),
            vec![(owner, owner, Uuid::from_u128(0x100))]
        );
        assert!(replies(&feeds[1]).is_empty());
        // Another owner's delete: the item owner's presence gets the reply,
        // addressed to that presence.
        frame
            .inventory_create_update(owner, item(stranger))
            .unwrap();
        let _ = frames(&frame);
        assert!(replies(&feeds[0]).is_empty());
        assert_eq!(
            replies(&feeds[1]),
            vec![(stranger, stranger, Uuid::from_u128(0x100))]
        );
        // The absent owner: nobody is told, as `notifyUser?.` does nothing.
        frame.inventory_create_update(owner, item(absent)).unwrap();
        let _ = frames(&frame);
        assert!(replies(&feeds[0]).is_empty());
        assert!(replies(&feeds[1]).is_empty());
    }

    /// A stored scene of four boxes for the take tests: the owner's own default
    /// box, a stranger's copyable box, a stranger's locked box and a linked
    /// pair. Every feed is drained, and the take inbox is in hand.
    fn take_scene() -> (
        TerrainFrame,
        [Arc<crate::terse::ViewerFeed>; 3],
        Uuid,
        Uuid,
        Uuid,
        crate::take::TakeInbox,
    ) {
        use crate::xml::blank_part;
        use crate::{ObjectGroup, ObjectPart};
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_COPY, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(1);
        let stranger = Uuid::from_u128(2);
        let watcher = Uuid::from_u128(3);
        let part = |id: u128, owner_id: Uuid, name: &str, everyone: u32| {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(id);
            part.owner_id = owner_id;
            part.last_owner_id = owner_id;
            part.name = name.into();
            part.owner_mask = PERM_ALL_AND_EXPORT;
            part.base_mask = PERM_ALL_AND_EXPORT;
            part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
            part.everyone_mask = everyone;
            part.shape.pcode = 9;
            part
        };
        let grouped = |parts: Vec<ObjectPart>| ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts,
        };
        let mut child = part(0x22, owner, "Child", 0);
        child.link_num = 2;
        let mut groups = vec![
            grouped(vec![part(0x41, owner, "Own Box", 0)]),
            grouped(vec![part(
                0x42,
                stranger,
                "Copy Box",
                PERM_COPY | PERM_TRANSFER,
            )]),
            grouped(vec![part(0x43, stranger, "Locked Box", 0)]),
            grouped(vec![part(0x44, stranger, "Another Box", 0)]),
            grouped(vec![part(0x21, owner, "Link Root", 0), child]),
        ];
        // Own Box carries folded next-owner bits the copy narrowing clears, so
        // the refusal test can see a stripped mask on the live part.
        groups[0].parts[0].next_owner_mask |= ferroan_types::PERM_FOLDED_MASK;
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let feeds = [
            attach(&frame, owner).1,
            attach(&frame, stranger).1,
            attach(&frame, watcher).1,
        ];
        for agent in [owner, stranger, watcher] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let inbox = frame.take_inbox().unwrap();
        (frame, feeds, owner, stranger, watcher, inbox)
    }

    /// The local id of the stored part with `uuid`.
    fn take_local(frame: &TerrainFrame, uuid: u128) -> u32 {
        let uuid = Uuid::from_u128(uuid);
        frame
            .objects
            .groups
            .iter()
            .flat_map(|group| &group.parts)
            .find(|part| part.uuid == uuid)
            .unwrap()
            .local_id
    }

    fn drain_feed(feed: &crate::terse::ViewerFeed) {
        while !feed.take_avatar_packets(64).is_empty() {}
        feed.begin_update_pass();
        while feed.take_update().is_some() {}
    }

    /// The immediate and delayed kills of one root, as the delete test counts
    /// them.
    fn take_kills(feed: &crate::terse::ViewerFeed, root: u32) -> (usize, usize) {
        use crate::terse::ViewerUpdate;
        let mut immediate = 0;
        loop {
            let batch = feed.take_avatar_packets(64);
            if batch.is_empty() {
                break;
            }
            immediate += batch
                .iter()
                .filter(|packet| matches!(packet, AvatarPacket::Kill(ids) if ids.contains(&root)))
                .count();
        }
        feed.begin_update_pass();
        let mut delayed = 0;
        while let Some(update) = feed.take_update() {
            if let ViewerUpdate::Kill { local_id } = update
                && local_id == root
            {
                delayed += 1;
            }
        }
        (immediate, delayed)
    }

    /// `DeRezObjects` denials (Scene.Inventory.cs 2995–3013): a denied
    /// TakeCopy names the group once, several names join with ", ", a denied
    /// Take is silent, a missing part sends nothing (TB183), and a child part
    /// is skipped before the adjust. The prims stay and no job rides out.
    #[test]
    fn take_denials_name_a_copy_only_and_keep_everything() {
        let (frame, feeds, owner, _stranger, _watcher, mut inbox) = take_scene();
        for feed in &feeds {
            drain_feed(feed);
        }
        let local = |id: u128| take_local(&frame, id);

        // One denied TakeCopy names the object once (2997–3001). The adjust
        // still ran, so every viewer holds the root's full update.
        let locked = local(0x43);
        frame
            .derez_take(owner, true, Uuid::nil(), vec![locked])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(
            alert_texts(&feeds[0]),
            ["No permission to take copy object Locked Box"]
        );
        assert!(alert_texts(&feeds[1]).is_empty());
        assert!(alert_texts(&feeds[2]).is_empty());
        assert!(frame.objects.describe(locked).is_some());
        assert_eq!(full_flags(&feeds[0], owner).len(), 1);
        assert_eq!(full_flags(&feeds[1], owner).len(), 1);
        assert_eq!(full_flags(&feeds[2], owner).len(), 1);
        assert!(inbox.try_recv().is_err());

        // Several names join into one alert (3002–3012).
        let another = local(0x44);
        frame
            .derez_take(owner, true, Uuid::nil(), vec![locked, another])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(
            alert_texts(&feeds[0]),
            ["No permission to take copy object Locked Box, Another Box"]
        );
        assert!(frame.objects.describe(locked).is_some());
        assert!(frame.objects.describe(another).is_some());
        assert!(inbox.try_recv().is_err());
        for feed in &feeds {
            drain_feed(feed);
        }

        // A denied Take is silent (2944–2948): the copyable box passes
        // TakeCopy but not Take, and nothing is sent for the denial.
        let copy_box = local(0x42);
        frame
            .derez_take(owner, false, Uuid::nil(), vec![copy_box])
            .unwrap();
        let _ = frames(&frame);
        assert!(alert_texts(&feeds[0]).is_empty());
        assert!(frame.objects.describe(copy_box).is_some());
        assert!(inbox.try_recv().is_err());
        // The denied Take still ran its adjust, so drain that full update.
        for feed in &feeds {
            drain_feed(feed);
        }

        // A missing part sends nothing (TB183), and a child part is skipped
        // before the adjust (2913): no full update reaches any viewer.
        frame
            .derez_take(owner, true, Uuid::nil(), vec![9999])
            .unwrap();
        let child = local(0x22);
        frame
            .derez_take(owner, false, Uuid::nil(), vec![child])
            .unwrap();
        let _ = frames(&frame);
        assert!(alert_texts(&feeds[0]).is_empty());
        assert!(full_flags(&feeds[0], owner).is_empty());
        assert!(full_flags(&feeds[1], owner).is_empty());
        assert!(full_flags(&feeds[2], owner).is_empty());
        assert!(inbox.try_recv().is_err());
    }

    /// An admitted TakeCopy (`Scene.Inventory.cs` 2935–2941, then
    /// `CopyBundleToInventory` 538–545): the job carries the taker, the action
    /// and the snapshot with the narrowed next-owner mask. The prim stays and
    /// every viewer holds the adjust's full update, revised onto the narrowed
    /// mask without a kill.
    #[test]
    fn an_admitted_take_copy_journals_the_snapshot_and_keeps_the_prim() {
        use crate::ObjectGroup;
        use crate::xml::blank_part;
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_FOLDED_MASK, PERM_MOVE};

        let owner = Uuid::from_u128(1);
        let watcher = Uuid::from_u128(2);
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x41);
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.name = "Own Box".into();
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        // Folded bits only: the narrowing clears them and sets Move.
        part.next_owner_mask = PERM_FOLDED_MASK;
        part.shape.pcode = 9;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let feeds = [attach(&frame, owner).1, attach(&frame, watcher).1];
        for agent in [owner, watcher] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let mut inbox = frame.take_inbox().unwrap();
        for feed in &feeds {
            drain_feed(feed);
        }
        let root = take_local(&frame, 0x41);
        frame
            .derez_take(owner, true, Uuid::nil(), vec![root])
            .unwrap();
        let _ = frames(&frame);
        assert!(alert_texts(&feeds[0]).is_empty());
        // The adjust's full update reached both viewers, once each. (The kill
        // helper drains the same queues, so it reads after this one.)
        assert_eq!(full_flags(&feeds[0], owner).len(), 1);
        assert_eq!(full_flags(&feeds[1], watcher).len(), 1);
        assert_eq!(take_kills(&feeds[0], root), (0, 0));
        assert_eq!(take_kills(&feeds[1], root), (0, 0));
        // The prim stays, with the narrowed mask on the live part.
        assert!(frame.objects.describe(root).is_some());
        assert_eq!(
            frame.objects.view(root).unwrap().part.next_owner_mask,
            PERM_MOVE
        );
        // The job carries the taker, the action and the narrowed snapshot.
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, owner);
        assert_eq!(job.action, crate::take::DerezAction::TakeCopy);
        assert_eq!(job.destination, Uuid::nil());
        assert_eq!(job.groups.len(), 1);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x41));
        assert_eq!(job.groups[0].parts[0].next_owner_mask, PERM_MOVE);
        assert!(inbox.try_recv().is_err());
    }

    /// An admitted Take (`Scene.Inventory.cs` 2944–2948, then
    /// `DeleteToInventory` → `DeleteGroupFromScene`): the job rides out, the
    /// root leaves the scene, and both viewers hold the immediate and the
    /// delayed kill. The adjust's full update is gone — `SendKillObject`
    /// drops the queued updates the way the immediate kill does here.
    #[test]
    fn an_admitted_take_kills_and_removes_and_journals() {
        use crate::ObjectGroup;
        use crate::xml::blank_part;
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(1);
        let watcher = Uuid::from_u128(2);
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x41);
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.name = "Own Box".into();
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        part.shape.pcode = 9;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let feeds = [attach(&frame, owner).1, attach(&frame, watcher).1];
        for agent in [owner, watcher] {
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let mut inbox = frame.take_inbox().unwrap();
        for feed in &feeds {
            drain_feed(feed);
        }
        let root = take_local(&frame, 0x41);
        frame
            .derez_take(owner, false, Uuid::nil(), vec![root])
            .unwrap();
        let _ = frames(&frame);
        // The kill helper drains the avatar packets first, so it reads before
        // the alert check.
        assert_eq!(take_kills(&feeds[0], root), (1, 1));
        assert_eq!(take_kills(&feeds[1], root), (1, 1));
        assert!(alert_texts(&feeds[0]).is_empty());
        assert!(frame.objects.describe(root).is_none());
        // The kill dropped the adjust's full update from both feeds.
        assert!(full_flags(&feeds[0], owner).is_empty());
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, owner);
        assert_eq!(job.action, crate::take::DerezAction::Take);
        assert_eq!(job.groups.len(), 1);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x41));
        assert!(inbox.try_recv().is_err());
    }

    /// The two checks differ (`PermissionsModule.CanTakeObject` 1964–2003,
    /// `CanTakeCopyObject` 2005–2027): the copyable box passes a stranger's
    /// TakeCopy on its everyone mask but refuses the stranger's Take, which
    /// needs owner, god, friend or group. A god passes both on the locked box.
    #[test]
    fn take_and_take_copy_follow_their_different_checks() {
        let (frame, feeds, owner, _stranger, _watcher, mut inbox) = take_scene();
        let god = Uuid::from_u128(4);
        let god_feed = attach(&frame, god).1;
        login(&frame, god, pose_at([120.0, 128.0, 25.0]));
        let rights = DeleteRights {
            is_god: true,
            ..Default::default()
        };
        frame.set_delete_rights(god, rights).unwrap();
        for feed in feeds.iter().chain(std::iter::once(&god_feed)) {
            drain_feed(feed);
        }

        // The stranger's copyable box: the taker's TakeCopy passes on the
        // everyone mask (2005–2027).
        let copy_box = take_local(&frame, 0x42);
        frame
            .derez_take(owner, true, Uuid::nil(), vec![copy_box])
            .unwrap();
        let _ = frames(&frame);
        assert!(alert_texts(&feeds[0]).is_empty());
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, owner);
        assert_eq!(job.action, crate::take::DerezAction::TakeCopy);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x42));
        assert!(frame.objects.describe(copy_box).is_some());

        // The locked box: a god takes it (CanTakeObject's god arm), so it
        // leaves with the two kills, and the job carries the packet's
        // destination folder through.
        let locked = take_local(&frame, 0x43);
        frame
            .derez_take(god, false, Uuid::from_u128(0x50), vec![locked])
            .unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, god);
        assert_eq!(job.action, crate::take::DerezAction::Take);
        assert_eq!(job.destination, Uuid::from_u128(0x50));
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x43));
        assert!(frame.objects.describe(locked).is_none());
        for feed in feeds.iter().chain(std::iter::once(&god_feed)) {
            assert_eq!(take_kills(feed, locked), (1, 1));
        }
        // A god take-copy passes the copy check through the privileged mask,
        // and leaves the prim.
        let another = take_local(&frame, 0x44);
        frame
            .derez_take(god, true, Uuid::nil(), vec![another])
            .unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, god);
        assert_eq!(job.action, crate::take::DerezAction::TakeCopy);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x44));
        assert!(frame.objects.describe(another).is_some());
        assert!(inbox.try_recv().is_err());
    }

    /// The friend arm of `CanTakeObject` (1986) asks `IsFriendWithPerms(object,
    /// owner)` — the object's UUID, the TB96 overload — and `friend_roots`
    /// injects exactly that answer, the engine passing the root as the grantee
    /// on the Take arm. `CanTakeCopyObject` (2005–2027) has no such arm: the
    /// copy path's only friend query is the acting agent's friend list
    /// (`GetObjectPermissions` 1022), which the region does not wire, so a
    /// friend's take-copy falls to the masks like any stranger's. The delete
    /// side pins the same arm in its rights walk; this is the take side's.
    #[test]
    fn a_friend_of_the_owner_takes_the_box_but_not_its_copy() {
        let (frame, feeds, _owner, _stranger, watcher, mut inbox) = take_scene();
        for feed in &feeds {
            drain_feed(feed);
        }
        let local = |id: u128| take_local(&frame, id);

        // The watcher holds no grant on the stranger's locked box: a denied
        // Take is silent (2944–2948) and the box stays.
        let locked = local(0x43);
        frame
            .derez_take(watcher, false, Uuid::nil(), vec![locked])
            .unwrap();
        let _ = frames(&frame);
        for feed in feeds.iter() {
            assert!(alert_texts(feed).is_empty());
        }
        assert!(frame.objects.describe(locked).is_some());
        assert!(inbox.try_recv().is_err());
        for feed in &feeds {
            drain_feed(feed);
        }

        // A friend of the box's owner takes it: the TB96 arm fires on the root
        // id, with the two kills on every viewer.
        let friend = Uuid::from_u128(8);
        let friend_feed = attach(&frame, friend).1;
        login(&frame, friend, pose_at([128.0, 128.0, 25.0]));
        let mut rights = DeleteRights::default();
        rights.friend_roots.insert(Uuid::from_u128(0x43));
        // Both boxes carry the grant, so the copy step below tells a closure
        // that honours `friend_roots` for the acting agent apart from one that
        // only answers the root-keyed TB96 query.
        rights.friend_roots.insert(Uuid::from_u128(0x44));
        frame.set_delete_rights(friend, rights).unwrap();
        drain_feed(&friend_feed);
        frame
            .derez_take(friend, false, Uuid::nil(), vec![locked])
            .unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.agent, friend);
        assert_eq!(job.action, crate::take::DerezAction::Take);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x43));
        assert!(frame.objects.describe(locked).is_none());
        for feed in feeds.iter().chain(std::iter::once(&friend_feed)) {
            assert_eq!(take_kills(feed, locked), (1, 1));
        }

        // The same friend's take-copy of the everyone-locked Another Box: the
        // copy path has no TB96 arm, so the denial names the box to the taker
        // alone and the prim stays.
        let another = local(0x44);
        frame
            .derez_take(friend, true, Uuid::nil(), vec![another])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(
            alert_texts(&friend_feed),
            ["No permission to take copy object Another Box"]
        );
        for feed in feeds.iter() {
            assert!(alert_texts(feed).is_empty());
        }
        assert!(frame.objects.describe(another).is_some());
        assert!(inbox.try_recv().is_err());
    }

    /// A freshly rezzed prim is takeable: the permission check resolves the
    /// runtime part as its own root. The take-copy leaves it in the runtime
    /// set; the take removes it with the two kills.
    #[test]
    fn a_freshly_rezzed_prim_can_be_taken_and_copied() {
        use crate::rez;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(70);
        let parcels = crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29),
        );
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::new(vec![]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let mut inbox = frame.take_inbox().unwrap();
        drain_feed(&feed);
        frame.object_add(owner, rez::tests_request(0.5, 0)).unwrap();
        wait_until(&frame, |f| !f.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        drain_feed(&feed);

        // The take-copy leaves the runtime prim in place.
        frame
            .derez_take(owner, true, Uuid::nil(), vec![local_id])
            .unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.action, crate::take::DerezAction::TakeCopy);
        assert_eq!(job.groups.len(), 1);
        assert_eq!(job.groups[0].parts[0].local_id, local_id);
        assert!(frame.objects.describe(local_id).is_some());
        assert!(frame.objects.runtime_ids().contains(&local_id));

        // The take removes it, with the immediate and the delayed kill.
        frame
            .derez_take(owner, false, Uuid::nil(), vec![local_id])
            .unwrap();
        let _ = frames(&frame);
        let job = inbox.try_recv().unwrap();
        assert_eq!(job.action, crate::take::DerezAction::Take);
        assert!(frame.objects.describe(local_id).is_none());
        assert!(!frame.objects.runtime_ids().contains(&local_id));
        assert_eq!(take_kills(&feed, local_id), (1, 1));
    }

    /// The take queue is a Ferroan bound (`region.take-jobs`): the sixteenth
    /// job rides out, the seventeenth refuses before any group is copied and
    /// before any kill — the slot is reserved before the snapshot loop, so
    /// the refused call snapshots nothing — and the prim stays with its
    /// next-owner mask and its pending update alone. The narrowing lands on
    /// the live part only once the queue admits the job, as C# narrows inside
    /// the copy that always runs. C#'s deleter queue is unbounded. Both
    /// refused calls are made: a TakeCopy, which has no kill to precede, and
    /// a Take, whose kill block runs after the queue — the path the guarantee
    /// names is the one that carries a kill. The tail follows the slot's
    /// whole life: the inbox frees a reserved slot as it takes the job, and
    /// the freed slot admits the next call.
    #[test]
    fn a_full_take_queue_refuses_before_any_kill() {
        let _limits = crate::parcels::limits_lock();
        let (frame, feeds, owner, _stranger, _watcher, mut inbox) = take_scene();
        for feed in &feeds {
            drain_feed(feed);
        }
        let root = take_local(&frame, 0x41);
        let filler = take_local(&frame, 0x42);
        let mask_before = frame.objects.view(root).unwrap().part.next_owner_mask;
        let crc_before = take_wire_crc(&frame, root);
        let before = crate::parcels::limit_hits("region.take-jobs", "refuse");
        // Sixteen jobs on the copy box fill the queue; the seventeenth
        // refuses at the reservation, before the snapshot loop runs.
        for _ in 0..TAKE_JOBS {
            frame
                .derez_take(owner, true, Uuid::nil(), vec![filler])
                .unwrap();
            let _ = frames(&frame);
        }
        assert_eq!(
            frame.take_waiting.load(Ordering::Acquire),
            TAKE_JOBS,
            "the sixteen reservations hold the queue count"
        );
        // The refused call targets the own box, whose folded next-owner bits
        // the narrowing would observably strip.
        let prepared = frame.objects.take_prepared();
        frame
            .derez_take(owner, true, Uuid::nil(), vec![root])
            .unwrap();
        let _ = frames(&frame);
        assert!(crate::parcels::limit_hits("region.take-jobs", "refuse") > before);
        // The refusal copied nothing: the refused call never reached the
        // snapshot loop, so the prepared count is the fillers' alone.
        assert_eq!(
            frame.objects.take_prepared(),
            prepared,
            "the refused call snapshotted no group"
        );
        // The refusal stripped nothing: the mask is the fixture's, and the
        // pending update is the adjust's, at the CRC the adjust advanced.
        assert_eq!(
            frame.objects.view(root).unwrap().part.next_owner_mask,
            mask_before
        );
        assert_eq!(take_wire_crc(&frame, root), crc_before.wrapping_add(1));
        assert!(frame.objects.describe(root).is_some());
        assert_eq!(take_kills(&feeds[0], root), (0, 0));
        // The guarantee on the path a kill follows. The queue is still full —
        // nothing has been taken out of it — so a Take refuses at the
        // reservation before the kill block after `try_send` runs: the root
        // stays in the world, no viewer is told to kill it, and the bound
        // reports again.
        let hits = crate::parcels::limit_hits("region.take-jobs", "refuse");
        frame
            .derez_take(owner, false, Uuid::nil(), vec![root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(
            crate::parcels::limit_hits("region.take-jobs", "refuse"),
            hits + 1
        );
        assert!(frame.objects.describe(root).is_some());
        assert_eq!(
            frame.objects.view(root).unwrap().part.next_owner_mask,
            mask_before
        );
        assert_eq!(frame.objects.take_prepared(), prepared);
        for feed in &feeds {
            assert_eq!(take_kills(feed, root), (0, 0));
        }
        // Neither refused call rode out; the sixteen fillers did. Each
        // receipt frees its reserved slot, so the count falls to zero.
        for _ in 0..TAKE_JOBS {
            let job = inbox.try_recv().expect("a job rides out");
            assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x42));
        }
        assert_eq!(
            frame.take_waiting.load(Ordering::Acquire),
            0,
            "draining the inbox freed every reserved slot"
        );
        assert!(inbox.try_recv().is_err());
        // The freed slots admit the next call: the reservation follows the
        // queue down and back up, and the job rides out.
        frame
            .derez_take(owner, true, Uuid::nil(), vec![filler])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(frame.take_waiting.load(Ordering::Acquire), 1);
        let job = inbox.try_recv().expect("the freed slot admits the job");
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x42));
        assert_eq!(frame.take_waiting.load(Ordering::Acquire), 0);
    }

    /// A closed take queue is not the bound: no copy worker holds the
    /// receiver (a missing service URI, or an inbox already taken), so no
    /// queue depth was measured. The job is dropped with its own log line
    /// instead of borrowing `region.take-jobs` and an invented observed
    /// value; the adjust's full update still reached the viewers. Both
    /// dropped calls are made: a TakeCopy and a Take, whose kill block runs
    /// after the queue — the path the refusal-before-any-kill guarantee
    /// names is the one that carries a kill.
    #[test]
    fn a_closed_take_queue_drops_the_job_without_borrowing_the_cap_id() {
        let _limits = crate::parcels::limits_lock();
        let (frame, feeds, owner, _stranger, _watcher, inbox) = take_scene();
        for feed in &feeds {
            drain_feed(feed);
        }
        let root = take_local(&frame, 0x41);
        let mask_before = frame.objects.view(root).unwrap().part.next_owner_mask;
        let before = crate::parcels::limit_hits("region.take-jobs", "refuse");
        drop(inbox);
        frame
            .derez_take(owner, true, Uuid::nil(), vec![root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(
            crate::parcels::limit_hits("region.take-jobs", "refuse"),
            before
        );
        assert!(frame.objects.describe(root).is_some());
        assert_eq!(
            frame.objects.view(root).unwrap().part.next_owner_mask,
            mask_before
        );
        // The adjust ran before the refusal, as it does on every candidate
        // (Scene.Inventory.cs 2924): the root's full update is queued. The
        // kill helper drains the same queues, so it reads after this one.
        assert_eq!(full_flags(&feeds[0], owner).len(), 1);
        assert_eq!(take_kills(&feeds[0], root), (0, 0));
        // The Take path again: with no receiver to admit the job, the Take
        // drops too — the root stays in the world, no viewer is told to kill
        // it, and the closed queue still borrows no bound id.
        frame
            .derez_take(owner, false, Uuid::nil(), vec![root])
            .unwrap();
        let _ = frames(&frame);
        assert_eq!(
            crate::parcels::limit_hits("region.take-jobs", "refuse"),
            before
        );
        assert!(frame.objects.describe(root).is_some());
        assert_eq!(
            frame.objects.view(root).unwrap().part.next_owner_mask,
            mask_before
        );
        for feed in &feeds {
            assert_eq!(take_kills(feed, root), (0, 0));
        }
    }

    /// `AdjustChildPrimPermissions` on the take path (`SceneObjectGroup.cs`
    /// 5478–5503, run from `Scene.Inventory.cs` 2924): the root always
    /// schedules its full update, and a child schedules only when one of the
    /// four masks `ClonePermissions` (`SceneObjectPart.cs` 4883–4900) writes
    /// changes. The fixture pair's child already holds the cloned masks, so
    /// only the root's update reaches the viewers; a child the clone changes
    /// gets one of its own beside the root's. The oracle's `adjust-*` cases
    /// pin the same arm against the pinned C#.
    #[test]
    fn the_adjust_schedules_the_root_and_only_a_child_whose_masks_change() {
        use crate::ObjectGroup;
        use crate::xml::blank_part;
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

        // The fixture pair: the child's masks already equal the clone's.
        let (frame, feeds, owner, _stranger, _watcher, mut inbox) = take_scene();
        for feed in &feeds {
            drain_feed(feed);
        }
        let link_root = take_local(&frame, 0x21);
        frame
            .derez_take(owner, true, Uuid::nil(), vec![link_root])
            .unwrap();
        let _ = frames(&frame);
        for feed in &feeds {
            assert_eq!(full_parts(feed), vec![link_root], "only the root schedules");
        }
        let job = inbox.try_recv().expect("the admitted copy rides out");
        assert_eq!(job.groups.len(), 1);
        assert_eq!(job.groups[0].parts.len(), 2);
        assert_eq!(job.groups[0].parts[0].uuid, Uuid::from_u128(0x21));
        assert_eq!(job.groups[0].parts[1].uuid, Uuid::from_u128(0x22));
        assert!(inbox.try_recv().is_err());
        for feed in &feeds {
            drain_feed(feed);
        }

        // A pair whose child the clone changes: its masks start clear and its
        // base lacks Transfer, so the clone writes new masks and the child
        // schedules beside the root.
        let owner2 = Uuid::from_u128(1);
        let watcher2 = Uuid::from_u128(2);
        let mut root = blank_part();
        root.uuid = Uuid::from_u128(0x61);
        root.owner_id = owner2;
        root.last_owner_id = owner2;
        root.name = "Pair Root".into();
        root.owner_mask = PERM_ALL_AND_EXPORT;
        root.base_mask = PERM_ALL_AND_EXPORT;
        root.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        root.shape.pcode = 9;
        let mut child = blank_part();
        child.uuid = Uuid::from_u128(0x62);
        child.owner_id = owner2;
        child.last_owner_id = owner2;
        child.name = "Pair Child".into();
        child.link_num = 2;
        child.base_mask = PERM_ALL_AND_EXPORT & !PERM_TRANSFER;
        child.shape.pcode = 9;
        let frame2 = TerrainFrame::with_objects(
            None,
            Arc::new(vec![ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
        )
        .unwrap();
        let feeds2 = [attach(&frame2, owner2).1, attach(&frame2, watcher2).1];
        for agent in [owner2, watcher2] {
            login(&frame2, agent, pose_at([128.0, 128.0, 25.0]));
        }
        let mut inbox2 = frame2.take_inbox().unwrap();
        for feed in &feeds2 {
            drain_feed(feed);
        }
        let pair_root = take_local(&frame2, 0x61);
        let pair_child = take_local(&frame2, 0x62);
        frame2
            .derez_take(owner2, true, Uuid::nil(), vec![pair_root])
            .unwrap();
        let _ = frames(&frame2);
        for feed in &feeds2 {
            let parts = full_parts(feed);
            assert_eq!(
                parts.len(),
                2,
                "the root and the changed child each schedule"
            );
            assert!(parts.contains(&pair_root) && parts.contains(&pair_child));
        }
        let job = inbox2.try_recv().expect("the admitted copy rides out");
        assert_eq!(job.groups[0].parts.len(), 2);
        assert!(inbox2.try_recv().is_err());
    }

    /// The pending full update's wire CRC of one part.
    fn take_wire_crc(frame: &TerrainFrame, local_id: u32) -> u32 {
        frame
            .objects
            .view(local_id)
            .expect("part")
            .update
            .as_ref()
            .as_ref()
            .expect("update")
            .wire_crc()
    }

    /// The local ids of the full updates a feed delivers, in order.
    fn full_parts(feed: &crate::terse::ViewerFeed) -> Vec<u32> {
        use crate::terse::ViewerUpdate;
        let mut ids = Vec::new();
        feed.drain_pass(
            false,
            &mut ids,
            |_: &Vec<u32>, _| true,
            |ids, update| {
                if let ViewerUpdate::Full { part, .. } = update {
                    ids.push(part.local_id);
                }
            },
        );
        ids
    }

    fn armed_gate(position: [f32; 3], draw: f32, view: f32) -> ChildGate {
        ChildGate {
            armed: true,
            update_position: position,
            check_position: position,
            last_draw: draw,
            last_view: view,
            last_ms: 0,
            ..ChildGate::default()
        }
    }

    fn sample_at(now_ms: i64, position: [f32; 3], draw: f32, view: f32, god: bool) -> ChildSample {
        ChildSample {
            now_ms,
            child: false,
            position,
            draw,
            view,
            god,
        }
    }

    #[test]
    fn child_gate_follows_the_pin8_child_half() {
        let here = [128.0, 128.0, 25.0];
        let mut gate = ChildGate::default();
        let sample = sample_at(5_000, here, 255.0, 255.0, false);
        assert_eq!(due(&gate, &sample), ChildDue::None);
        gate = armed_gate(here, 255.0, 255.0);
        gate.busy = true;
        assert_eq!(due(&gate, &sample), ChildDue::None);
        gate.busy = false;
        let mut hidden = sample_at(5_000, here, 255.0, 0.0, false);
        assert_eq!(due(&gate, &hidden), ChildDue::None);
        hidden.view = 255.0;
        hidden.child = true;
        assert_eq!(due(&gate, &hidden), ChildDue::None);
        // Arrival stores now+10s. EnvironmentTickCountSubtract wraps that
        // future value, so a 16 m move still sends AgentPosition. A stamp
        // in the past holds until 2000 ms have passed.
        gate.last_ms = 12_000;
        gate.known_other = true;
        let early = sample_at(5_000, [128.0 + 16.0, 128.0, 25.0], 255.0, 255.0, false);
        assert_eq!(due(&gate, &early), ChildDue::Position);
        gate.known_other = false;
        assert_eq!(due(&gate, &early), ChildDue::None);
        gate.last_ms = 4_000;
        gate.known_other = true;
        let held = sample_at(5_999, [128.0 + 16.0, 128.0, 25.0], 255.0, 255.0, false);
        assert_eq!(due(&gate, &held), ChildDue::None);
        gate.known_other = false;
        // Equality does not trip either distance. A 16 m move is the position
        // arm only, and only once a neighbour is known.
        gate.last_ms = 0;
        let exact = sample_at(
            5_000,
            [128.0 + 32.0, 128.0, 25.0],
            255.0,
            255.0 + 32.0,
            false,
        );
        assert_eq!(due(&gate, &exact), ChildDue::None);
        let sixteen = sample_at(5_000, [128.0 + 16.0, 128.0, 25.0], 255.0, 255.0, false);
        assert_eq!(due(&gate, &sixteen), ChildDue::None);
        gate.known_other = true;
        assert_eq!(due(&gate, &sixteen), ChildDue::Position);
        gate.known_other = false;
        let enable = sample_at(5_000, [128.0 + 33.0, 128.0, 25.0], 255.0, 255.0, false);
        assert_eq!(due(&gate, &enable), ChildDue::Enable);
        let view = sample_at(5_000, here, 255.0, 255.0 + 32.1, false);
        assert_eq!(due(&gate, &view), ChildDue::Enable);
        gate.known_other = true;
        let draw = sample_at(5_000, here, 255.0 + 32.1, 255.0, false);
        assert_eq!(due(&gate, &draw), ChildDue::Position);
        let god = sample_at(5_000, here, 255.0, 255.0, true);
        assert_eq!(due(&gate, &god), ChildDue::Position);
        let lifted = sample_at(5_000, [128.0, 128.0, 25.0 + 11.0], 255.0, 255.0, false);
        assert_eq!(due(&gate, &lifted), ChildDue::Position);
        gate.known_other = false;
        assert_eq!(due(&gate, &draw), ChildDue::None);
        assert_eq!(due(&gate, &god), ChildDue::None);
        assert_eq!(due(&gate, &lifted), ChildDue::None);
    }

    fn wait_enable(rx: &mut tokio::sync::mpsc::Receiver<ChildNotice>, agent: Uuid) -> ChildNotice {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(notice) = rx.try_recv()
                && notice.agent == agent
                && notice.pass == ChildPass::Enable
            {
                return notice;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "SendInitialData did not arm an enable"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A login and a hop return each arm one enable, on the `SendInitialData`
    /// frame. `CompleteMovement` and the arrival sample do not arm one.
    #[test]
    fn send_initial_data_arms_one_enable_per_arrival() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        frame.watch_children(tx);
        let agent = Uuid::from_u128(81);
        let (_, _, seeds) = attach(&frame, agent);
        seeds.store(true, Ordering::Release);
        login(&frame, agent, pose_at([16.0, 128.0, 30.0]));
        let _ = frame
            .arrive(agent, pose_at([16.0, 128.0, 30.0]), EAST)
            .unwrap()
            .blocking_wait()
            .unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            rx.try_recv().is_err(),
            "arrival armed before SendInitialData"
        );
        frame.handshake_reply(agent, 0x7).unwrap();
        let first = wait_enable(&mut rx, agent);
        assert!(!first.settle);
        std::thread::sleep(Duration::from_millis(300));
        assert!(rx.try_recv().is_err(), "a login armed a second enable");

        frame.set_child(agent, true).unwrap();
        let _ = complete(&frame, agent, standing_return([20.0, 128.0, 25.0]));
        let _ = frame
            .arrive(agent, pose_at([20.0, 128.0, 25.0]), EAST)
            .unwrap()
            .blocking_wait()
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            rx.try_recv().is_err(),
            "a hop return armed before SendInitialData"
        );
        frame.handshake_reply(agent, 0x7).unwrap();
        let second = wait_enable(&mut rx, agent);
        assert_eq!(second.pass, ChildPass::Enable);
        assert!(!second.settle);
        std::thread::sleep(Duration::from_millis(300));
        assert!(rx.try_recv().is_err(), "a hop return armed twice");
    }

    #[test]
    fn arrival_offers_enable_without_blocking_when_the_channel_is_full() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        tx.try_send(ChildNotice {
            agent: Uuid::nil(),
            pass: ChildPass::Enable,
            position: [0.0, 0.0, 0.0],
            velocity: [0.0, 0.0, 0.0],
            camera: [0.0, 0.0, 0.0],
            draw_distance: 0.0,
            height: 1.9,
            god: false,
            settle: false,
            epoch: 0,
        })
        .unwrap();
        frame.watch_children(tx);
        let agent = Uuid::from_u128(79);
        let (_, _, seeds) = attach(&frame, agent);
        seeds.store(true, Ordering::Release);
        let started = std::time::Instant::now();
        let stored = frame
            .arrive(agent, pose_at([20.0, 30.0, 40.0]), EAST)
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(stored.position, [20.0, 30.0, 40.0]);
        frame.handshake_reply(agent, 0x7).unwrap();
        // SendInitialData is several frames after the reply. Leave the filler
        // in the queue until that offer is refused, or the retry succeeds
        // into the slot the filler occupied and nothing is reported.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !ferroan_diag::metrics().contains("region.child-notices") {
            assert!(
                std::time::Instant::now() < deadline,
                "a full child-notice queue was not reported"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let filler = rx.try_recv().unwrap();
        assert!(filler.agent.is_nil());
        let notice = loop {
            if let Ok(notice) = rx.try_recv()
                && notice.agent == agent
            {
                break notice;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "arrival enable was not retried"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(notice.pass, ChildPass::Enable);
        assert!(!notice.settle);
        // The scene keeps stepping while the channel is full, so this notice
        // carries the pose at the retry. The arrival answer above is the login
        // position. Nothing walks, so the horizontal position stays.
        assert_eq!(notice.position[0], 20.0);
        assert_eq!(notice.position[1], 30.0);
        assert!(notice.position[2].is_finite());
    }

    fn full_flags(feed: &ViewerFeed, agent: Uuid) -> Vec<u32> {
        use crate::terse::ViewerUpdate;
        let mut flags = Vec::new();
        feed.drain_pass(
            false,
            &mut flags,
            |_: &Vec<u32>, _| true,
            |flags, update| {
                if let ViewerUpdate::Full { update, .. } = update
                    && let Ok(stored) = update.as_ref()
                {
                    flags.push(stored.block_for(agent).update_flags);
                }
            },
        );
        flags
    }

    fn wait_until(frame: &TerrainFrame, ready: impl Fn(&TerrainFrame) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !ready(frame) {
            assert!(
                std::time::Instant::now() < deadline,
                "the frame did not apply the post"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Rez, select and rename at the frame: the denied parcel, the foreign
    /// select, the follow-up pass, the scale clamp and the cache clock.
    #[test]
    fn a_rez_follows_permissions_scale_and_the_later_full_update() {
        use crate::objects::MAX_REGION_OBJECTS;
        use crate::rez::CREATE_SELECTED;
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(70);
        let stranger = Uuid::from_u128(71);
        // Estate flags without CreateObjects. The owner can still rez.
        let parcels = crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29),
        );
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(7);
        root.owner_id = owner;
        root.name = "Stored".into();
        root.base_mask = PERM_ALL_AND_EXPORT;
        root.owner_mask = PERM_ALL_AND_EXPORT;
        root.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        root.group_position = [6.0, 2.0, 30.0];
        root.shape.pcode = 9;
        root.shape.scale = [1.0, 1.0, 1.0];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        let (_stranger_id, stranger_feed, _) = attach(&frame, stranger);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        login(&frame, stranger, pose_at([120.0, 128.0, 25.0]));
        let stored_id = frame.stored_groups()[0].parts[0].local_id;
        let now = crate::viewer_cache::utc_ticks();
        assert!(frame.objects.viewer_cachable(stored_id, now));
        // Login already queued the admitted part. Drain it before the rez.
        let _ = full_flags(&owner_feed, owner);
        let _ = full_flags(&stranger_feed, stranger);
        // The stored clock is still zero. Selection has to reach the cachable test.
        frame.object_select(owner, vec![stored_id]).unwrap();
        wait_until(&frame, |frame| {
            frame.objects.group_selected_for_test(stored_id)
        });
        assert!(
            !frame
                .objects
                .viewer_cachable(stored_id, crate::viewer_cache::utc_ticks())
        );
        frame.object_deselect(vec![stored_id]).unwrap();
        wait_until(&frame, |frame| {
            !frame.objects.group_selected_for_test(stored_id)
        });
        assert!(
            frame
                .objects
                .viewer_cachable(stored_id, crate::viewer_cache::utc_ticks())
        );

        frame.objects.set_object_cap(0);
        let before = crate::parcels::limit_hits("region.objects", "refuse");
        frame
            .object_add(owner, rez::tests_request(300.0, CREATE_SELECTED))
            .unwrap();
        wait_frames(&frame, 2);
        assert!(frame.objects.runtime_ids().is_empty());
        assert!(crate::parcels::limit_hits("region.objects", "refuse") > before);
        assert_eq!(alert_texts(&owner_feed), [rez::DENIED_REZ.to_owned()]);
        frame.objects.set_object_cap(MAX_REGION_OBJECTS);

        frame
            .object_add(stranger, rez::tests_request(0.5, CREATE_SELECTED))
            .unwrap();
        wait_frames(&frame, 2);
        assert!(frame.objects.runtime_ids().is_empty());
        assert_eq!(alert_texts(&stranger_feed), [rez::DENIED_REZ.to_owned()]);

        frame.hold_rez_follow_ups(true).unwrap();
        frame
            .object_add(owner, rez::tests_request(300.0, CREATE_SELECTED))
            .unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let scale = frame.objects.view(local_id).unwrap().part.shape.scale;
        assert_eq!(scale, [256.0, 256.0, 256.0]);
        assert!(frame.objects.group_selected_for_test(local_id));
        assert!(
            !frame
                .objects
                .viewer_cachable(local_id, crate::viewer_cache::utc_ticks())
        );

        let owner_first = full_flags(&owner_feed, owner);
        let stranger_first = full_flags(&stranger_feed, stranger);
        assert_eq!(owner_first.len(), 1);
        assert_ne!(owner_first[0] & CREATE_SELECTED, 0);
        assert_eq!(stranger_first.len(), 1);
        assert_eq!(stranger_first[0] & CREATE_SELECTED, 0);
        frame.schedule_rez_follow_ups().unwrap();
        let owner_second = full_flags(&owner_feed, owner);
        let stranger_second = full_flags(&stranger_feed, stranger);
        assert_eq!(owner_second.len(), 1);
        assert_eq!(owner_second[0] & CREATE_SELECTED, 0);
        assert_eq!(stranger_second.len(), 1);
        assert_eq!(stranger_second[0] & CREATE_SELECTED, 0);
        assert!(full_flags(&owner_feed, owner).is_empty());

        frame.hold_rez_follow_ups(true).unwrap();
        frame.object_add(owner, rez::tests_request(0.5, 0)).unwrap();
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 2);
        let plain = frame
            .objects
            .runtime_ids()
            .into_iter()
            .find(|id| *id != local_id)
            .unwrap();
        assert!(!frame.objects.group_selected_for_test(plain));
        // The rez itself starts the five-minute clock.
        assert!(
            !frame
                .objects
                .viewer_cachable(plain, crate::viewer_cache::utc_ticks())
        );
        // Drain the plain prim's first pass so the select update is the next full block.
        let _ = full_flags(&owner_feed, owner);
        let _ = full_flags(&stranger_feed, stranger);
        frame.schedule_rez_follow_ups().unwrap();
        let _ = full_flags(&owner_feed, owner);
        let _ = full_flags(&stranger_feed, stranger);

        frame.object_select(stranger, vec![plain]).unwrap();
        wait_frames(&frame, 2);
        assert!(!frame.objects.group_selected_for_test(plain));
        let foreign = full_flags(&stranger_feed, stranger);
        assert_eq!(foreign.len(), 1);
        let properties = stranger_feed.drain_properties(1_000);
        assert_eq!(properties.objects.len(), 1);

        frame.object_select(owner, vec![plain]).unwrap();
        wait_until(&frame, |frame| frame.objects.group_selected_for_test(plain));

        frame
            .object_name(stranger, vec![(local_id, "Nope".into())])
            .unwrap();
        frame
            .object_name(stranger, vec![(stored_id, "Nope".into())])
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(frame.objects.view(local_id).unwrap().part.name, "Object");
        assert_eq!(frame.objects.parts_of(stored_id).unwrap().0.name, "Stored");

        let ticks_before = frame.objects.changed_ticks_for_test(local_id);
        frame
            .object_name(owner, vec![(local_id, "Box".into())])
            .unwrap();
        frame
            .object_name(owner, vec![(stored_id, "Renamed".into())])
            .unwrap();
        let long = "d".repeat(200);
        frame
            .object_description(owner, vec![(local_id, long)])
            .unwrap();
        wait_frames(&frame, 2);
        let renamed = frame.objects.view(local_id).unwrap();
        assert_eq!(renamed.part.name, "Box");
        assert!(frame.objects.changed_ticks_for_test(local_id) > ticks_before);
        assert_eq!(renamed.part.description.len(), 127);
        assert_eq!(frame.objects.parts_of(stored_id).unwrap().0.name, "Renamed");
        assert!(
            !frame
                .objects
                .viewer_cachable(stored_id, crate::viewer_cache::utc_ticks())
        );
    }

    /// A viewer that has not taken the first block gets one merged follow-up.
    /// Scheduling again on that drain would leave a second block.
    #[test]
    fn a_slow_viewer_merges_the_rez_follow_up() {
        use crate::rez::CREATE_SELECTED;

        let owner = Uuid::from_u128(74);
        let stranger = Uuid::from_u128(75);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        let (_stranger_id, stranger_feed, _) = attach(&frame, stranger);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        login(&frame, stranger, pose_at([120.0, 128.0, 25.0]));
        frame
            .object_add(owner, rez::tests_request(0.5, CREATE_SELECTED))
            .unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        frame.schedule_rez_follow_ups().unwrap();
        let owner_blocks = full_flags(&owner_feed, owner);
        let stranger_blocks = full_flags(&stranger_feed, stranger);
        assert_eq!(owner_blocks.len(), 1);
        assert_ne!(owner_blocks[0] & CREATE_SELECTED, 0);
        assert_eq!(stranger_blocks.len(), 1);
        assert_eq!(stranger_blocks[0] & CREATE_SELECTED, 0);
        assert!(full_flags(&owner_feed, owner).is_empty());
        assert!(full_flags(&stranger_feed, stranger).is_empty());
    }

    /// The tick offers the follow-up. This test does not hold the schedule
    /// and does not call the forcing request.
    #[test]
    fn a_rez_follow_up_arrives_two_frames_after_the_first_block() {
        use crate::rez::CREATE_SELECTED;

        let owner = Uuid::from_u128(76);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        frame
            .object_add(owner, rez::tests_request(0.5, CREATE_SELECTED))
            .unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let first = full_flags(&owner_feed, owner);
        assert_eq!(first.len(), 1, "the first encode is one block");
        assert_ne!(first[0] & CREATE_SELECTED, 0);
        wait_frames(&frame, 2);
        let second = full_flags(&owner_feed, owner);
        assert_eq!(second.len(), 1, "the next frames send the follow-up");
        assert_eq!(second[0] & CREATE_SELECTED, 0);
    }

    /// A stored water height of 30 m replaces the 20 m default when the ray crosses it.
    #[test]
    fn a_stored_water_height_places_the_prim() {
        let owner = Uuid::from_u128(77);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        frame
            .set_water_height(30.0)
            .unwrap()
            .blocking_wait()
            .unwrap();
        let mut request = rez::tests_request(0.5, 0);
        request.ray_start = [128.0, 130.0, 40.0];
        request.ray_end = [128.0, 130.0, 10.0];
        frame.object_add(owner, request).unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let position = frame.objects.view(local_id).unwrap().part.group_position;
        assert_eq!(position, [128.0, 130.0, 30.0]);
    }

    /// Q73: the whole `RezObject` path at the frame — the queue slot the
    /// packet's post fills, the item and asset the worker read handed to
    /// [`TerrainFrame::rez_from_inventory`], the plan the rez oracle records,
    /// the scene's add and the viewer's first block. A copyable item stays
    /// and the answer is false; a no-copy item is consumed and the answer is
    /// true; a coalesced asset lands both of its groups, each keeping its own
    /// name.
    #[test]
    fn an_inventory_rez_travels_from_the_queue_to_the_viewer() {
        use crate::inventory_rez::{RezAsset, RezFromInventory, RezItem, RezObjectRequest};
        use crate::rez::CREATE_SELECTED;
        use crate::xml::{blank_part, to_coalesced_xml, to_original_xml};
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_COPY, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(78);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));

        let item_id = Uuid::from_u128(0x51);
        let asset_id = Uuid::from_u128(0x52);
        let stored = |id: u128, name: &str| {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(id);
            part.name = name.into();
            part.owner_id = owner;
            part.owner_mask = PERM_ALL_AND_EXPORT;
            part.base_mask = PERM_ALL_AND_EXPORT;
            part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
            part.shape.pcode = 9;
            part.shape.scale = [0.5; 3];
            part
        };
        let group = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![stored(0x61, "Stored Name")],
        };
        let asset = to_original_xml(&group).into_bytes();
        let rez = |asset: RezAsset, current: u32| RezFromInventory {
            item: RezItem {
                id: item_id,
                asset_id,
                folder: Uuid::from_u128(0x53),
                // `RezObject` overwrites the owner with the rezzer (924).
                owner,
                name: "Inv Box".into(),
                description: "from the inventory".into(),
                current_permissions: current,
                base_permissions: PERM_ALL_AND_EXPORT,
                next_permissions: PERM_MOVE | PERM_TRANSFER,
                everyone_permissions: 0,
                group_permissions: 0,
                flags: 0,
                sale_type: 0,
                sale_price: 0,
            },
            asset,
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: true,
            group: Uuid::from_u128(0x99),
            propagate: true,
            bypass: false,
            region_name: "Fixture".into(),
        };

        // The packet's post fills one queue slot, its fields untouched.
        frame
            .rez_object(RezObjectRequest {
                agent: owner,
                item_id,
                group: Uuid::from_u128(0x99),
                ray_start: [128.0, 128.0, 40.0],
                ray_end: [128.0, 128.0, 25.0],
                ray_target: Uuid::from_u128(0xaa),
                ray_end_is_intersection: true,
                rez_selected: true,
            })
            .unwrap();
        let mut inbox = frame.inventory_rez_inbox().unwrap();
        let queued = inbox.try_recv().expect("the request is queued");
        assert_eq!(queued.item_id, item_id);
        assert_eq!(queued.group, Uuid::from_u128(0x99));
        assert_eq!(queued.ray_target, Uuid::from_u128(0xaa));
        assert!(queued.ray_end_is_intersection);

        // A copyable item rezzes and stays: the rename, the geometric ray
        // placement, the group a non-member packet loses and the link back to
        // the item all land on the runtime part, and the viewer's first block
        // carries the selection.
        let consumed = frame
            .rez_from_inventory(
                owner,
                rez(RezAsset::Data(asset.clone()), PERM_ALL_AND_EXPORT),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed, "a copyable item stays in the folder");
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let part = frame.objects.view(local_id).unwrap().part;
        assert_eq!(part.name, "Inv Box");
        assert_eq!(part.description, "from the inventory");
        assert_eq!(part.owner_id, owner);
        assert_eq!(part.group_position, [128.0, 128.0, 25.25]);
        assert!(part.group_id.is_nil(), "the frame zeroes a stranger group");
        assert_eq!(part.from_user_inventory_item_id, item_id);
        let first = full_flags(&owner_feed, owner);
        assert_eq!(first.len(), 1, "the viewer gets one full block");
        assert_ne!(first[0] & CREATE_SELECTED, 0, "the rez arrives selected");

        // A no-copy item is consumed: the answer tells the worker to delete
        // it, and the object still lands.
        let second_id = {
            let consumed = frame
                .rez_from_inventory(
                    owner,
                    rez(
                        RezAsset::Data(asset.clone()),
                        PERM_ALL_AND_EXPORT & !PERM_COPY,
                    ),
                )
                .unwrap()
                .blocking_wait()
                .unwrap();
            assert!(consumed, "the no-copy item is consumed");
            wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 2);
            frame
                .objects
                .runtime_ids()
                .into_iter()
                .find(|id| *id != local_id)
                .expect("the second prim")
        };

        // A coalesced asset lands both of its groups. The placement subtracts
        // half the bounding box, and the coalesced members keep their own
        // names: only a lone rez takes the item's.
        let pair = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![stored(0x62, "Box Two")],
        };
        let coalesced = to_coalesced_xml(&[group, pair]).expect("two groups coalesce");
        let consumed = frame
            .rez_from_inventory(
                owner,
                rez(RezAsset::Data(coalesced.into_bytes()), PERM_ALL_AND_EXPORT),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed);
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 4);
        let coalesced_parts: Vec<_> = frame
            .objects
            .runtime_ids()
            .into_iter()
            .filter(|id| *id != local_id && *id != second_id)
            .map(|id| {
                let part = frame.objects.view(id).unwrap().part;
                (part.name.clone(), part.group_position)
            })
            .collect();
        // The coalesced offsets measure from the bounding box's lower corner
        // and the placement subtracts half the box, so both members land on
        // the ray's point like a lone rez does.
        assert_eq!(
            coalesced_parts,
            vec![
                ("Stored Name".to_owned(), [128.0, 128.0, 25.25]),
                ("Box Two".to_owned(), [128.0, 128.0, 25.25]),
            ]
        );
    }

    /// Q73: the refusal paths answer false and rezz nothing. The asset the
    /// service lacks sends the pin's agent alert; a zero asset id is silent,
    /// as `assetID.IsZero()` (950) answers before the fetch; the object cap
    /// refuses through `region.objects` with no alert, the module-level
    /// refusal being the silent one whose no-copy bulk update has no Ferroan
    /// path yet and is logged; and a linked group the runtime scene cannot
    /// hold yet is refused before anything lands.
    #[test]
    fn an_inventory_rez_refusal_rezzes_nothing_and_answers_false() {
        use crate::inventory_rez::{RezAsset, RezFromInventory, RezItem};
        use crate::objects::MAX_REGION_OBJECTS;
        use crate::xml::{blank_part, to_original_xml};
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_COPY, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(79);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));

        let asset_id = Uuid::from_u128(0x52);
        let mut simple = blank_part();
        simple.uuid = Uuid::from_u128(0x64);
        simple.name = "Simple".into();
        simple.owner_id = owner;
        simple.shape.pcode = 9;
        simple.shape.scale = [0.5; 3];
        let simple_asset = to_original_xml(&ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![simple],
        })
        .into_bytes();
        let mut root = blank_part();
        root.uuid = Uuid::from_u128(0x61);
        root.name = "Root".into();
        root.owner_id = owner;
        root.shape.pcode = 9;
        root.shape.scale = [0.5; 3];
        root.link_num = 1;
        let mut child = blank_part();
        child.uuid = Uuid::from_u128(0x63);
        child.name = "Child".into();
        child.owner_id = owner;
        child.shape.pcode = 9;
        child.shape.scale = [0.25; 3];
        child.link_num = 2;
        child.offset = [0.0, 0.0, 1.0];
        let linked = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        };
        let linked_asset = to_original_xml(&linked).into_bytes();
        let rez = |item: RezItem, asset: RezAsset| RezFromInventory {
            item,
            asset,
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
            group: Uuid::nil(),
            propagate: true,
            bypass: false,
            region_name: "Fixture".into(),
        };
        let item = |asset_id: Uuid, current: u32| RezItem {
            id: Uuid::from_u128(0x51),
            asset_id,
            folder: Uuid::from_u128(0x53),
            owner,
            name: "Inv Box".into(),
            description: String::new(),
            current_permissions: current,
            base_permissions: PERM_ALL_AND_EXPORT,
            next_permissions: PERM_MOVE | PERM_TRANSFER,
            everyone_permissions: 0,
            group_permissions: 0,
            flags: 0,
            sale_type: 0,
            sale_price: 0,
        };
        let agent_alerts = || {
            owner_feed
                .take_avatar_packets(usize::MAX)
                .into_iter()
                .filter_map(|packet| match packet {
                    AvatarPacket::AgentAlert(text) => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        // The asset the service lacks: the pin's agent alert, verbatim.
        let consumed = frame
            .rez_from_inventory(
                owner,
                rez(item(asset_id, PERM_ALL_AND_EXPORT), RezAsset::Missing),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed);
        assert_eq!(
            agent_alerts(),
            [format!(
                "Unable to rez: could not find asset {asset_id} for item Inv Box"
            )]
        );

        // A zero asset id is silent, before the fetch.
        let consumed = frame
            .rez_from_inventory(
                owner,
                rez(item(Uuid::nil(), PERM_ALL_AND_EXPORT), RezAsset::Missing),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed);
        assert!(agent_alerts().is_empty(), "a zero asset says nothing");

        // The object cap: the module-level refusal is silent, the bound is
        // reported, and the no-copy item's bulk update is only logged.
        frame.objects.set_object_cap(0);
        let _limits = crate::parcels::limits_lock();
        let before = crate::parcels::limit_hits("region.objects", "refuse");
        let consumed = frame
            .rez_from_inventory(
                owner,
                rez(
                    item(asset_id, PERM_ALL_AND_EXPORT & !PERM_COPY),
                    RezAsset::Data(simple_asset.clone()),
                ),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        let after = crate::parcels::limit_hits("region.objects", "refuse");
        drop(_limits);
        assert!(!consumed);
        assert!(after > before, "the cap refusal is reported");
        frame.objects.set_object_cap(MAX_REGION_OBJECTS);

        // A linked group: the runtime scene holds no linkset after startup
        // yet, so nothing is rezzed and the item stays.
        let consumed = frame
            .rez_from_inventory(
                owner,
                rez(
                    item(asset_id, PERM_ALL_AND_EXPORT),
                    RezAsset::Data(linked_asset),
                ),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed, "the scene cannot add a linkset yet");
        wait_frames(&frame, 2);
        assert!(frame.objects.runtime_ids().is_empty());
        assert!(agent_alerts().is_empty(), "a refusal sends no alert");
    }

    /// Q73: the rez queue is the Ferroan bound (`region.inventory-rez-jobs`):
    /// sixteen requests ride, the seventeenth refuses at the queue and
    /// reports the bound before the item is read, and the sixteen that rode
    /// are exactly the first sixteen in order. A closed queue — the worker's
    /// receiver gone — is not this bound: the request drops with its own log
    /// line and no report. C# has no queue at all; the packet handler runs
    /// the rez to completion on its own thread.
    #[test]
    fn the_inventory_rez_queue_binds_at_sixteen_and_reports_the_bound() {
        use crate::inventory_rez::RezObjectRequest;
        // The bound the docs carry: `docs/LIMITS.md` documents sixteen jobs
        // for `region.inventory-rez-jobs`, and both crate READMEs point at
        // that row. The fills below run from the literal so a constant that
        // drifts off the documented sixteen fails here and in the queue.
        assert_eq!(INVENTORY_REZ_JOBS, 16, "docs/LIMITS.md documents sixteen");
        let _limits = crate::parcels::limits_lock();
        let frame = TerrainFrame::with_object_settings(
            None,
            None,
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let request = |item: u128| RezObjectRequest {
            agent: Uuid::from_u128(1),
            item_id: Uuid::from_u128(item),
            group: Uuid::nil(),
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
        };
        let before = crate::parcels::limit_hits("region.inventory-rez-jobs", "refuse");
        for item in 1..=16u128 {
            frame.rez_object(request(item)).unwrap();
        }
        // The seventeenth refuses at the queue and reports the bound.
        frame.rez_object(request(17)).unwrap();
        assert_eq!(
            crate::parcels::limit_hits("region.inventory-rez-jobs", "refuse"),
            before + 1,
            "the refusal reports the bound"
        );
        // The sixteen that rode are the first sixteen, in order; the
        // seventeenth is not among them.
        let mut inbox = frame.inventory_rez_inbox().unwrap();
        for item in 1..=16u128 {
            let queued = inbox.try_recv().expect("the request is queued");
            assert_eq!(queued.item_id, Uuid::from_u128(item));
        }
        assert!(matches!(
            inbox.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
        // The closed queue: the worker's receiver gone, the request drops
        // with its own log line and is not this bound.
        drop(inbox);
        let hits = crate::parcels::limit_hits("region.inventory-rez-jobs", "refuse");
        frame.rez_object(request(99)).unwrap();
        assert_eq!(
            crate::parcels::limit_hits("region.inventory-rez-jobs", "refuse"),
            hits,
            "a closed queue is not this bound"
        );
    }

    /// Wait for the frame to do something on its own thread, then read it.
    /// `GiveDone` and `GiveAlert` carry no reply, so a test that posted one
    /// has to wait for the frame pass that runs it.
    fn wait_for_give<T>(what: &str, mut read: impl FnMut() -> Option<T>) -> T {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(value) = read() {
                return value;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no {what} arrived within five seconds"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Q625: the whole give path at the frame — the queue slot the circuit's
    /// post fills, the job the worker reads and answers, the copy's
    /// bulk-update element on the recipient's own event queue and the rewritten
    /// instant message on their feed. A refusal alerts the sender and queues no
    /// job; a short bucket and a folder bucket queue nothing and alert nobody;
    /// a recipient outside the region gets the copy stored and neither packet,
    /// as the pin does when it has no transfer module to hand the message to.
    #[test]
    fn an_inventory_offer_travels_from_the_queue_to_the_viewer() {
        use crate::inventory_transfer::{
            CopyInput, DEFAULT_PARENT_ESTATE_ID, GiveOutcome, GiveSource, OfferPacket, REFUSE_LINK,
            bulk_update_element, copy_item,
        };
        use ferroan_types::PERM_ALL_AND_EXPORT;

        let sender = Uuid::from_u128(0x625_0001);
        let recipient = Uuid::from_u128(0x625_0002);
        let absent = Uuid::from_u128(0x625_0003);
        let creator = Uuid::from_u128(0x625_0004);
        let item_id = Uuid::from_u128(0x625_0040);
        let asset_id = Uuid::from_u128(0x625_0041);
        let object_folder = Uuid::from_u128(0x625_0010);
        let copy_id = Uuid::from_u128(0x625_0077);
        let region = Uuid::from_u128(0x625_0060);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(sender)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_sender_id, sender_feed, _) = attach(&frame, sender);
        let (_recipient_id, recipient_feed, _) = attach(&frame, recipient);
        login(&frame, sender, pose_at([128.0, 128.0, 25.0]));
        login(&frame, recipient, pose_at([130.0, 128.0, 25.0]));
        frame
            .set_im_region(region)
            .unwrap()
            .blocking_wait()
            .unwrap();
        // A login queues its own packets; both feeds start empty.
        sender_feed.take_avatar_packets(64);
        recipient_feed.take_avatar_packets(64);
        let queued = Arc::new(std::sync::Mutex::new(Vec::<(Uuid, Vec<u8>)>::new()));
        let sink = Arc::clone(&queued);
        frame
            .set_give_sender(Arc::new(move |agent, bytes| {
                sink.lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push((agent, bytes.to_vec()));
            }))
            .unwrap()
            .blocking_wait()
            .unwrap();

        // A 17-byte bucket: the asset type byte and the item id (module
        // 163-164 reads it, 250-252 writes it back).
        let mut bucket = vec![0u8; 17];
        bucket[0] = 6; // AssetType.Object
        bucket[1..].copy_from_slice(item_id.as_bytes());
        let offer = |to: Uuid| OfferPacket {
            recipient: to,
            from_name: "Giver Resident".into(),
            message: "here you go".into(),
            position: [120.0, 130.0, 25.0],
            from_group: false,
            bucket: bucket.clone(),
        };

        frame.offer_item(sender, offer(recipient)).unwrap();
        let mut inbox = frame.give_inbox().unwrap();
        let job = inbox.try_recv().expect("the admitted offer is queued");
        assert_eq!(job.item_id, item_id, "the bucket names the item");
        assert_eq!(
            job.offer.sender, sender,
            "the circuit's authenticated agent"
        );
        assert_eq!(job.offer.recipient, recipient);
        assert_eq!(job.offer.from_name, "Giver Resident");
        assert_eq!(job.offer.message, "here you go");
        assert_eq!(job.offer.position, [120.0, 130.0, 25.0]);
        assert!(!job.offer.from_group);
        assert!(
            job.timestamp > 0,
            "the frame stamps the offer it admitted, not the packet's own"
        );
        let stamp = job.timestamp;

        // The worker's answer: a copy `copy_item` built from a source the
        // sender owns and may copy.
        let source = GiveSource {
            asset_id,
            name: "Given Item".into(),
            description: "a description".into(),
            asset_type: 6,
            inv_type: 6,
            current_permissions: PERM_ALL_AND_EXPORT,
            next_permissions: 0,
            everyone_permissions: 0,
            base_permissions: PERM_ALL_AND_EXPORT,
            group_permissions: 0,
            flags: 256,
            creator_id: creator.to_string(),
            creator_data: String::new(),
            owner: sender,
        };
        let copy = copy_item(
            &source,
            &CopyInput {
                recipient,
                sender,
                folder: object_folder,
                propagate: true,
                bypass: false,
                id: copy_id,
                creation_date: 1_700_000_456,
            },
        )
        .expect("an item the sender owns and may copy copies");
        frame
            .give_done(job, GiveOutcome::Given(copy.clone()))
            .unwrap();

        // 241: the element goes to the recipient's own queue, and 250-257 the
        // rewritten message to their feed, in that order.
        let elements = wait_for_give("the bulk-update element", || {
            queued
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .first()
                .cloned()
        });
        assert_eq!(elements.0, recipient, "the recipient's own queue");
        let element = String::from_utf8(elements.1.clone()).expect("the element is text");
        assert!(
            element.contains("<key>message</key><string>BulkUpdateInventory</string>"),
            "the element is a bulk update: {element}"
        );
        for (key, id) in [
            ("AgentID", recipient),
            ("ItemID", copy.id),
            ("AssetID", asset_id),
            ("OwnerID", recipient),
            ("FolderID", object_folder),
            ("CreatorID", creator),
        ] {
            assert!(
                element.contains(&format!("<key>{key}</key><uuid>{}</uuid>", id)),
                "the element names {key} {id}: {element}"
            );
        }
        assert!(
            element.contains("<key>Name</key><string>Given Item</string>"),
            "the element carries the copy's name: {element}"
        );
        // The transaction id is the frame's own draw (EventQueueGetHandlers.cs
        // 474), so the element is compared with it read back out.
        let at = element
            .find("<key>TransactionID</key><uuid>")
            .expect("the element carries a transaction id");
        let from = at + "<key>TransactionID</key><uuid>".len();
        let transaction = Uuid::parse_str(&element[from..from + 36]).expect("a transaction uuid");
        assert_eq!(
            element,
            bulk_update_element(recipient, transaction, &copy),
            "the frame queued exactly the element the module builds"
        );

        let messages = recipient_feed.take_avatar_packets(64);
        let offered = messages
            .iter()
            .find_map(|packet| match packet {
                AvatarPacket::InstantMessage(message) => Some(message.as_ref().clone()),
                _ => None,
            })
            .expect("the recipient's feed carries the rewritten message");
        assert_eq!(
            offered.agent_data.agent_id, sender,
            "the sender's own agent block"
        );
        assert!(
            offered.agent_data.session_id.is_nil(),
            "LLClientView.cs 1183"
        );
        assert_eq!(offered.message_block.to_agent_id, recipient);
        assert_eq!(offered.message_block.dialog, 4, "InventoryOffered");
        assert_eq!(
            offered.message_block.id, copy.id,
            "the module replaces it at 243"
        );
        assert_eq!(offered.message_block.timestamp, stamp);
        assert_eq!(offered.message_block.offline, 0, "256 and 262 write 0");
        assert_eq!(
            offered.message_block.parent_estate_id,
            DEFAULT_PARENT_ESTATE_ID
        );
        assert_eq!(
            offered.message_block.region_id, region,
            "the region installed it"
        );
        assert_eq!(
            offered.message_block.from_agent_name,
            b"Giver Resident\0".to_vec(),
            "the name is the packet's, NUL-terminated"
        );
        assert_eq!(
            offered.message_block.message,
            b"here you go\0".to_vec(),
            "the message is the packet's, NUL-terminated"
        );
        assert_eq!(
            offered.message_block.binary_bucket,
            [vec![6u8], copy.id.as_bytes().to_vec()].concat(),
            "250-252: the asset type back and the copy's id"
        );

        // 234: a refusal is an alert to the sender and no job.
        let mut link_bucket = bucket.clone();
        link_bucket[0] = 24; // AssetType.Link
        frame
            .offer_item(sender, offer_with(link_bucket, recipient))
            .unwrap();
        let alerts = wait_for_give("the link refusal", || {
            sender_feed
                .take_avatar_packets(64)
                .into_iter()
                .find_map(|packet| match packet {
                    AvatarPacket::AgentAlert(text) => Some(text),
                    _ => None,
                })
        });
        assert_eq!(alerts, REFUSE_LINK);
        assert!(
            matches!(
                inbox.try_recv(),
                Err(tokio::sync::mpsc::error::TryRecvError::Empty)
            ),
            "a link queues no job"
        );
        assert!(
            queued.lock().unwrap().len() == 1,
            "a refusal queues no element"
        );
        // 232-236: the scene's own refusal comes back through the queue, and
        // the sender is told the text the worker posted. The expected string
        // is written here, not read from `refuse_item_not_found`, so a change
        // there fails this.
        frame.offer_item(sender, offer(recipient)).unwrap();
        let job = inbox.try_recv().expect("the offer is queued");
        frame
            .give_done(
                job,
                GiveOutcome::Refused(format!("Item not found: {item_id}.")),
            )
            .unwrap();
        let alert = wait_for_give("the scene's refusal", || {
            sender_feed
                .take_avatar_packets(64)
                .into_iter()
                .find_map(|packet| match packet {
                    AvatarPacket::AgentAlert(text) => Some(text),
                    _ => None,
                })
        });
        assert_eq!(
            alert,
            format!("Item not found: {item_id}."),
            "the refusal text reaches the sender"
        );
        assert_eq!(
            queued.lock().unwrap().len(),
            1,
            "a refusal queues no element"
        );

        // 163-164: a short bucket returns without an alert and without a job.
        frame
            .offer_item(
                sender,
                OfferPacket {
                    recipient,
                    from_name: "Giver Resident".into(),
                    message: String::new(),
                    position: [0.0, 0.0, 0.0],
                    from_group: false,
                    bucket: vec![6u8; 16],
                },
            )
            .unwrap();
        // 178-215: a folder bucket is Q626's and sends nothing.
        let mut folder_bucket = bucket.clone();
        folder_bucket[0] = 8; // AssetType.Folder
        frame
            .offer_item(sender, offer_with(folder_bucket, recipient))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            matches!(
                inbox.try_recv(),
                Err(tokio::sync::mpsc::error::TryRecvError::Empty)
            ),
            "a short and a folder bucket queue no job"
        );
        assert!(
            sender_feed.take_avatar_packets(64).is_empty(),
            "and neither alerts"
        );

        // 240 and 254: a recipient the frame cannot see gets the copy stored
        // and neither packet.
        frame.offer_item(sender, offer(absent)).unwrap();
        let job = inbox.try_recv().expect("the offer is queued");
        frame
            .give_done(job, GiveOutcome::Given(copy.clone()))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            queued.lock().unwrap().len(),
            1,
            "an off-region recipient gets no element"
        );
        assert!(
            recipient_feed.take_avatar_packets(64).is_empty(),
            "and the recipient in the region hears nothing"
        );
    }

    /// Q625: the frame's own bound on admitted offers. C# has no queue — the
    /// module runs `Scene.GiveInventoryItem` to completion on the packet's own
    /// handler thread (161-271) — so this is Ferroan's, and `docs/LIMITS.md`
    /// carries it as `region.give-jobs`.
    #[test]
    fn the_give_queue_binds_at_sixteen_and_reports_the_bound() {
        use crate::inventory_transfer::OfferPacket;
        // The bound the docs carry: `docs/LIMITS.md` documents sixteen jobs for
        // `region.give-jobs`, and the scene README points at that row. The
        // fills below run from the literal so a constant that drifts off the
        // documented sixteen fails here and in the queue.
        assert_eq!(GIVE_JOBS, 16, "docs/LIMITS.md documents sixteen");
        let _limits = crate::parcels::limits_lock();
        let frame = TerrainFrame::with_object_settings(
            None,
            None,
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let sender = Uuid::from_u128(0x625_0001);
        let recipient = Uuid::from_u128(0x625_0002);
        let offer = |item: u128| {
            let mut bucket = vec![0u8; 17];
            bucket[0] = 6;
            bucket[1..].copy_from_slice(Uuid::from_u128(item).as_bytes());
            OfferPacket {
                recipient,
                from_name: "Giver Resident".into(),
                message: String::new(),
                position: [0.0, 0.0, 0.0],
                from_group: false,
                bucket,
            }
        };
        let before = crate::parcels::limit_hits("region.give-jobs", "refuse");
        for item in 1..=16u128 {
            frame.offer_item(sender, offer(item)).unwrap();
        }
        // The seventeenth refuses at the queue and reports the bound.
        frame.offer_item(sender, offer(17)).unwrap();
        assert_eq!(
            crate::parcels::limit_hits("region.give-jobs", "refuse"),
            before + 1,
            "the refusal reports the bound"
        );
        // The sixteen that rode are the first sixteen, in order; the
        // seventeenth is not among them.
        let mut inbox = frame.give_inbox().unwrap();
        for item in 1..=16u128 {
            let queued = inbox.try_recv().expect("the offer is queued");
            assert_eq!(queued.item_id, Uuid::from_u128(item));
        }
        assert!(matches!(
            inbox.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
        // The closed queue: the worker's receiver gone, the job drops with its
        // own log line and is not this bound.
        drop(inbox);
        let hits = crate::parcels::limit_hits("region.give-jobs", "refuse");
        frame.offer_item(sender, offer(99)).unwrap();
        assert_eq!(
            crate::parcels::limit_hits("region.give-jobs", "refuse"),
            hits,
            "a closed queue is not this bound"
        );
    }

    /// An offer with a bucket the test writes itself.
    fn offer_with(bucket: Vec<u8>, recipient: Uuid) -> crate::inventory_transfer::OfferPacket {
        crate::inventory_transfer::OfferPacket {
            recipient,
            from_name: "Giver Resident".into(),
            message: "here you go".into(),
            position: [120.0, 130.0, 25.0],
            from_group: false,
            bucket,
        }
    }

    /// Q73 review: both halves of the rez group's membership check
    /// (`HandlerRezObject`, `LLClientView.cs` 9200–9202): an agent rezzing
    /// with a group they hold keeps it on the rezzed part and its task items,
    /// as `SceneObjectGroup.SetGroup` (6597–6617) stamps them, and a group
    /// they do not hold zeroes both.
    #[test]
    fn the_rez_group_survives_for_a_member_and_zeroes_for_a_stranger() {
        use crate::inventory_rez::{RezAsset, RezFromInventory, RezItem};
        use crate::xml::{blank_part, to_original_xml};
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};
        let owner = Uuid::from_u128(0x71);
        let held = Uuid::from_u128(0x99);
        let stranger = Uuid::from_u128(0x9A);
        let stored_group = Uuid::from_u128(0x9B);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        // The login membership map carries the held group, the way
        // `IsGroupMember` answers it.
        let mut rights = DeleteRights::default();
        rights.groups.insert(held, 1);
        frame.set_delete_rights(owner, rights).unwrap();
        wait_frames(&frame, 2);

        let item_id = Uuid::from_u128(0x72);
        let asset_id = Uuid::from_u128(0x73);
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(0x74);
        part.name = "Stored".into();
        part.owner_id = owner;
        part.owner_mask = PERM_ALL_AND_EXPORT;
        part.base_mask = PERM_ALL_AND_EXPORT;
        part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        part.shape.pcode = 9;
        part.shape.scale = [0.5; 3];
        // A task item whose stored group differs from both rezzed groups:
        // `set_group` stamps it last, so either branch moves it.
        let mut item = crate::xml::blank_item(0);
        item.item_id = Uuid::from_u128(0x75);
        item.name = "task".into();
        item.group_id = stored_group;
        part.items.push(item);
        let group = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        let asset = to_original_xml(&group).into_bytes();
        let rez = |with: Uuid| RezFromInventory {
            item: RezItem {
                id: item_id,
                asset_id,
                folder: Uuid::from_u128(0x76),
                // `RezObject` overwrites the owner with the rezzer (924).
                owner,
                name: "Inv Box".into(),
                description: "from the inventory".into(),
                current_permissions: PERM_ALL_AND_EXPORT,
                base_permissions: PERM_ALL_AND_EXPORT,
                next_permissions: PERM_MOVE | PERM_TRANSFER,
                everyone_permissions: 0,
                group_permissions: 0,
                flags: 0,
                sale_type: 0,
                sale_price: 0,
            },
            asset: RezAsset::Data(asset.clone()),
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
            group: with,
            propagate: true,
            bypass: false,
            region_name: "Fixture".into(),
        };

        // The member's group survives on the part and its task items.
        let consumed = frame
            .rez_from_inventory(owner, rez(held))
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed, "a copyable item stays in the folder");
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let first = frame.objects.runtime_ids()[0];
        let part = frame.objects.view(first).unwrap().part;
        assert_eq!(part.group_id, held, "the member's group survives the rez");
        assert_eq!(part.items.len(), 1, "the task item rode along");
        assert_eq!(part.items[0].group_id, held, "SetGroup stamps the items");

        // The stranger's group zeroes on the part and its task items.
        let consumed = frame
            .rez_from_inventory(owner, rez(stranger))
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed, "the copyable item stays for the second rez too");
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 2);
        let second = frame
            .objects
            .runtime_ids()
            .into_iter()
            .find(|id| *id != first)
            .expect("the second prim");
        let part = frame.objects.view(second).unwrap().part;
        assert!(part.group_id.is_nil(), "a stranger's group zeroes");
        assert_eq!(part.items.len(), 1);
        assert!(
            part.items[0].group_id.is_nil(),
            "the items zero with the part"
        );
    }

    /// Q73 self-review: the corners of the rezzed root's queue flags word.
    /// `ScheduleGroupForUpdate` (`SceneObjectGroup.cs` 4096–4115) strips the
    /// Animations bit unless the root's shape carries the mesh-flags entry, so
    /// an animated root without the entry keeps the plain word. The
    /// material-override bit is Ferroan's gate for a non-empty override list
    /// without a probe: a part with a reflection probe keeps the probe, not
    /// the override bit.
    #[test]
    fn the_rezzed_flag_corners_follow_the_pin() {
        use crate::entity_queue::{FULL_UPDATE, FULL_UPDATE_WITH_ANIM, MATERIAL_OVR};
        use crate::payloads::{MaterialOverride, ObjectAnimation, RenderMaterials};
        use crate::stored_scene::rezzed_update_flags;
        use crate::xml::blank_part;

        // One mesh-flags entry: a count byte, then kind, a zero, the u32
        // length and the payload — the form `push_entry` writes.
        let mesh_flags = vec![1u8, 0x70, 0x00, 0x04, 0, 0, 0, 0x01, 0, 0, 0];
        // The same entry plus a full nine-byte probe entry.
        let mut probed = mesh_flags.clone();
        probed[0] = 2;
        probed.extend_from_slice(&[0x90, 0x00, 0x09, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let animated = || {
            let mut part = blank_part();
            part.animations = Some(vec![ObjectAnimation {
                id: Uuid::from_u128(0x81),
                name: "walk".into(),
                sequence: 1,
            }]);
            part
        };
        let overrides = || RenderMaterials {
            overrides: Some(vec![MaterialOverride {
                te_index: 0,
                data: "material".into(),
            }]),
        };

        // The animated root with the entry and the overrides: both bits.
        let mut rich = animated();
        rich.shape.extra_params = mesh_flags;
        rich.shape.materials = Some(overrides());
        assert_eq!(
            rezzed_update_flags(&rich),
            FULL_UPDATE_WITH_ANIM | MATERIAL_OVR
        );
        // The animations without the entry: the pin strips the bit, and the
        // overrides still carry their own.
        let mut no_entry = animated();
        no_entry.shape.materials = Some(overrides());
        assert_eq!(
            rezzed_update_flags(&no_entry),
            FULL_UPDATE | MATERIAL_OVR,
            "the animation bit needs the mesh-flags entry"
        );
        // The probe suppresses the override bit; the animation bit stays.
        let mut with_probe = animated();
        with_probe.shape.extra_params = probed;
        with_probe.shape.materials = Some(overrides());
        assert_eq!(
            rezzed_update_flags(&with_probe),
            FULL_UPDATE_WITH_ANIM,
            "a probe keeps the probe, not the override bit"
        );
        // A plain box: neither bit.
        assert_eq!(rezzed_update_flags(&blank_part()), FULL_UPDATE);
    }

    /// Q73 self-review: the flags word a rez leaves on the part. C# rezzes
    /// with `ScheduleGroupForUpdate(PrimUpdateFlags.FullUpdatewithAnimMatOvr)`
    /// (`InventoryAccessModule.cs` 1117); Ferroan computes the same word when
    /// it admits the part, from the asset the service fetched — so the
    /// animation, extra-params and material fields must survive the XML round
    /// trip into the stored part. A plain box carries neither bit.
    #[test]
    fn a_rezzed_root_carries_the_anim_and_material_override_flags() {
        use crate::entity_queue::{FULL_UPDATE, FULL_UPDATE_WITH_ANIM, MATERIAL_OVR};
        use crate::inventory_rez::{RezAsset, RezFromInventory, RezItem};
        use crate::payloads::{MaterialOverride, ObjectAnimation, RenderMaterials};
        use crate::xml::{blank_part, to_original_xml};
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(78);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));

        let stored = |id: u128, name: &str| {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(id);
            part.name = name.into();
            part.owner_id = owner;
            part.owner_mask = PERM_ALL_AND_EXPORT;
            part.base_mask = PERM_ALL_AND_EXPORT;
            part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
            part.shape.pcode = 9;
            part.shape.scale = [0.5; 3];
            part
        };
        let mut rich = stored(0x61, "Rich");
        rich.animations = Some(vec![ObjectAnimation {
            id: Uuid::from_u128(0x81),
            name: "walk".into(),
            sequence: 1,
        }]);
        rich.shape.extra_params = vec![1u8, 0x70, 0x00, 0x04, 0, 0, 0, 0x01, 0, 0, 0];
        rich.shape.materials = Some(RenderMaterials {
            overrides: Some(vec![MaterialOverride {
                te_index: 0,
                data: "material".into(),
            }]),
        });
        let plain = stored(0x62, "Plain");

        let group = |part: crate::ObjectPart| ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        // A lone rez renames the root to the item's, so the parts are found
        // by their item names.
        let rez = |name: &str, asset: Vec<u8>| RezFromInventory {
            item: RezItem {
                id: Uuid::from_u128(0x51),
                asset_id: Uuid::from_u128(0x52),
                folder: Uuid::from_u128(0x53),
                owner,
                name: name.into(),
                description: String::new(),
                current_permissions: PERM_ALL_AND_EXPORT,
                base_permissions: PERM_ALL_AND_EXPORT,
                next_permissions: PERM_MOVE | PERM_TRANSFER,
                everyone_permissions: 0,
                group_permissions: 0,
                flags: 0,
                sale_type: 0,
                sale_price: 0,
            },
            asset: RezAsset::Data(asset),
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
            group: Uuid::nil(),
            propagate: true,
            bypass: false,
            region_name: "Fixture".into(),
        };
        let flags_of = |name: &str| {
            frame
                .objects
                .runtime_ids()
                .into_iter()
                .find(|id| frame.objects.view(*id).unwrap().part.name == name)
                .map(|id| frame.objects.runtime_flags(id).expect("a runtime part"))
                .unwrap_or_else(|| panic!("no rezzed part named {name}"))
        };

        let consumed = frame
            .rez_from_inventory(
                owner,
                rez("Rich Box", to_original_xml(&group(rich)).into_bytes()),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed, "a copyable item stays");
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 1);
        assert_eq!(
            flags_of("Rich Box"),
            FULL_UPDATE_WITH_ANIM | MATERIAL_OVR,
            "the animated root with overrides carries both bits"
        );

        let consumed = frame
            .rez_from_inventory(
                owner,
                rez("Plain Box", to_original_xml(&group(plain)).into_bytes()),
            )
            .unwrap()
            .blocking_wait()
            .unwrap();
        assert!(!consumed);
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 2);
        assert_eq!(
            flags_of("Plain Box"),
            FULL_UPDATE,
            "a plain box carries neither bit"
        );
    }

    /// Q114: the region's terrain and water inputs reach the worker.
    /// `PhysicsScene.Initialise` (`PhysicsScene.cs` 118-122) sets the region
    /// field and the water on the physics scene at startup, and the frame's
    /// startup does both: the worker's scene-owned field reads the map, and
    /// the worker's water reads the 20 m default before any request — the
    /// swap recording's `water_init` values. The region entry
    /// `set_water_height` is `SetWaterLevel` (`JoltScene.cs` 3691-3695): the
    /// stored copy and the push to the backend, read back from the worker's
    /// scene.
    #[test]
    fn the_region_terrain_and_water_inputs_reach_the_worker() {
        let map = Heightmap::from_cells(256, 256, vec![25.0; 256 * 256]);
        let frame = TerrainFrame::start(map).unwrap();
        // The startup field: the worker's scene-owned bilinear reads the map.
        let height = frame
            .scene_terrain_height(128.0, 128.0)
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap();
        assert_eq!(height.to_bits(), 25.0f32.to_bits());
        // The startup water: the 20 m default, stored before the first
        // request. The expected bits are the swap recording's
        // `water_init_level` (`fixtures/jolt-record/terrain-swap.txt`), the
        // init water `PhysicsScene.Initialise` stores (`PhysicsScene.cs`
        // 118-122) — not the `DEFAULT_WATER_HEIGHT` constant the frame
        // initialises from, so a wrong default fails here.
        let water = frame
            .scene_water_height()
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap();
        assert_eq!(water.to_bits(), 0x41A00000);
        // The region entry: the water request reaches the worker's scene.
        frame
            .set_water_height(30.0)
            .unwrap()
            .blocking_wait()
            .unwrap();
        let water = frame
            .scene_water_height()
            .unwrap()
            .blocking_wait()
            .unwrap()
            .unwrap();
        assert_eq!(water.to_bits(), 30.0f32.to_bits());
    }

    /// `CanRezObject` allows a group member on a CreateGroupObjects parcel.
    /// A group-modifiable prim with a nonzero state is still editable: that
    /// state is not `IsAttachment`.
    #[test]
    fn a_group_member_can_rez_and_rename() {
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MODIFY, PERM_MOVE, PERM_TRANSFER};

        let owner = Uuid::from_u128(78);
        let member = Uuid::from_u128(79);
        let group = Uuid::from_u128(80);
        let mut parcels = crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 13) | (1 << 26) | (1 << 27) | (1 << 29),
        );
        parcels.set_group(group);
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(8);
        root.owner_id = owner;
        root.group_id = group;
        root.name = "Stored".into();
        root.base_mask = PERM_ALL_AND_EXPORT;
        root.owner_mask = PERM_ALL_AND_EXPORT;
        root.group_mask = PERM_MODIFY;
        root.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
        root.group_position = [6.0, 2.0, 30.0];
        root.shape.pcode = 9;
        root.shape.state = 3;
        root.shape.scale = [1.0, 1.0, 1.0];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, _owner_feed, _) = attach(&frame, owner);
        let (_member_id, member_feed, _) = attach(&frame, member);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        login(&frame, member, pose_at([120.0, 128.0, 25.0]));
        let stored_id = frame.stored_groups()[0].parts[0].local_id;

        frame
            .object_add(member, rez::tests_request(0.5, 0))
            .unwrap();
        wait_frames(&frame, 2);
        assert!(frame.objects.runtime_ids().is_empty());
        assert_eq!(alert_texts(&member_feed), [rez::DENIED_REZ.to_owned()]);

        let mut rights = DeleteRights::default();
        rights.groups.insert(group, 1);
        frame.set_delete_rights(member, rights).unwrap();
        frame
            .object_add(member, rez::tests_request(0.5, 0))
            .unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let rezzed = frame.objects.runtime_ids()[0];
        assert_eq!(frame.objects.view(rezzed).unwrap().part.owner_id, member);

        frame
            .object_name(member, vec![(stored_id, "Group".into())])
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(frame.objects.parts_of(stored_id).unwrap().0.name, "Group");
    }

    /// The `ObjectSaleInfo` world: the stored groups admitted, the viewers
    /// attached and logged in, and the logins' queued traffic drained. Returns
    /// the frame, one feed per agent, and the groups' root local ids in group
    /// order.
    fn sale_test_frame(
        agents: &[Uuid],
        groups: Vec<crate::ObjectGroup>,
    ) -> (TerrainFrame, Vec<Arc<ViewerFeed>>, Vec<u32>) {
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let mut feeds = Vec::new();
        for &agent in agents {
            let feed = attach(&frame, agent).1;
            login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
            feeds.push(feed);
        }
        // Initial data runs over the frames after the reply; let it land, then
        // clear it so a feed holds the sale's own traffic only.
        wait_frames(&frame, 6);
        for (feed, &agent) in feeds.iter().zip(agents) {
            let _ = full_flags(feed, agent);
            let _ = feed.drain_properties(10_000);
            let _ = agent_alert_texts(feed);
        }
        let locals = frame
            .stored_groups()
            .iter()
            .map(|group| group.parts[0].local_id)
            .collect();
        (frame, feeds, locals)
    }

    fn sale_part(uuid: u128, owner: Uuid, group: Uuid, position: f32) -> crate::ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(uuid);
        part.owner_id = owner;
        part.group_id = group;
        part.name = format!("Box {uuid}");
        part.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.group_position = [6.0, 2.0, position];
        part
    }

    fn sale_block(bytes: &[u8]) -> ferroan_protocol::msgs::object_properties::ObjectData {
        use ferroan_protocol::Reader;
        let mut reader = Reader::new(bytes);
        ferroan_protocol::msgs::object_properties::ObjectData::decode(&mut reader)
            .expect("an object properties block")
    }

    /// The owner's sale lands on the root, `HasGroupChanged` marks it, and the
    /// properties reply carrying the sale reaches that client only. No full
    /// update is scheduled, as at the pin.
    #[test]
    fn an_owner_puts_an_object_on_sale_and_only_that_viewer_hears() {
        let owner = Uuid::from_u128(7100);
        let stranger = Uuid::from_u128(7101);
        let part = sale_part(710, owner, Uuid::nil(), 30.0);
        let (frame, feeds, locals) = sale_test_frame(
            &[owner, stranger],
            vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }],
        );
        let stored_id = locals[0];
        let ticks_before = frame.objects.changed_ticks_for_test(stored_id);

        frame
            .object_sale_info(owner, vec![(stored_id, 1, 100)])
            .unwrap();
        wait_frames(&frame, 2);

        let (root_part, _) = frame.objects.parts_of(stored_id).unwrap();
        assert_eq!(root_part.sale_type, 1);
        assert_eq!(root_part.sale_price, 100);
        assert!(frame.objects.changed_ticks_for_test(stored_id) > ticks_before);

        let drained = feeds[0].drain_properties(10_000);
        assert_eq!(drained.objects.len(), 1, "the owner's properties reply");
        let block = sale_block(&drained.objects[0]);
        assert_eq!(block.sale_type, 1);
        assert_eq!(block.sale_price, 100);

        assert!(
            feeds[1].drain_properties(10_000).objects.is_empty(),
            "the stranger hears nothing"
        );
        assert!(agent_alert_texts(&feeds[0]).is_empty());
        assert!(agent_alert_texts(&feeds[1]).is_empty());
        assert!(full_flags(&feeds[0], owner).is_empty(), "no full update");
        assert!(full_flags(&feeds[1], stranger).is_empty(), "no full update");
    }

    /// A caller `CanSellObject` refuses gets the alert and nothing else: no
    /// state, no properties, and the owner is not told.
    #[test]
    fn a_stranger_gets_the_alert_and_nothing_changes() {
        let owner = Uuid::from_u128(7102);
        let stranger = Uuid::from_u128(7103);
        let part = sale_part(711, owner, Uuid::nil(), 30.0);
        let (frame, feeds, locals) = sale_test_frame(
            &[owner, stranger],
            vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }],
        );
        let stored_id = locals[0];
        let ticks_before = frame.objects.changed_ticks_for_test(stored_id);

        frame
            .object_sale_info(stranger, vec![(stored_id, 1, 100)])
            .unwrap();
        wait_frames(&frame, 2);

        assert_eq!(
            agent_alert_texts(&feeds[1]),
            ["You don't have permission to set object on sale"]
        );
        let (root_part, _) = frame.objects.parts_of(stored_id).unwrap();
        assert_eq!(root_part.sale_type, 0);
        assert_eq!(root_part.sale_price, 0);
        assert_eq!(
            frame.objects.changed_ticks_for_test(stored_id),
            ticks_before
        );
        assert!(feeds[0].drain_properties(10_000).objects.is_empty());
        assert!(feeds[1].drain_properties(10_000).objects.is_empty());
        assert!(agent_alert_texts(&feeds[0]).is_empty());
    }

    /// A missing part returns without a word: no alert, no properties, no
    /// state. A second block in the same packet still runs.
    #[test]
    fn a_missing_part_returns_without_a_word() {
        let owner = Uuid::from_u128(7104);
        let part = sale_part(712, owner, Uuid::nil(), 30.0);
        let (frame, feeds, locals) = sale_test_frame(
            &[owner],
            vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }],
        );
        let stored_id = locals[0];

        frame
            .object_sale_info(owner, vec![(999_999, 1, 5), (stored_id, 2, 7)])
            .unwrap();
        wait_frames(&frame, 2);

        assert!(agent_alert_texts(&feeds[0]).is_empty());
        let drained = feeds[0].drain_properties(10_000);
        assert_eq!(
            drained.objects.len(),
            1,
            "the missing block returns, the admitted one runs"
        );
        let block = sale_block(&drained.objects[0]);
        assert_eq!(block.sale_type, 2);
        assert_eq!(block.sale_price, 7);
    }

    /// A child's address lands on the root: the pin re-reads `RootPart`
    /// before the write. The child keeps its own fields, and the reply is the
    /// root's block.
    #[test]
    fn a_child_address_lands_on_the_root() {
        let owner = Uuid::from_u128(7105);
        let root = sale_part(713, owner, Uuid::nil(), 30.0);
        let mut child = sale_part(714, owner, Uuid::nil(), 30.0);
        child.name = "Child".into();
        child.link_num = 2;
        child.offset = [0.0, 0.0, 2.0];
        let (frame, feeds, locals) = sale_test_frame(
            &[owner],
            vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }],
        );
        let group = &frame.stored_groups()[0];
        let child_id = group.parts[1].local_id;

        frame
            .object_sale_info(owner, vec![(child_id, 1, 100)])
            .unwrap();
        wait_frames(&frame, 2);

        let (child_part, root_part) = frame.objects.parts_of(child_id).unwrap();
        assert_eq!(root_part.local_id, locals[0]);
        assert_eq!(root_part.sale_type, 1);
        assert_eq!(root_part.sale_price, 100);
        assert_eq!(child_part.sale_type, 0, "the child keeps its fields");
        assert_eq!(child_part.sale_price, 0);

        let drained = feeds[0].drain_properties(10_000);
        assert_eq!(drained.objects.len(), 1);
        let block = sale_block(&drained.objects[0]);
        assert_eq!(block.object_id, root_part.uuid, "the reply is the root");
        assert_eq!(block.sale_type, 1);
    }

    /// Every block runs in packet order: a refusal alerts but never stops the
    /// next, a missing part is silent, and the admitted replies queue in that
    /// order. The alert goes to the caller, not to the object's owner.
    #[test]
    fn every_block_runs_in_packet_order() {
        let owner = Uuid::from_u128(7106);
        let stranger = Uuid::from_u128(7107);
        let first = sale_part(715, owner, Uuid::nil(), 30.0);
        let foreign = sale_part(716, stranger, Uuid::nil(), 34.0);
        let second = sale_part(717, owner, Uuid::nil(), 38.0);
        let (frame, feeds, locals) = sale_test_frame(
            &[owner, stranger],
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![first],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![foreign],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![second],
                },
            ],
        );

        frame
            .object_sale_info(
                owner,
                vec![
                    (locals[1], 1, 7),
                    (locals[0], 1, 100),
                    (999_998, 3, 0),
                    (locals[2], 2, -5),
                ],
            )
            .unwrap();
        wait_frames(&frame, 2);

        let drained = feeds[0].drain_properties(10_000);
        assert_eq!(
            drained.objects.len(),
            2,
            "the refused and the missing blocks reply nothing"
        );
        let first_block = sale_block(&drained.objects[0]);
        let second_block = sale_block(&drained.objects[1]);
        assert_eq!((first_block.sale_type, first_block.sale_price), (1, 100));
        assert_eq!((second_block.sale_type, second_block.sale_price), (2, -5));
        assert_eq!(
            agent_alert_texts(&feeds[0]),
            ["You don't have permission to set object on sale"],
            "one alert for the refused block, and the packet ran on"
        );
        let foreign_part = frame.objects.parts_of(locals[1]).unwrap().0;
        assert_eq!(
            foreign_part.sale_type, 0,
            "the refused block changed nothing"
        );
        assert_eq!(foreign_part.sale_price, 0);
        let first_part = frame.objects.parts_of(locals[0]).unwrap().0;
        assert_eq!((first_part.sale_type, first_part.sale_price), (1, 100));
        let second_part = frame.objects.parts_of(locals[2]).unwrap().0;
        assert_eq!((second_part.sale_type, second_part.sale_price), (2, -5));
        assert!(feeds[1].drain_properties(10_000).objects.is_empty());
        assert!(agent_alert_texts(&feeds[1]).is_empty());
    }

    /// The owner masks gate every sale: Transfer on every type, Copy on a copy
    /// sale only, and a base mask without Transfer refuses the owner too —
    /// the pin checks the masks before the owner.
    #[test]
    fn the_owner_masks_gate_every_sale() {
        use ferroan_types::{PERM_MODIFY, PERM_TRANSFER};

        let owner = Uuid::from_u128(7108);
        // Transfer but no Copy, in both masks.
        let mut copyless = sale_part(717, owner, Uuid::nil(), 30.0);
        copyless.base_mask = PERM_TRANSFER | PERM_MODIFY;
        copyless.owner_mask = PERM_TRANSFER | PERM_MODIFY;
        // No Transfer anywhere: the pin's fold adds Transfer when both Copy
        // and Transfer are missing, then the base mask removes it again.
        let mut untransferable = sale_part(718, owner, Uuid::nil(), 34.0);
        untransferable.base_mask = PERM_MODIFY;
        untransferable.owner_mask = PERM_MODIFY;
        let (frame, feeds, locals) = sale_test_frame(
            &[owner],
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![copyless],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![untransferable],
                },
            ],
        );

        // A copy sale on the copyless object: refused.
        frame
            .object_sale_info(owner, vec![(locals[0], 2, 50)])
            .unwrap();
        // The same object sells as an original: admitted.
        frame
            .object_sale_info(owner, vec![(locals[0], 1, 50)])
            .unwrap();
        // A base mask without Transfer refuses the owner itself.
        frame
            .object_sale_info(owner, vec![(locals[1], 1, 50)])
            .unwrap();
        wait_frames(&frame, 2);

        assert_eq!(
            agent_alert_texts(&feeds[0]),
            [
                "You don't have permission to set object on sale".to_owned(),
                "You don't have permission to set object on sale".to_owned(),
            ],
            "one alert per refused block, in packet order"
        );
        let part = frame.objects.parts_of(locals[0]).unwrap().0;
        assert_eq!((part.sale_type, part.sale_price), (1, 50));
        let part = frame.objects.parts_of(locals[1]).unwrap().0;
        assert_eq!(part.sale_type, 0, "the refused block changed nothing");
        let drained = feeds[0].drain_properties(10_000);
        assert_eq!(drained.objects.len(), 1, "only the admitted block replied");
        assert_eq!(sale_block(&drained.objects[0]).sale_type, 1);
    }

    /// A deeded group's member needs `ObjectSetForSale`: the power admits the
    /// sale, its absence and a non-member both refuse.
    #[test]
    fn a_deeded_group_member_needs_the_sale_power() {
        use crate::client_flags::OBJECT_SET_FOR_SALE;

        let group = Uuid::from_u128(7109);
        let with_power = Uuid::from_u128(7110);
        let without_power = Uuid::from_u128(7111);
        let outsider = Uuid::from_u128(7112);
        let part = sale_part(719, group, group, 30.0);
        let (frame, feeds, locals) = sale_test_frame(
            &[with_power, without_power, outsider],
            vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }],
        );
        let stored_id = locals[0];

        let mut granted = DeleteRights::default();
        granted.groups.insert(group, OBJECT_SET_FOR_SALE);
        frame.set_delete_rights(with_power, granted).unwrap();
        let mut other = DeleteRights::default();
        other.groups.insert(group, 1);
        frame.set_delete_rights(without_power, other).unwrap();

        // The member without the power, and the non-member, are refused.
        frame
            .object_sale_info(without_power, vec![(stored_id, 1, 10)])
            .unwrap();
        frame
            .object_sale_info(outsider, vec![(stored_id, 1, 10)])
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(
            agent_alert_texts(&feeds[1]),
            ["You don't have permission to set object on sale"]
        );
        assert_eq!(
            agent_alert_texts(&feeds[2]),
            ["You don't have permission to set object on sale"]
        );
        assert!(feeds[1].drain_properties(10_000).objects.is_empty());
        assert!(feeds[2].drain_properties(10_000).objects.is_empty());

        // The member with the power sells the deeded object.
        frame
            .object_sale_info(with_power, vec![(stored_id, 1, 10)])
            .unwrap();
        wait_frames(&frame, 2);
        let root_part = frame.objects.parts_of(stored_id).unwrap().0;
        assert_eq!(root_part.sale_type, 1);
        assert_eq!(root_part.sale_price, 10);
        let drained = feeds[0].drain_properties(10_000);
        assert_eq!(drained.objects.len(), 1);
        assert_eq!(sale_block(&drained.objects[0]).sale_price, 10);
        assert!(agent_alert_texts(&feeds[0]).is_empty());
    }

    /// A runtime prim takes the sale on its live part, and a second sale
    /// replaces the first — the pin stores the packet's values as they arrive,
    /// including a clear back to not for sale. The drain between the two
    /// sales keeps each reply apart; the queue itself coalesces a part's
    /// pending replies (Q71), so a viewer that has not drained sees the
    /// latest state in one block.
    #[test]
    fn a_runtime_prim_takes_the_sale_and_a_second_sale_replaces_it() {
        use crate::rez::CREATE_SELECTED;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(7113);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, owner_feed, _seeds) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        frame
            .object_add(owner, rez::tests_request(0.5, CREATE_SELECTED))
            .unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let _ = full_flags(&owner_feed, owner);
        let _ = owner_feed.drain_properties(10_000);
        let _ = agent_alert_texts(&owner_feed);

        frame
            .object_sale_info(owner, vec![(local_id, 1, 100)])
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(frame.objects.view(local_id).unwrap().part.sale_type, 1);
        assert_eq!(frame.objects.view(local_id).unwrap().part.sale_price, 100);
        let drained = owner_feed.drain_properties(10_000);
        assert_eq!(drained.objects.len(), 1);
        let block = sale_block(&drained.objects[0]);
        assert_eq!((block.sale_type, block.sale_price), (1, 100));

        frame
            .object_sale_info(owner, vec![(local_id, 0, 0)])
            .unwrap();
        wait_frames(&frame, 2);
        let part = frame.objects.view(local_id).unwrap();
        assert_eq!(part.part.sale_type, 0);
        assert_eq!(part.part.sale_price, 0);
        let drained = owner_feed.drain_properties(10_000);
        assert_eq!(drained.objects.len(), 1, "the clear reaches the client");
        let block = sale_block(&drained.objects[0]);
        assert_eq!((block.sale_type, block.sale_price), (0, 0));
        assert!(agent_alert_texts(&owner_feed).is_empty());
    }

    /// A cypress keeps AdaptTree's scale when ClampPrimSize is unset.
    /// CreateSelected does not select it.
    #[test]
    fn a_cypress_keeps_the_vegetation_scale() {
        let owner = Uuid::from_u128(81);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let mut request = rez::tests_request(40.0, rez::CREATE_SELECTED);
        request.pcode = 255;
        request.state = 7;
        frame.object_add(owner, request).unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let part = &frame.objects.view(local_id).unwrap().part;
        assert_eq!(part.shape.scale, [320.0, 320.0, 800.0]);
        assert_eq!(part.flags & 0x400, 0x400);
        assert!(!frame.objects.group_selected_for_test(local_id));
    }

    /// ClampPrimSize runs after AdaptTree. A tree rezzed at scale 2 with max 10
    /// is 10 on each axis. The phantom flag skips the actor clamp.
    #[test]
    fn a_tree_is_clamped_after_it_is_adapted() {
        let owner = Uuid::from_u128(82);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            Some(PrimScaleLimits {
                min: 0.001,
                max: 10.0,
            }),
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let mut request = rez::tests_request(2.0, 0);
        request.pcode = 255;
        request.state = 0;
        frame.object_add(owner, request).unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let part = &frame.objects.view(local_id).unwrap().part;
        assert_eq!(part.shape.scale, [10.0, 10.0, 10.0]);
        assert_eq!(part.flags & 0x400, 0x400);
    }

    /// `UpdatePriorityHandler` recomputes every queued entity. A rezzed prim
    /// is not in the stored map, so the walk has to read the runtime part.
    /// An absent id would move its full update onto the last queue.
    #[test]
    fn a_rezzed_prim_is_reprioritized_from_its_runtime_part() {
        use crate::entity_queue::QUEUE_COUNT;
        use crate::terse::ViewerUpdate;

        let owner = Uuid::from_u128(83);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        frame.object_add(owner, rez::tests_request(0.5, 0)).unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let viewed = frame.objects.view(local_id).unwrap();
        let looker = PriorityViewer {
            agent_id: owner,
            position: Some([128.0, 128.0, 25.0]),
            sitting_on: None,
        };
        let expected = best_avatar_responsiveness(
            &looker,
            &PriorityEntity::Prim {
                id: viewed.part.uuid,
                linkset: viewed.part.uuid,
                position: viewed.part.group_position,
                attachment: false,
                physical: false,
            },
        );
        assert!(expected < (QUEUE_COUNT - 1) as u8);
        feed.reprioritize(&looker, &std::collections::HashMap::new());
        let mut found = None;
        for _ in 0..8 {
            let Some(update) = feed.take_update() else {
                break;
            };
            if let ViewerUpdate::Full { queued, .. } = update
                && queued.local_id == local_id
            {
                found = Some(queued.priority);
                break;
            }
        }
        assert_eq!(found, Some(expected));
    }

    /// `UpdatePriorityHandler` recomputes every queued entity from
    /// `priority_entity`. A stored linkset that has moved keeps its new root
    /// position in the posed overlay, and that is the position the walk reads.
    #[test]
    fn a_moved_stored_prim_is_reprioritized_from_its_posed_root() {
        let owner = Uuid::from_u128(84);
        let stored = [20.0, 20.0, 22.0];
        let placed = [128.0, 130.0, 25.0];
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(8);
        root.owner_id = owner;
        root.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.group_position = stored;
        root.shape.pcode = 9;
        root.shape.scale = [0.5, 0.5, 0.5];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let stored_id = frame.stored_groups()[0].parts[0].local_id;
        frame
            .object_change(owner, vec![prim_edit(stored_id, 1, placed)])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(stored_id).unwrap().part.group_position == placed
        });
        let looker = PriorityViewer {
            agent_id: owner,
            position: Some([128.0, 128.0, 25.0]),
            sitting_on: None,
        };
        let entity = PriorityEntity::Prim {
            id: Uuid::from_u128(8),
            linkset: Uuid::from_u128(8),
            position: placed,
            attachment: false,
            physical: false,
        };
        let stale = best_avatar_responsiveness(
            &looker,
            &PriorityEntity::Prim {
                id: Uuid::from_u128(8),
                linkset: Uuid::from_u128(8),
                position: stored,
                attachment: false,
                physical: false,
            },
        );
        let expected = best_avatar_responsiveness(&looker, &entity);
        assert_ne!(stale, expected);
        assert_eq!(frame.objects.priority_entity(stored_id), Some(entity));
        let avatars: std::collections::HashMap<u32, Uuid> = std::collections::HashMap::new();
        feed.reprioritize(&looker, &avatars);
    }

    fn alert_texts(feed: &ViewerFeed) -> Vec<String> {
        feed.take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                AvatarPacket::Alert(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    /// The `SendAgentAlertMessage` alerts, in the order the frame sent them.
    fn agent_alert_texts(feed: &ViewerFeed) -> Vec<String> {
        feed.take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                AvatarPacket::AgentAlert(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    fn estate(owner: Uuid) -> crate::parcels::ParcelMap {
        crate::parcels::ParcelMap::test_cover(owner, 1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29))
    }

    /// A real ray onto another prim uses the hit point. An intersection flag
    /// still bumps `RayEnd` when that prim is in the way.
    #[test]
    fn a_ray_onto_another_prim_uses_the_hit_and_the_flag_still_bumps() {
        let owner = Uuid::from_u128(72);
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let mut anchor = rez::tests_request(0.5, 0);
        anchor.ray_start = [200.0, 40.0, 22.0];
        anchor.ray_end = [200.0, 40.0, 22.0];
        frame.object_add(owner, anchor).unwrap();
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 1);
        let mut ray = rez::tests_request(0.5, 0);
        ray.ray_start = [200.0, 40.0, 40.0];
        ray.ray_end = [200.0, 40.0, 10.0];
        ray.ray_target = Uuid::from_u128(9);
        frame.object_add(owner, ray).unwrap();
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 2);
        let hit_id = frame.objects.runtime_ids()[1];
        assert_eq!(
            frame.objects.view(hit_id).unwrap().part.group_position,
            [200.0, 40.0, 22.5]
        );
        let mut flagged = rez::tests_request(0.5, 0);
        flagged.ray_start = [200.0, 40.0, 40.0];
        flagged.ray_end = [200.0, 40.0, 30.0];
        flagged.ray_target = Uuid::from_u128(9);
        flagged.ray_end_is_intersection = 1;
        frame.object_add(owner, flagged).unwrap();
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 3);
        let bumped_id = frame.objects.runtime_ids()[2];
        assert_eq!(
            frame.objects.view(bumped_id).unwrap().part.group_position,
            [200.0, 40.0, 30.25]
        );
    }

    /// A stored box that has been moved is traced and prioritised where it is now.
    #[test]
    fn a_moved_stored_prim_is_traced_at_its_new_place() {
        let owner = Uuid::from_u128(76);
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(8);
        root.owner_id = owner;
        root.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.group_position = [180.0, 40.0, 22.0];
        root.shape.pcode = 9;
        root.shape.scale = [0.5, 0.5, 0.5];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let stored_id = frame.stored_groups()[0].parts[0].local_id;
        let placed = [200.0, 40.0, 30.0];
        frame
            .object_change(owner, vec![prim_edit(stored_id, 1, placed)])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(stored_id).unwrap().part.group_position == placed
        });
        let priority = frame
            .objects
            .initial_parts()
            .find_map(|(entity, id, _)| (id == stored_id).then_some(entity))
            .expect("stored part");
        let PriorityEntity::Prim { position, .. } = priority else {
            panic!("stored part is not a prim");
        };
        assert_eq!(position, placed);
        let mut ray = rez::tests_request(0.5, 0);
        ray.ray_start = [200.0, 40.0, 40.0];
        ray.ray_end = [200.0, 40.0, 10.0];
        ray.ray_target = Uuid::from_u128(9);
        frame.object_add(owner, ray).unwrap();
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 1);
        let hit_id = frame.objects.runtime_ids()[0];
        // An unknown target lands on the intersection. The box centre is 30,
        // so the top face is 30.25. A stale pose at height 22 would report 22.25.
        assert_eq!(
            frame.objects.view(hit_id).unwrap().part.group_position,
            [200.0, 40.0, 30.25]
        );
        let mut named = rez::tests_request(0.5, 0);
        named.ray_start = [200.0, 40.0, 40.0];
        named.ray_end = [200.0, 40.0, 10.0];
        named.ray_target = Uuid::from_u128(8);
        frame.object_add(owner, named).unwrap();
        wait_until(&frame, |frame| frame.objects.runtime_ids().len() == 2);
        let named_id = frame.objects.runtime_ids()[1];
        // A known target sits on the top face plus the 0.25 placement offset.
        assert_eq!(
            frame.objects.view(named_id).unwrap().part.group_position,
            [200.0, 40.0, 30.5]
        );
    }

    /// The parcel owner may cross onto land that forbids prim entry.
    /// The prim is counted on the parcel it now occupies. A stranger snaps back.
    #[test]
    fn an_owner_crosses_a_parcel_that_forbids_prim_entry() {
        let owner = Uuid::from_u128(77);
        let stranger = Uuid::from_u128(78);
        let flags = 1 | 2 | 8 | (1 << 13) | (1 << 29);
        let mut owned = crate::xml::blank_part();
        owned.uuid = Uuid::from_u128(8);
        owned.owner_id = owner;
        owned.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        owned.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        owned.group_position = [6.0, 2.0, 30.0];
        owned.shape.pcode = 9;
        owned.shape.scale = [1.0, 1.0, 1.0];
        let mut foreign = crate::xml::blank_part();
        foreign.uuid = Uuid::from_u128(9);
        foreign.owner_id = stranger;
        foreign.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        foreign.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        foreign.group_position = [20.0, 2.0, 30.0];
        foreign.shape.pcode = 9;
        foreign.shape.scale = [1.0, 1.0, 1.0];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(crate::parcels::ParcelMap::test_east_west(owner, flags)),
            Arc::new(vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![owned],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![foreign],
                },
            ]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_id, _owner_feed, _) = attach(&frame, owner);
        let (_stranger_id, _stranger_feed, _) = attach(&frame, stranger);
        login(&frame, owner, pose_at([32.0, 32.0, 25.0]));
        login(&frame, stranger, pose_at([24.0, 32.0, 25.0]));
        let owned_id = frame.stored_groups()[0].parts[0].local_id;
        let foreign_id = frame.stored_groups()[1].parts[0].local_id;
        let sent = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let sink = Arc::clone(&sent);
        frame
            .set_parcel_sender(Arc::new(move |_agent, bytes| {
                sink.lock().unwrap().push(bytes.to_vec());
            }))
            .unwrap()
            .blocking_wait()
            .unwrap();
        let ask = |west: f32, east: f32| {
            sent.lock().unwrap().clear();
            frame
                .parcel_request(
                    owner,
                    crate::parcels::PropertiesRequest {
                        west,
                        south: 0.0,
                        east,
                        north: 8.0,
                        sequence_id: 1,
                        snap_selection: false,
                    },
                )
                .unwrap()
                .blocking_wait()
                .unwrap();
            String::from_utf8(sent.lock().unwrap().last().unwrap().clone()).unwrap()
        };
        let west_before = ask(0.0, 8.0);
        let east_before = ask(132.0, 140.0);
        assert!(
            west_before.contains("<key>OwnerPrims</key><integer>1</integer>"),
            "{west_before}"
        );
        assert!(
            west_before.contains("<key>OtherPrims</key><integer>1</integer>"),
            "{west_before}"
        );
        assert!(
            east_before.contains("<key>OwnerPrims</key><integer />"),
            "{east_before}"
        );
        let crossed = [140.0, 2.0, 30.0];
        frame
            .object_change(owner, vec![prim_edit(owned_id, 9, crossed)])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(owned_id).unwrap().part.group_position == crossed
        });
        let west_after = ask(0.0, 8.0);
        let east_after = ask(132.0, 140.0);
        assert!(
            west_after.contains("<key>OwnerPrims</key><integer />"),
            "{west_after}"
        );
        assert!(
            west_after.contains("<key>OtherPrims</key><integer>1</integer>"),
            "{west_after}"
        );
        assert!(
            east_after.contains("<key>OwnerPrims</key><integer>1</integer>"),
            "{east_after}"
        );
        let stayed = [20.0, 2.0, 30.0];
        frame
            .object_change(stranger, vec![prim_edit(foreign_id, 9, [150.0, 2.0, 30.0])])
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(
            frame.objects.view(foreign_id).unwrap().part.group_position,
            stayed
        );
    }

    /// `CanObjectEntry` allows a move that stays on the parcel (`PermissionsModule.cs`
    /// 1607–1612) before it asks who owns the land. The mover owns neither parcel.
    #[test]
    fn a_prim_may_move_inside_a_parcel_that_forbids_entry() {
        let land_owner = Uuid::from_u128(90);
        let mover = Uuid::from_u128(91);
        let flags = 1 | 2 | 8 | (1 << 13) | (1 << 29);
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(8);
        root.owner_id = mover;
        root.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.group_position = [20.0, 2.0, 30.0];
        root.shape.pcode = 9;
        root.shape.scale = [1.0, 1.0, 1.0];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(crate::parcels::ParcelMap::test_east_west(land_owner, flags)),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, mover);
        login(&frame, mover, pose_at([24.0, 32.0, 25.0]));
        let stored_id = frame.stored_groups()[0].parts[0].local_id;
        let inside = [40.0, 2.0, 30.0];
        frame
            .object_change(mover, vec![prim_edit(stored_id, 9, inside)])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(stored_id).unwrap().part.group_position == inside
        });
        frame
            .object_change(mover, vec![prim_edit(stored_id, 9, [140.0, 2.0, 30.0])])
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(
            frame.objects.view(stored_id).unwrap().part.group_position,
            inside
        );
    }

    /// `CanObjectEntry` grants an administrator who is not the parcel owner
    /// (`PermissionsModule.cs` 1615–1621). The grant reads the object's owner.
    #[test]
    fn an_administrator_may_move_onto_a_parcel_that_forbids_entry() {
        let land_owner = Uuid::from_u128(92);
        let admin = Uuid::from_u128(93);
        let flags = 1 | 2 | 8 | (1 << 13) | (1 << 29);
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(8);
        root.owner_id = admin;
        root.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.group_position = [6.0, 2.0, 30.0];
        root.shape.pcode = 9;
        root.shape.scale = [1.0, 1.0, 1.0];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(crate::parcels::ParcelMap::test_east_west(land_owner, flags)),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        frame
            .parcels()
            .expect("parcels")
            .set_administrator(Arc::new(move |agent| agent == admin));
        let (_id, _feed, _) = attach(&frame, admin);
        login(&frame, admin, pose_at([32.0, 32.0, 25.0]));
        let stored_id = frame.stored_groups()[0].parts[0].local_id;
        let crossed = [140.0, 2.0, 30.0];
        frame
            .object_change(admin, vec![prim_edit(stored_id, 9, crossed)])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(stored_id).unwrap().part.group_position == crossed
        });
    }

    /// ParcelProperties counts a rezzed prim, including when it is selected.
    #[test]
    fn a_rezzed_prim_is_counted_on_the_next_parcel_properties() {
        let owner = Uuid::from_u128(73);
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(8);
        root.owner_id = owner;
        root.group_position = [6.0, 2.0, 30.0];
        root.shape.pcode = 9;
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(estate(owner)),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_id, _feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let sent = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let sink = Arc::clone(&sent);
        frame
            .set_parcel_sender(Arc::new(move |_agent, bytes| {
                sink.lock().unwrap().push(bytes.to_vec());
            }))
            .unwrap()
            .blocking_wait()
            .unwrap();
        frame
            .object_add(owner, rez::tests_request(0.5, rez::CREATE_SELECTED))
            .unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        let ask = || {
            sent.lock().unwrap().clear();
            frame
                .parcel_request(
                    owner,
                    crate::parcels::PropertiesRequest {
                        west: 128.0,
                        south: 128.0,
                        east: 132.0,
                        north: 132.0,
                        sequence_id: 1,
                        snap_selection: false,
                    },
                )
                .unwrap()
                .blocking_wait()
                .unwrap();
            String::from_utf8(sent.lock().unwrap().last().unwrap().clone()).unwrap()
        };
        let selected = ask();
        assert!(
            selected.contains("<key>OwnerPrims</key><integer>2</integer>"),
            "{selected}"
        );
        assert!(selected.contains("<key>SelectedPrims</key><integer>1</integer>"));
        assert!(selected.contains("<key>SimWideTotalPrims</key><integer>2</integer>"));
        frame.object_deselect(vec![local_id]).unwrap();
        wait_until(&frame, |frame| {
            !frame.objects.group_selected_for_test(local_id)
        });
        let cleared = ask();
        assert!(cleared.contains("<key>OwnerPrims</key><integer>2</integer>"));
        assert!(cleared.contains("<key>SelectedPrims</key><integer />"));
    }

    /// Copy on a child item narrows the linkset even when the edit names the root.
    #[test]
    fn linkset_masks_fold_every_part() {
        use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_COPY, PERM_MODIFY, PERM_TRANSFER};

        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(1);
        root.owner_mask = PERM_ALL_AND_EXPORT;
        root.base_mask = PERM_ALL_AND_EXPORT;
        root.next_owner_mask = PERM_TRANSFER;
        root.shape.pcode = 9;
        let mut restricted = crate::xml::blank_part();
        restricted.uuid = Uuid::from_u128(2);
        restricted.items.push(no_copy_item());
        let mut sibling = crate::xml::blank_part();
        sibling.uuid = Uuid::from_u128(3);
        let mut next = 1u32;
        let objects = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, restricted, sibling],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let groups = Arc::clone(&objects.groups);
        let mut scene = bare_scene();
        scene.objects = Arc::new(objects);
        let root_id = groups[0].parts[0].local_id;
        let sibling_id = groups[0].parts[2].local_id;
        let root_mask = scene
            .with_target(root_id, |target| target.masks.effective_owner)
            .unwrap();
        let sibling_mask = scene
            .with_target(sibling_id, |target| target.masks.effective_owner)
            .unwrap();
        assert_eq!(root_mask & PERM_COPY, 0);
        assert_ne!(root_mask & PERM_TRANSFER, 0);
        assert_ne!(root_mask & PERM_MODIFY, 0);
        assert_eq!(sibling_mask & PERM_COPY, 0);
    }

    fn no_copy_item() -> crate::objects::InventoryItem {
        use ferroan_types::{PERM_ALL_EFFECTIVE, PERM_COPY};
        crate::objects::InventoryItem {
            item_id: Uuid::nil(),
            parent_part_id: Uuid::nil(),
            asset_id: Uuid::nil(),
            parent_id: Uuid::nil(),
            inv_type: 0,
            asset_type: 0,
            name: String::new(),
            description: String::new(),
            creation_date: 0,
            creator_id: String::new(),
            xml_creator_data: None,
            owner_id: Uuid::nil(),
            last_owner_id: Uuid::nil(),
            group_id: Uuid::nil(),
            next_permissions: PERM_ALL_EFFECTIVE,
            current_permissions: PERM_ALL_EFFECTIVE & !PERM_COPY,
            base_permissions: PERM_ALL_EFFECTIVE,
            everyone_permissions: PERM_ALL_EFFECTIVE,
            group_permissions: PERM_ALL_EFFECTIVE,
            flags: 0,
            experience_id: Uuid::nil(),
            running: true,
        }
    }
    /// Move, rotate and scale one rezzed prim, and stamp a stored group's clock.
    #[test]
    fn an_edit_moves_rotates_and_scales_and_restarts_the_cache_clock() {
        use crate::avatars::AvatarPacket;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(80);
        let stranger = Uuid::from_u128(81);
        let parcels = crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29),
        );
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(8);
        root.owner_id = owner;
        root.name = "Stored".into();
        root.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        root.next_owner_mask = ferroan_types::PERM_MOVE | ferroan_types::PERM_TRANSFER;
        root.group_position = [6.0, 2.0, 30.0];
        root.shape.pcode = 9;
        root.shape.scale = [1.0, 1.0, 1.0];
        let frame = TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap();
        let (_owner_avatar, owner_feed, _) = attach(&frame, owner);
        let (_stranger_avatar, stranger_feed, _) = attach(&frame, stranger);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        login(&frame, stranger, pose_at([120.0, 128.0, 25.0]));
        let stored_id = frame.stored_groups()[0].parts[0].local_id;
        let _ = full_flags(&owner_feed, owner);
        let _ = full_flags(&stranger_feed, stranger);

        frame.object_add(owner, rez::tests_request(0.5, 0)).unwrap();
        wait_until(&frame, |frame| !frame.objects.runtime_ids().is_empty());
        let local_id = frame.objects.runtime_ids()[0];
        // The rez and its follow-up leave the queue before the move. The
        // forced follow-up answers on the frame thread, so both are offered.
        frame.schedule_rez_follow_ups().unwrap();
        let _ = full_flags(&owner_feed, owner);
        let _ = full_flags(&stranger_feed, stranger);

        let moved = [140.0, 130.0, 22.25];
        // The rez already stamped the clock. The move has to stamp it again.
        let ticks_before = frame.objects.changed_ticks_for_test(local_id);
        frame
            .object_change(owner, vec![prim_edit(local_id, 1, moved)])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(local_id).unwrap().part.group_position == moved
        });
        // The part changes before the offers; one answered request waits them out.
        let _ = frames(&frame);
        assert!(frame.objects.changed_ticks_for_test(local_id) > ticks_before);
        assert!(
            !frame
                .objects
                .viewer_cachable(local_id, crate::viewer_cache::utc_ticks())
        );
        let owner_move = prim_terses(&owner_feed);
        let stranger_move = prim_terses(&stranger_feed);
        assert_eq!(owner_move.len(), 1);
        assert_eq!(stranger_move, owner_move);
        assert_eq!(terse_position(&owner_move[0]), moved);

        let yaw_z = std::f32::consts::FRAC_PI_4.sin();
        frame
            .object_change(owner, vec![prim_edit(local_id, 2, [0.0, 0.0, yaw_z])])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(local_id).unwrap().part.rotation[2] == yaw_z
        });
        let _ = frames(&frame);
        let owner_turn = full_blocks(&owner_feed, owner);
        let stranger_turn = full_blocks(&stranger_feed, stranger);
        assert_eq!(owner_turn.len(), 1);
        assert_eq!(stranger_turn.len(), 1);
        let turned = frame.objects.view(local_id).unwrap();
        let expected_w = (1.0 - yaw_z * yaw_z).sqrt();
        assert!((turned.part.rotation[3] - expected_w).abs() < 1.0e-6);
        // ObjectData packs X, Y and Z the way Quaternion.ToBytes does.
        let packed = ferroan_protocol::pack_quat(glam::Quat::from_xyzw(
            turned.part.rotation[0],
            turned.part.rotation[1],
            turned.part.rotation[2],
            turned.part.rotation[3],
        ));
        assert_eq!(packed_quat(&owner_turn[0].object_data), packed);
        assert_eq!(
            packed_quat(&stranger_turn[0].object_data),
            packed_quat(&owner_turn[0].object_data)
        );
        assert_eq!(owner_turn[0].scale.to_array(), [0.5, 0.5, 0.5]);
        assert_eq!(owner_turn[0].update_flags & 2, 0);

        frame
            .object_change(owner, vec![prim_edit(local_id, 4, [1.5, 0.5, 2.0])])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(local_id).unwrap().part.shape.scale == [1.5, 0.5, 2.0]
        });
        let _ = frames(&frame);
        let owner_scale = full_blocks(&owner_feed, owner);
        assert_eq!(owner_scale.len(), 1);
        assert_eq!(owner_scale[0].scale.to_array(), [1.5, 0.5, 2.0]);

        frame
            .object_change(stranger, vec![prim_edit(local_id, 4, [3.0, 3.0, 3.0])])
            .unwrap();
        frame
            .object_change(stranger, vec![prim_edit(local_id, 1, [1.0, 1.0, 1.0])])
            .unwrap();
        wait_frames(&frame, 2);
        let kept = frame.objects.view(local_id).unwrap();
        assert_eq!(kept.part.shape.scale, [1.5, 0.5, 2.0]);
        assert_eq!(kept.part.group_position, moved);

        assert_eq!(frame.objects.changed_ticks_for_test(stored_id), 0);
        frame
            .object_change(owner, vec![prim_edit(stored_id, 1, [8.0, 2.0, 30.0])])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.parts_of(stored_id).unwrap().0.group_position == [8.0, 2.0, 30.0]
        });
        assert!(frame.objects.changed_ticks_for_test(stored_id) > 0);
        assert!(
            !frame
                .objects
                .viewer_cachable(stored_id, crate::viewer_cache::utc_ticks())
        );

        let _ = owner_feed.take_avatar_packets(8);
        frame
            .object_change(owner, vec![prim_edit(u32::MAX, 1, [0.0, 0.0, 0.0])])
            .unwrap();
        wait_until(&frame, |_frame| {
            owner_feed.take_avatar_packets(8).iter().any(
                |packet| matches!(packet, AvatarPacket::Kill(ids) if ids.as_slice() == [u32::MAX]),
            )
        });

        // An empty block still names a missing part (TB186). The other viewer is not told.
        let missing = u32::MAX - 1;
        let _ = owner_feed.take_avatar_packets(8);
        let _ = stranger_feed.take_avatar_packets(8);
        frame
            .object_change(
                owner,
                vec![crate::object_change::PrimEdit {
                    local_id: missing,
                    kind: 1,
                    data: Vec::new(),
                }],
            )
            .unwrap();
        wait_until(&frame, |_frame| {
            owner_feed.take_avatar_packets(8).iter().any(
                |packet| matches!(packet, AvatarPacket::Kill(ids) if ids.as_slice() == [missing]),
            )
        });
        assert!(
            !stranger_feed
                .take_avatar_packets(8)
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::Kill(ids) if ids.contains(&missing)))
        );

        // Empty or short data for a part this region has is not applied.
        frame
            .object_change(
                owner,
                vec![crate::object_change::PrimEdit {
                    local_id,
                    kind: 1,
                    data: Vec::new(),
                }],
            )
            .unwrap();
        frame
            .object_change(
                owner,
                vec![crate::object_change::PrimEdit {
                    local_id,
                    kind: 1,
                    data: vec![1, 2, 3],
                }],
            )
            .unwrap();
        wait_frames(&frame, 2);
        assert_eq!(
            frame.objects.view(local_id).unwrap().part.group_position,
            moved
        );
    }

    fn prim_edit(local_id: u32, kind: u8, value: [f32; 3]) -> crate::object_change::PrimEdit {
        let mut data = Vec::new();
        for axis in value {
            data.extend(axis.to_le_bytes());
        }
        crate::object_change::PrimEdit {
            local_id,
            kind,
            data,
        }
    }

    fn drain_updates(feed: &ViewerFeed) -> Vec<crate::terse::ViewerUpdate> {
        let mut updates = Vec::new();
        feed.drain_pass(
            false,
            &mut updates,
            |_, _| true,
            |updates, update| {
                updates.push(update);
            },
        );
        updates
    }

    fn prim_terses(feed: &ViewerFeed) -> Vec<[u8; crate::terse::PRIM_TERSE_LEN]> {
        drain_updates(feed)
            .into_iter()
            .filter_map(|update| match update {
                crate::terse::ViewerUpdate::PrimTerse(block) => Some(block),
                _ => None,
            })
            .collect()
    }

    fn full_blocks(
        feed: &ViewerFeed,
        agent: Uuid,
    ) -> Vec<ferroan_protocol::msgs::object_update::ObjectData> {
        drain_updates(feed)
            .into_iter()
            .filter_map(|update| match update {
                crate::terse::ViewerUpdate::Full { update, .. } => match update.as_ref() {
                    Ok(stored) => Some(stored.block_for(agent)),
                    Err(_) => None,
                },
                _ => None,
            })
            .collect()
    }

    fn terse_position(block: &[u8]) -> [f32; 3] {
        [
            f32::from_le_bytes(block[6..10].try_into().unwrap()),
            f32::from_le_bytes(block[10..14].try_into().unwrap()),
            f32::from_le_bytes(block[14..18].try_into().unwrap()),
        ]
    }

    fn packed_quat(data: &[u8]) -> [f32; 3] {
        let mut quat = [0.0; 3];
        for (index, component) in quat.iter_mut().enumerate() {
            let at = 36 + index * 4;
            *component = f32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        }
        quat
    }

    /// A link-capable part at `position`, owned by `owner` with the full
    /// permission set.
    fn link_part(uuid: u128, owner: Uuid, position: [f32; 3]) -> crate::ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(uuid);
        part.owner_id = owner;
        part.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.next_owner_mask = ferroan_types::PERM_MOVE | ferroan_types::PERM_TRANSFER;
        part.group_position = position;
        part.shape.pcode = 9;
        part.shape.scale = [1.0, 1.0, 1.0];
        part
    }

    /// The estate flags with CreateObjects: the owner rezzes, and a stranger
    /// holding transferable copy can duplicate.
    fn link_parcels(owner: Uuid) -> crate::parcels::ParcelMap {
        crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 6) | (1 << 13) | (1 << 27) | (1 << 29),
        )
    }

    fn link_test_frame(
        parcels: crate::parcels::ParcelMap,
        groups: Vec<crate::ObjectGroup>,
    ) -> TerrainFrame {
        TerrainFrame::with_object_settings(
            None,
            Some(parcels),
            Arc::new(groups),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap()
    }

    /// The 64-byte default bake `SetTextureEntries` converts onto: the default
    /// avatar texture, no faces, and the two unit floats a viewer's bake entry
    /// carries. `TextureEntry::from_bytes` accepts it, so it stands in for the
    /// look a logged-in viewer already has.
    fn default_bake() -> Vec<u8> {
        let mut out = vec![0u8; 64];
        out[..16].copy_from_slice(crate::set_appearance::DEFAULT_AVATAR_TEXTURE.as_bytes());
        let one = 1.0f32.to_le_bytes();
        out[22..26].copy_from_slice(&one);
        out[27..31].copy_from_slice(&one);
        out
    }

    /// The baked texture entry a viewer's bake pass sends as
    /// `AgentSetAppearance.TextureEntry`: faces 8..=11 carrying four ids.
    fn baked_entry() -> Vec<u8> {
        use ferroan_types::{TextureEntry, TextureFaceSet};
        let mut entry = TextureEntry::new(crate::set_appearance::DEFAULT_AVATAR_TEXTURE);
        let ids = [
            "aaaaaaaa-0000-4000-8000-000000000008",
            "aaaaaaaa-0000-4000-8000-000000000009",
            "aaaaaaaa-0000-4000-8000-00000000000a",
            "aaaaaaaa-0000-4000-8000-00000000000b",
        ];
        for (offset, id) in ids.iter().enumerate() {
            entry
                .apply_face(
                    8 + offset,
                    &TextureFaceSet {
                        texture_id: Some(id.parse().unwrap()),
                        ..TextureFaceSet::default()
                    },
                )
                .unwrap();
        }
        entry.to_bytes()
    }

    /// The appearance packets a feed holds for one agent, as looks.
    fn appearance_looks(feed: &ViewerFeed, agent: Uuid) -> Vec<Arc<AvatarLook>> {
        feed.take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                AvatarPacket::Appearance { agent: at, look } if at == agent => Some(look),
                _ => None,
            })
            .collect()
    }

    /// The appearance looks and the animation sets a feed holds for one agent,
    /// from a single drain: `take_avatar_packets` empties the feed, so asking
    /// for one kind after the other would only ever see the second.
    fn appearance_and_animations(
        feed: &ViewerFeed,
        agent: Uuid,
    ) -> (Vec<Arc<AvatarLook>>, Vec<Vec<Anim>>) {
        let mut looks = Vec::new();
        let mut animations = Vec::new();
        for packet in feed.take_avatar_packets(usize::MAX) {
            match packet {
                AvatarPacket::Appearance { agent: at, look } if at == agent => looks.push(look),
                AvatarPacket::Animations {
                    agent: at,
                    animations: set,
                } if at == agent => animations.push(set),
                _ => {}
            }
        }
        (looks, animations)
    }

    /// `AgentSetAppearance` through the frame. The baked texture entry lands on
    /// the look, the deferred broadcast carries it to every other open viewer at
    /// `APPEARANCE_SEND_DELAY` and to nobody else, and the deferred row write
    /// reaches the save channel at `APPEARANCE_SAVE_DELAY`. An injected clock
    /// drives both deadlines, so the test never waits on the wall clock.
    #[test]
    fn an_appearance_set_broadcasts_the_bake_and_defers_the_save() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(61);
        let watcher = Uuid::from_u128(62);
        arrive_in(&mut scene, root, [128.0, 128.0, 25.0]);
        let (root_feed, _) = open_viewer(&mut scene, root, true);
        let (watcher_feed, _) = open_viewer(&mut scene, watcher, true);
        // The root starts on the default bake so `SetTextureEntries` has a valid
        // entry to convert; the placeholder look would not parse.
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });

        let input = SetAppearanceInput {
            size: [0.45, 0.6, 1.95],
            visual_params: vec![9, 8, 7],
            texture_entry: baked_entry(),
        };
        let t0 = Instant::now();
        scene.set_appearance(root, input, t0);

        // The look now carries the converted bake (the default entry with the
        // four faces), the new visual parameters and the clamped height.
        let look = Arc::clone(&scene.viewers.get(&root).unwrap().link.look);
        assert_eq!(look.texture.len(), 136, "the converted bake entry");
        assert_ne!(look.texture, default_bake(), "the bake changed the entry");
        assert_eq!(look.visual_params, vec![9, 8, 7]);
        assert_eq!(look.height, 1.95);

        // Before the send deadline nothing is broadcast, to anyone, and no row
        // write is queued.
        scene.appearance_due(t0 + Duration::from_secs(1));
        assert!(appearance_looks(&root_feed, root).is_empty());
        assert!(appearance_looks(&watcher_feed, root).is_empty());
        assert!(save_rx.try_recv().is_err());

        // At the send deadline the bake reaches the watcher and nobody else: the
        // setter is not a recipient (`SendAppearanceToAllOtherAgents`).
        scene.appearance_due(t0 + APPEARANCE_SEND_DELAY);
        assert!(
            appearance_looks(&root_feed, root).is_empty(),
            "the setter is not a recipient"
        );
        let seen = appearance_looks(&watcher_feed, root);
        assert_eq!(seen.len(), 1, "one broadcast to the watcher");
        assert_eq!(seen[0].texture, look.texture);

        // The send and the row write are separate deadlines (2 s and 5 s), so the
        // write is still pending after the broadcast.
        assert!(save_rx.try_recv().is_err());

        // At the save deadline the deferred row write reaches the channel with
        // the look's values.
        scene.appearance_due(t0 + APPEARANCE_SAVE_DELAY);
        let job = save_rx.try_recv().expect("a save job");
        assert_eq!(job.agent, root);
        assert_eq!(job.visual_params, vec![9, 8, 7]);
        assert_eq!(job.height, 1.95);

        // Both instants have fired, so the entry is gone and a further tick is
        // quiet: no second broadcast and no second write.
        scene.appearance_due(t0 + APPEARANCE_SAVE_DELAY + Duration::from_secs(1));
        assert!(save_rx.try_recv().is_err());
        assert!(appearance_looks(&watcher_feed, root).is_empty());
    }

    /// `SendAppearance` (AvatarFactoryModule.cs 274-282) runs
    /// `SendAppearanceToAllOtherAgents()` and then `sp.Animator.SendAnimPack()`,
    /// so an observer and the setter each get one more packet than the
    /// appearance alone delivers. `ScenePresence.SendAnimPack` (4652-4665) has
    /// no self-skip — that is what `SendAnimPackToOthers` adds — so the setter
    /// receives the pack, and the parcel-hide rule applies to it as it does to
    /// the appearance. A child sends neither (`ScenePresenceAnimator.SendAnimPack`
    /// 854-868 returns on `IsChildAgent`).
    #[test]
    fn an_appearance_broadcast_carries_the_animation_pack_to_both_feeds() {
        let mut scene = bare_scene();
        let root = Uuid::from_u128(71);
        let watcher = Uuid::from_u128(72);
        arrive_in(&mut scene, root, [128.0, 128.0, 25.0]);
        let (root_feed, _root_open) = open_viewer(&mut scene, root, true);
        let (watcher_feed, _watcher_open) = open_viewer(&mut scene, watcher, true);
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });
        // A distinctive animation on the root, through the path a viewer's
        // `AgentAnimation` takes (`Body::viewer_animations`, motion.rs 386, which
        // refuses a child and owes a pack). Without it the animator holds only
        // its default set, and the payload comparison below reads the same
        // accessor `send_anim_pack` does, so it would pass for any
        // implementation that sent that set.
        let dance = Uuid::from_u128(0xd52);
        scene
            .presences
            .get_mut(&root)
            .unwrap()
            .body
            .viewer_animations(&[(dance, true)]);
        // Drain whatever the arrival and the seed put on the two feeds, so only
        // the packets under test are left to count.
        appearance_and_animations(&root_feed, root);
        appearance_and_animations(&watcher_feed, root);

        let t0 = Instant::now();
        scene.set_appearance(
            root,
            SetAppearanceInput {
                size: [0.45, 0.6, 1.95],
                visual_params: vec![9, 8, 7],
                texture_entry: baked_entry(),
            },
            t0,
        );
        let current = scene
            .presences
            .get(&root)
            .unwrap()
            .body
            .animator()
            .animations()
            .arrays();

        // A tick before the send deadline: neither feed holds a pack.
        scene.appearance_due(t0 + Duration::from_secs(1));
        let (root_looks, root_packs) = appearance_and_animations(&root_feed, root);
        let (watcher_looks, watcher_packs) = appearance_and_animations(&watcher_feed, root);
        assert!(root_looks.is_empty() && watcher_looks.is_empty());
        assert!(
            root_packs.is_empty() && watcher_packs.is_empty(),
            "no animation pack before the send deadline"
        );

        // At the send deadline the appearance goes to the watcher alone, and the
        // pack goes to the watcher and to the setter.
        scene.appearance_due(t0 + APPEARANCE_SEND_DELAY);
        let (root_looks, root_packs) = appearance_and_animations(&root_feed, root);
        let (watcher_looks, watcher_packs) = appearance_and_animations(&watcher_feed, root);
        assert!(
            root_looks.is_empty(),
            "the setter is not an appearance recipient"
        );
        assert_eq!(watcher_looks.len(), 1, "one appearance to the watcher");
        assert_eq!(
            root_packs.len(),
            1,
            "SendAnimPack reaches the setter, which SendAppearanceToAllOtherAgents does not"
        );
        assert_eq!(
            watcher_packs.len(),
            1,
            "SendAnimPack reaches the observer too"
        );
        assert_eq!(
            root_packs[0], current,
            "the pack carries the root's current set"
        );
        assert_eq!(watcher_packs[0], current);
        // The set the pack carries is not the animator's default: it holds the
        // seeded animation, and the equality above is against a set with
        // content, so an implementation that sent an empty or stale pack fails
        // here rather than passing on a default set.
        assert_eq!(
            root_packs[0].len(),
            2,
            "the default and the seeded animation"
        );
        assert_eq!(
            root_packs[0][1].animation, dance,
            "the pack carries the seeded animation"
        );
        assert_eq!(
            root_packs[0][1].object_id,
            Uuid::nil(),
            "a viewer's start names no object"
        );
    }

    /// `SaveAppearance`'s authoritative write barrier (AvatarFactoryModule.cs
    /// 902-912): a child presence's row is never written from this region, and
    /// the guard has to be at the fire, not only at the queue. A root edits its
    /// look and hops away inside the 5 s window, so it is a child here when the
    /// timer fires; C# writes nothing, and Ferroan would write this region's
    /// copy of the visual parameters and height over whatever the destination
    /// region now owns. `a_child_queues_no_save_and_broadcasts_nothing` covers
    /// only the queue-time guard.
    #[test]
    fn a_root_that_became_a_child_writes_no_row_when_the_timer_fires() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(77);
        let watcher = Uuid::from_u128(78);
        arrive_in(&mut scene, root, [128.0, 128.0, 25.0]);
        let (_root_feed, _root_open) = open_viewer(&mut scene, root, true);
        let (watcher_feed, _watcher_open) = open_viewer(&mut scene, watcher, true);
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });
        let t0 = Instant::now();
        scene.set_appearance(
            root,
            SetAppearanceInput {
                size: [0.45, 0.6, 1.95],
                visual_params: vec![9, 8, 7],
                texture_entry: Vec::new(),
            },
            t0,
        );
        assert!(
            scene
                .appearance
                .get(&root)
                .is_some_and(|timing| timing.save.is_some()),
            "a root arms the save deadline"
        );
        // The hop away: the same agent is a child agent now.
        scene.presences.get_mut(&root).unwrap().body.set_child(true);

        scene.appearance_due(t0 + APPEARANCE_SAVE_DELAY);
        assert!(
            save_rx.try_recv().is_err(),
            "the write barrier refuses a child's row"
        );
        assert!(
            appearance_looks(&watcher_feed, root).is_empty(),
            "and a child broadcasts nothing either"
        );
    }

    /// `FlushAppearanceSaveOnClose` (144) skips a child on removal, after its
    /// `TryRemove` has taken the pending entry — so a child's pending row write
    /// is dropped, and the timing entry still goes with the presence. This is
    /// the removal path, which reaches `queue_save` from the other side of the
    /// timer's.
    #[test]
    fn a_child_departure_flushes_no_row_write() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(79);
        let other = Uuid::from_u128(80);
        seated_root(&mut scene, root, other);
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });
        let t0 = Instant::now();
        scene.set_appearance(
            root,
            SetAppearanceInput {
                size: [0.45, 0.6, 1.95],
                visual_params: vec![9, 8, 7],
                texture_entry: Vec::new(),
            },
            t0,
        );
        assert!(
            scene
                .appearance
                .get(&root)
                .is_some_and(|timing| timing.save.is_some()),
            "a root arms the save deadline"
        );
        scene.presences.get_mut(&root).unwrap().body.set_child(true);

        // `Request::Remove` raises the flush while the presence is still in the
        // graph, so the child state is what `queue_save` reads.
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Remove {
                agent: root,
                owner: None,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert!(
            save_rx.try_recv().is_err(),
            "a child's pending write is dropped, not written"
        );
        assert!(scene.appearance.is_empty(), "the timing entry went with it");
    }

    /// An appearance that changes nothing still broadcasts (`QueueAppearanceSend`
    /// runs whatever changed) but queues no row write (`QueueAppearanceSave`'s
    /// guard), so the save channel stays empty past both deadlines.
    #[test]
    fn an_unchanged_appearance_broadcasts_without_a_save() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(63);
        let watcher = Uuid::from_u128(64);
        arrive_in(&mut scene, root, [128.0, 128.0, 25.0]);
        let (_root_feed, _) = open_viewer(&mut scene, root, true);
        let (watcher_feed, _) = open_viewer(&mut scene, watcher, true);
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });
        // The same default bake, the same parameters and the same height: the
        // look does not change, so only the broadcast is due.
        let input = SetAppearanceInput {
            size: [0.45, 0.6, 1.9],
            visual_params: vec![1, 2, 3],
            texture_entry: default_bake(),
        };
        let t0 = Instant::now();
        scene.set_appearance(root, input, t0);
        scene.appearance_due(t0 + APPEARANCE_SEND_DELAY);
        assert_eq!(
            appearance_looks(&watcher_feed, root).len(),
            1,
            "the broadcast is queued whatever changed"
        );
        scene.appearance_due(t0 + APPEARANCE_SAVE_DELAY);
        assert!(
            save_rx.try_recv().is_err(),
            "an unchanged appearance writes no row"
        );
    }

    /// The viewer-bakes fixture's `set_appearance` section, as
    /// `tools/viewer-bakes-oracle` recorded it from the pinned C#
    /// (`cargo xtask viewer-bakes generate`): the entry a viewer's bake pass
    /// sends, the pinned `AvatarAppearance.SetTextureEntries` conversion of
    /// it, and the two `AgentSetAppearance` datagrams.
    fn set_appearance_case() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/viewer-bakes/cases.json");
        let text = std::fs::read_to_string(path).unwrap();
        serde_json::from_str::<serde_json::Value>(&text).unwrap()["set_appearance"].clone()
    }

    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect()
    }

    /// A seated root and watcher, on the placeholder look `open_viewer`
    /// seeds — two bytes the decoder reads as an empty texture entry, not as
    /// a default bake.
    fn seated_root(
        scene: &mut Scene,
        root: Uuid,
        watcher: Uuid,
    ) -> (Arc<ViewerFeed>, Arc<ViewerFeed>) {
        arrive_in(scene, root, [128.0, 128.0, 25.0]);
        let (root_feed, _) = open_viewer(scene, root, true);
        let (watcher_feed, _) = open_viewer(scene, watcher, true);
        (root_feed, watcher_feed)
    }

    /// The Ferroan bound on the deferred row writes (`region.appearance-saves`):
    /// the cap's jobs ride out, the next `queue_save` is refused and reported
    /// through ferroan-diag at the documented limit, and the refused job is
    /// dropped — the channel holds exactly the cap. C#'s `m_savequeue` is an
    /// unbounded `ConcurrentDictionary`; the look keeps the change either way,
    /// so a later edit queues it again.
    #[test]
    fn a_full_appearance_save_queue_refuses_and_reports() {
        let _limits = crate::parcels::limits_lock();
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(65);
        let watcher = Uuid::from_u128(68);
        seated_root(&mut scene, root, watcher);
        let before = crate::parcels::limit_hits("region.appearance-saves", "refuse");
        for _ in 0..APPEARANCE_SAVE_JOBS {
            scene.queue_save(root);
        }
        // The next job arrives at the full channel: refused, reported through
        // ferroan-diag at the documented limit with the route named, and
        // dropped — the channel still holds exactly the cap.
        scene.queue_save(root);
        assert!(
            crate::parcels::limit_hits("region.appearance-saves", "refuse") > before,
            "the refusal is counted"
        );
        let readout = ferroan_diag::render();
        assert!(
            readout.contains(&format!(
                "limit region.appearance-saves hard refuse configured={APPEARANCE_SAVE_JOBS}"
            )),
            "the readout carries the documented limit\n{readout}"
        );
        assert!(
            readout.contains("route=appearance-saves"),
            "the readout names the route\n{readout}"
        );
        let mut queued = 0;
        while save_rx.try_recv().is_ok() {
            queued += 1;
        }
        assert_eq!(
            queued, APPEARANCE_SAVE_JOBS,
            "the refused job was dropped and the channel holds the cap"
        );
    }

    /// The look's stored bytes that cannot be read are not a refusal: C#'s
    /// current entry is a live `TextureEntry` and the closest state to
    /// unreadable stored bytes is the default entry a presence has before its
    /// first bake, so a valid incoming bake converts onto it — the recorded
    /// `GetBakesBytes` — and still queues the row write.
    #[test]
    fn an_unreadable_look_still_takes_a_valid_bake() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(66);
        let watcher = Uuid::from_u128(69);
        let (_root_feed, watcher_feed) = seated_root(&mut scene, root, watcher);
        let case = set_appearance_case();
        // A stored look whose bytes the decoder refuses: the recorded wire
        // entry, truncated. The placeholder look `open_viewer` seeds is not
        // that case — two bytes read as an empty entry, which the conversion
        // takes like the default.
        let mut broken = unhex(case["incoming_hex"].as_str().unwrap());
        broken.truncate(broken.len() / 2);
        assert!(ferroan_types::TextureEntry::from_bytes(&broken).is_err());
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: broken,
            height: 1.9,
            hover: 0.0,
        });

        let input = SetAppearanceInput {
            size: [0.45, 0.6, 1.95],
            visual_params: vec![9, 8, 7],
            texture_entry: unhex(case["incoming_hex"].as_str().unwrap()),
        };
        let t0 = Instant::now();
        scene.set_appearance(root, input, t0);

        // The bake landed: the recorded `GetBakesBytes` of the conversion,
        // with the new parameters and height.
        let look = Arc::clone(&scene.viewers.get(&root).unwrap().link.look);
        assert_eq!(
            look.texture
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
            case["bakes_hex"].as_str().unwrap(),
            "the valid bake converts onto the default entry, not dropped"
        );
        assert_eq!(look.visual_params, vec![9, 8, 7]);
        assert_eq!(look.height, 1.95);

        scene.appearance_due(t0 + APPEARANCE_SEND_DELAY);
        let seen = appearance_looks(&watcher_feed, root);
        assert_eq!(seen.len(), 1, "the broadcast carries the bake");
        assert_eq!(seen[0].texture.len(), 136);

        scene.appearance_due(t0 + APPEARANCE_SAVE_DELAY);
        let job = save_rx.try_recv().expect("the change queues the row write");
        assert_eq!(job.agent, root);
        assert_eq!(job.visual_params, vec![9, 8, 7]);
        assert_eq!(job.height, 1.95);
    }

    /// An incoming entry the decoder refuses skips the whole update: C# parses
    /// the packet's entry in the circuit handler and a refusal throws out of
    /// the handler before `OnSetAppearance`, so no visual parameter, no size
    /// and no deferred broadcast or row write happens — only the log line.
    #[test]
    fn a_refused_texture_entry_skips_the_whole_update() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(67);
        let watcher = Uuid::from_u128(70);
        let (_root_feed, watcher_feed) = seated_root(&mut scene, root, watcher);
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });

        // The recorded wire entry, truncated: a valid length prefix and
        // bitfield, then an early end — `TextureEntry::from_bytes` refuses it.
        let case = set_appearance_case();
        let mut broken = unhex(case["incoming_hex"].as_str().unwrap());
        broken.truncate(broken.len() / 2);
        let input = SetAppearanceInput {
            size: [0.45, 0.6, 2.5],
            visual_params: vec![9, 8, 7],
            texture_entry: broken,
        };
        let t0 = Instant::now();
        scene.set_appearance(root, input, t0);

        // Nothing was applied: the look keeps the stored bytes, the old
        // parameters and the old height.
        let look = Arc::clone(&scene.viewers.get(&root).unwrap().link.look);
        assert_eq!(look.texture, default_bake());
        assert_eq!(look.visual_params, vec![1, 2, 3]);
        assert_eq!(look.height, 1.9);

        // And nothing was queued: past both deadlines there is no broadcast
        // and no row write.
        scene.appearance_due(t0 + APPEARANCE_SEND_DELAY);
        assert!(
            appearance_looks(&watcher_feed, root).is_empty(),
            "a refused entry queues no broadcast"
        );
        scene.appearance_due(t0 + APPEARANCE_SAVE_DELAY);
        assert!(
            save_rx.try_recv().is_err(),
            "a refused entry queues no save"
        );
        assert!(scene.appearance.is_empty(), "no timing entry was made");
    }

    /// `AgentSetAppearance` through the frame's public path: the circuit's
    /// post becomes `Inbound::Appearance`, the frame thread applies it, the
    /// deferred broadcast reaches the other viewer at `APPEARANCE_SEND_DELAY`
    /// and the deferred row write reaches the save inbox at
    /// `APPEARANCE_SAVE_DELAY`. The payload is the fixture's recorded wire
    /// entry and the recorded `GetBakesBytes` pins what the broadcast carries,
    /// so the whole path runs on bytes the pinned C# produced. The deadlines
    /// are the shipped constants, so the test waits on the wall clock the way
    /// the frame's own timer does.
    #[test]
    fn a_frame_set_appearance_reaches_the_feed_and_the_save_worker() {
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![]), None).unwrap();
        let root = Uuid::from_u128(71);
        let watcher = Uuid::from_u128(72);
        let (root_local, root_feed, _root_seeds) = attach(&frame, root);
        let (_watcher_local, watcher_feed, _watcher_seeds) = attach(&frame, watcher);
        assert_ne!(root_local, 0);
        // The arrival makes the presence a root (`arrive_at_rest`); a login
        // pose alone keeps the `ScenePresence` constructor's child state, and
        // a child broadcasts nothing and queues no save.
        frame
            .arrive(root, pose_at([128.0, 128.0, 25.0]), EAST)
            .unwrap()
            .blocking_wait()
            .unwrap();
        // The arrival itself announces the avatar (`SendViewTo`), and that
        // packet lands a moment after the arrival's own reply, so a single
        // drain right after `blocking_wait` can miss it. Wait for both feeds
        // to go quiet instead: the deferred broadcast under test cannot fire
        // before `set_appearance` is sent, so a quiet window far below
        // `APPEARANCE_SEND_DELAY` drains the announcement and nothing else.
        let quiet_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let moved = !appearance_looks(&watcher_feed, root).is_empty()
                || !appearance_looks(&root_feed, root).is_empty();
            if !moved {
                std::thread::sleep(Duration::from_millis(200));
                if appearance_looks(&watcher_feed, root).is_empty()
                    && appearance_looks(&root_feed, root).is_empty()
                {
                    break;
                }
            }
            assert!(
                Instant::now() < quiet_deadline,
                "the arrival announcement never settled"
            );
        }

        let case = set_appearance_case();
        let input = SetAppearanceInput {
            size: [0.45, 0.6, 1.95],
            visual_params: vec![9, 8, 7],
            texture_entry: unhex(case["incoming_hex"].as_str().unwrap()),
        };
        frame.set_appearance(root, input).unwrap();
        let mut inbox = frame.appearance_inbox().expect("the save inbox");

        // The broadcast: the watcher's feed carries the recorded bake at the
        // send deadline, and the setter hears nothing.
        let deadline = Instant::now() + Duration::from_secs(10);
        let seen = loop {
            let seen = appearance_looks(&watcher_feed, root);
            if !seen.is_empty() {
                break seen;
            }
            assert!(
                Instant::now() < deadline,
                "the broadcast did not reach the watcher"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0]
                .texture
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
            case["bakes_hex"].as_str().unwrap(),
            "the broadcast carries the recorded bake bytes"
        );
        assert!(
            appearance_looks(&root_feed, root).is_empty(),
            "the setter is not a recipient"
        );

        // The row write: the save inbox carries the look's values at the save
        // deadline.
        let deadline = Instant::now() + Duration::from_secs(10);
        let job = loop {
            match inbox.try_recv() {
                Ok(job) => break job,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    panic!("the save channel closed before the job arrived")
                }
                Err(_) => {
                    assert!(
                        Instant::now() < deadline,
                        "the save job did not reach the inbox"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        };
        assert_eq!(job.agent, root);
        assert_eq!(job.visual_params, vec![9, 8, 7]);
        assert_eq!(job.height, 1.95);
    }

    /// `FlushAppearanceSaveOnClose` (132), raised by `Request::Remove` while
    /// the presence is still here: a pending row write is made now, ahead of
    /// the save deadline, and a presence with nothing pending flushes nothing.
    #[test]
    fn a_departure_flushes_a_pending_row_write() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let root = Uuid::from_u128(73);
        let other = Uuid::from_u128(74);
        seated_root(&mut scene, root, other);
        scene.viewers.get_mut(&root).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Root".to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });
        // A parameters-only edit: `changed`, so the save deadline is armed and
        // the flush below has something pending to make.
        let t0 = Instant::now();
        scene.set_appearance(
            root,
            SetAppearanceInput {
                size: [0.45, 0.6, 1.95],
                visual_params: vec![9, 8, 7],
                texture_entry: Vec::new(),
            },
            t0,
        );
        assert!(
            scene
                .appearance
                .get(&root)
                .is_some_and(|timing| timing.save.is_some())
        );

        // The presence that never changed departs: nothing is written.
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Remove {
                agent: other,
                owner: None,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        assert!(
            save_rx.try_recv().is_err(),
            "a departure with no pending write queues nothing"
        );

        // The pending write is made now, well before its deadline: the job
        // carries the departing look's values.
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Remove {
                agent: root,
                owner: None,
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        let job = save_rx
            .try_recv()
            .expect("the departure flushed the pending write");
        assert_eq!(job.agent, root);
        assert_eq!(job.visual_params, vec![9, 8, 7]);
        assert_eq!(job.height, 1.95);
        assert!(scene.appearance.is_empty(), "the timing entry went with it");
        assert!(!scene.viewers.contains_key(&root));
    }

    /// A child agent queues no save and broadcasts nothing: `set_appearance`
    /// arms the send deadline for every changed look but the save deadline only
    /// for a root (`QueueAppearanceSave`'s `m_isChildAgent` guard), and
    /// `broadcast_appearance` returns for a child before its deadline fires
    /// (`SendAppearanceToAllOtherAgents` offers a child to nobody). The watcher
    /// sits where a root's watcher sits in the broadcast test, so removing
    /// either guard fails this test rather than passing vacuously.
    #[test]
    fn a_child_queues_no_save_and_broadcasts_nothing() {
        let mut scene = bare_scene();
        let (save_tx, mut save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        let child = Uuid::from_u128(75);
        let watcher = Uuid::from_u128(76);
        // The child: a login pose and the `ScenePresence` constructor's child
        // state, made explicit.
        let (reply, _answer) = oneshot::channel();
        assert!(answer(
            Request::Pose {
                agent: child,
                pose: pose_at([128.0, 128.0, 25.0]),
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            no_physics(),
        ));
        scene
            .presences
            .get_mut(&child)
            .unwrap()
            .body
            .set_child(true);
        let (_child_feed, _child_open) = open_viewer(&mut scene, child, true);
        let (watcher_feed, _watcher_open) = open_viewer(&mut scene, watcher, true);
        scene.viewers.get_mut(&child).unwrap().link.look = Arc::new(AvatarLook {
            first_name: "Child".to_owned(),
            last_name: "Agent".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: default_bake(),
            height: 1.9,
            hover: 0.0,
        });
        // A changed look: the parameters differ, so `changed` holds and only
        // the child guards can stop the save and the broadcast.
        let t0 = Instant::now();
        scene.set_appearance(
            child,
            SetAppearanceInput {
                size: [0.45, 0.6, 1.95],
                visual_params: vec![9, 8, 7],
                texture_entry: Vec::new(),
            },
            t0,
        );
        assert!(
            scene
                .appearance
                .get(&child)
                .is_some_and(|timing| timing.send.is_some()),
            "the send deadline is armed for the child"
        );
        assert!(
            scene
                .appearance
                .get(&child)
                .is_some_and(|timing| timing.save.is_none()),
            "the child arms no save deadline"
        );
        scene.appearance_due(t0 + APPEARANCE_SEND_DELAY);
        assert!(
            appearance_looks(&watcher_feed, child).is_empty(),
            "a child broadcasts nothing"
        );
        scene.appearance_due(t0 + APPEARANCE_SAVE_DELAY);
        assert!(save_rx.try_recv().is_err(), "a child queues no save");
    }

    /// A closed queue drops the job with its own log line and no limit refusal:
    /// the region with no avatar service URI takes the save receiver at
    /// startup, so `queue_save` meets the `Closed` arm, which logs the drop the
    /// way `region.take-jobs`'s closed arm logs its own and borrows no limit id
    /// — as the `region.appearance-saves` LIMITS row names. A regression to the
    /// full-queue refusal would report refusals for writes nothing performs.
    #[test]
    fn a_closed_queue_drops_the_job_with_its_own_line() {
        let _limits = crate::parcels::limits_lock();
        let mut scene = bare_scene();
        let (save_tx, save_rx) = appearance_channel();
        scene.save_tx = Some(save_tx);
        drop(save_rx);
        let root = Uuid::from_u128(77);
        let watcher = Uuid::from_u128(78);
        seated_root(&mut scene, root, watcher);
        assert!(
            scene.save_tx.as_ref().is_some_and(|tx| tx.is_closed()),
            "the channel is closed with the worker gone"
        );
        let before = crate::parcels::limit_hits("region.appearance-saves", "refuse");
        scene.queue_save(root);
        assert_eq!(
            crate::parcels::limit_hits("region.appearance-saves", "refuse"),
            before,
            "a closed queue drops the job without borrowing the limit row"
        );
    }
    /// The seeded two-part linksets of the riderless crossing capture
    /// (`fixtures/object-cross`): `count` linksets, root `i` at
    /// (130 + 4·i, 128, 40) with child offset (1, 2, 0.5), owned by
    /// `owner`. Group 0 is the single-capture layout.
    fn crossing_frames(owner: Uuid, count: usize, die_at_edge: bool) -> TerrainFrame {
        let part = |id: u128, link_num: i32, x: f32| {
            let mut part = crate::xml::blank_part();
            part.uuid = Uuid::from_u128(id);
            part.owner_id = owner;
            part.last_owner_id = owner;
            part.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
            part.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
            part.group_position = [x, 128.0, 40.0];
            part.shape.pcode = 9;
            part.shape.scale = [1.0, 1.0, 1.0];
            part.link_num = link_num;
            part
        };
        let groups = (0..count)
            .map(|i| {
                let x = 130.0 + 4.0 * i as f32;
                let mut root = part(0x6500 + 2 * i as u128, 1, x);
                root.die_at_edge = die_at_edge;
                let mut child = part(0x6501 + 2 * i as u128, 2, x);
                child.offset = [1.0, 2.0, 0.5];
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![root, child],
                }
            })
            .collect();
        TerrainFrame::with_object_settings(
            None,
            None,
            Arc::new(groups),
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            default_jolt_config().unwrap(),
        )
        .unwrap()
    }

    /// One drain pass: the full updates as `(local id, queue flags)` pairs and
    /// the killed ids. Everything else the pass drops.
    fn wire_fulls_and_kills(feed: &ViewerFeed) -> (Vec<(u32, u32)>, Vec<u32>) {
        let mut batch: (Vec<(u32, u32)>, Vec<u32>) = (Vec::new(), Vec::new());
        feed.drain_pass(
            false,
            &mut batch,
            |_: &(Vec<(u32, u32)>, Vec<u32>), _| true,
            |batch, update| match update {
                ViewerUpdate::Full { part, queued, .. } => {
                    batch.0.push((part.local_id, queued.flags))
                }
                ViewerUpdate::Kill { local_id } => batch.1.push(local_id),
                _ => {}
            },
        );
        batch
    }

    /// Wait until the drain holds at least `expected` full updates and return
    /// them, with no kill among them.
    fn wait_fulls(feed: &ViewerFeed, expected: usize) -> Vec<(u32, u32)> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (fulls, kills) = wire_fulls_and_kills(feed);
            assert!(kills.is_empty(), "a kill arrived: {kills:?}");
            if fulls.len() >= expected {
                return fulls;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the operation did not queue its updates"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn crossing_frame(owner: Uuid, die_at_edge: bool) -> TerrainFrame {
        crossing_frames(owner, 1, die_at_edge)
    }

    /// The `region.cross-jobs` refusal counter is process-global, so the
    /// bound test (which refuses once) and the closed-queue test (which
    /// asserts no report) take this lock in turn.
    static CROSS_JOBS_METRICS: Mutex<()> = Mutex::new(());

    fn refuse_count(snapshot: &str, limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
        snapshot
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    fn wait_cross_job(
        frame: &TerrainFrame,
        inbox: &mut crate::crossing::CrossInbox,
    ) -> crate::crossing::CrossJob {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let _ = frames(frame);
            if let Some(job) = inbox.try_recv() {
                return job;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no crossing was handed on"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The full updates one link operation offers, as sorted local ids.
    fn sorted_full_ids(fulls: &[(u32, u32)]) -> Vec<u32> {
        let mut ids: Vec<u32> = fulls.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids
    }

    /// Two solo groups link over the runtime layer: the merged structure, the
    /// numbering and the absorbed transforms, the sale the collection resets,
    /// the metadata the merge keeps, a full update per part — the animations
    /// bit on the absorbed root under the mesh root — the root's properties to
    /// the linking client only, and no kill for either viewer.
    #[test]
    fn linking_two_groups_merges_them_over_the_runtime_layer() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(90);
        let observer = Uuid::from_u128(91);
        let mut parent = link_part(11, owner, [120.0, 128.0, 30.0]);
        // The mesh-flags entry on the parent root makes the merge schedule the
        // animations word for a child that carries animations.
        parent.shape.extra_params = vec![1, 0x70, 0, 4, 0, 0, 0, 1, 0, 0, 0];
        let mut child = link_part(12, owner, [130.0, 128.0, 30.0]);
        child.animations = Some(Vec::new());
        // The sale the collection resets before the merge.
        child.sale_type = 2;
        child.sale_price = 777;
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::from_u128(0xA1),
                    rez_parameter: Some("param".to_owned()),
                    parts: vec![parent],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        let (_observer_id, observer_feed, _) = attach(&frame, observer);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        login(&frame, observer, pose_at([126.0, 128.0, 25.0]));
        let parent_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        // `SendInitialData` never runs here — no handshake reply, no seeds —
        // so the operations' offers are all the queues hold. Clear anything
        // the logins themselves left.
        let _ = wire_fulls_and_kills(&owner_feed);
        let _ = wire_fulls_and_kills(&observer_feed);

        frame.object_link(owner, parent_id, vec![child_id]).unwrap();
        wait_frames(&frame, 2);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![parent_id, child_id])
        });

        // The merged structure: the parent's root, the child absorbed under it.
        let facts = frame.objects.describe(child_id).expect("child facts");
        assert_eq!(facts.root_local_id, parent_id);
        assert!(!facts.is_root);
        let live = frame.objects.live_linkset(parent_id).expect("live linkset");
        assert_eq!(live.children.len(), 1);
        assert_eq!(live.children[0].local_id, child_id);
        assert_eq!(frame.objects.live_prim_count(), 2);
        // The merge keeps the parent's inventory metadata.
        assert_eq!(
            frame.objects.group_meta(parent_id),
            (Uuid::from_u128(0xA1), Some("param".to_owned()))
        );

        // The numbering and the absorbed transforms: C# numbers a merged root
        // 1 and the first absorbed root 2; the absorbed root takes the
        // parent's group position and frame, keeping its world pose.
        let root_part = frame.objects.view(parent_id).expect("root").part;
        let child_part = frame.objects.view(child_id).expect("child").part;
        assert_eq!(root_part.link_num, 1);
        assert_eq!(child_part.link_num, 2);
        assert_eq!(child_part.parent_id, parent_id);
        assert_eq!(child_part.group_position, [120.0, 128.0, 30.0]);
        assert_eq!(child_part.offset, [10.0, 0.0, 0.0]);
        // The collection reset the child's sale before the merge.
        assert_eq!(child_part.sale_type, 0);
        assert_eq!(child_part.sale_price, 10);

        // A full update per viewer, the animations bit on the absorbed root
        // that carries animations under the mesh root and none on the parent.
        let owner_offers = wait_fulls(&owner_feed, 2);
        assert_eq!(sorted_full_ids(&owner_offers), vec![parent_id, child_id]);
        let child_flags = owner_offers
            .iter()
            .find(|(id, _)| *id == child_id)
            .map(|(_, flags)| *flags)
            .expect("the absorbed root's update");
        assert_ne!(child_flags & crate::ANIMATIONS, 0);
        let parent_flags = owner_offers
            .iter()
            .find(|(id, _)| *id == parent_id)
            .map(|(_, flags)| *flags)
            .expect("the root's update");
        assert_eq!(parent_flags & crate::ANIMATIONS, 0);
        let observer_offers = wait_fulls(&observer_feed, 2);
        assert_eq!(sorted_full_ids(&observer_offers), vec![parent_id, child_id]);
        // No kill leaves the group for either viewer.
        let (_, owner_kills) = wire_fulls_and_kills(&owner_feed);
        let (_, observer_kills) = wire_fulls_and_kills(&observer_feed);
        assert!(owner_kills.is_empty());
        assert!(observer_kills.is_empty());
        // The linking client gets the merged root's properties; the observer
        // gets none.
        assert_eq!(owner_feed.drain_properties(1_000).objects.len(), 1);
        assert_eq!(observer_feed.drain_properties(1_000).objects.len(), 0);
    }

    /// An edit on one runtime-linkset member revises the whole linkset: the
    /// position edit reaches `apply_change`, whose `gather_edit` resolves the
    /// member through the runtime set's link order root first and hands back
    /// `EditBack::Linkset`; `store_edit`'s arm rebuilds every member's block
    /// with the live members' flags, so each wire CRC steps by one, the child's
    /// included, and `stamp_changed` restarts the linkset's root clock rather
    /// than the edited member's. The wire carries the edited member's terse
    /// update at the edited position.
    #[test]
    fn editing_a_runtime_linkset_member_revises_the_whole_linkset() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(94);
        let parent = link_part(31, owner, [120.0, 128.0, 30.0]);
        let child = link_part(32, owner, [130.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![parent],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let parent_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        // `SendInitialData` never runs here, so the operations' offers are all
        // the queues hold. Clear anything the logins and the link left.
        let _ = wire_fulls_and_kills(&owner_feed);
        frame.object_link(owner, parent_id, vec![child_id]).unwrap();
        wait_frames(&frame, 2);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![parent_id, child_id])
        });
        let _ = wire_fulls_and_kills(&owner_feed);
        let crc = |id: u32| {
            let view = frame.objects.view(id).expect("the member is viewable");
            match &*view.update {
                Ok(update) => update.wire_crc(),
                Err(err) => panic!("the member's update is an error: {err:?}"),
            }
        };
        let root_crc = crc(parent_id);
        let child_crc = crc(child_id);
        let ticks_before = frame.objects.changed_ticks_for_test(parent_id);

        // A position edit on a linkset child lands on the child's offset from
        // the root, not on a group position of its own.
        let moved = [11.0, 0.0, 0.0];
        frame
            .object_change(owner, vec![prim_edit(child_id, 1, moved)])
            .unwrap();
        wait_until(&frame, |frame| {
            frame.objects.view(child_id).unwrap().part.offset == moved
        });
        // The part changes before the offers; one answered request waits them out.
        let _ = frames(&frame);

        // The whole linkset was revised: every member's wire CRC stepped by
        // one, and the linkset's root carries the restarted clock.
        assert_eq!(
            crc(parent_id),
            root_crc.wrapping_add(1),
            "the root's block was revised"
        );
        assert_eq!(
            crc(child_id),
            child_crc.wrapping_add(1),
            "the edited member's block was revised"
        );
        assert!(
            frame.objects.changed_ticks_for_test(parent_id) > ticks_before,
            "the linkset root's clock restarted"
        );
        // The wire carries the edited member's update at its new pose.
        let owner_move = prim_terses(&owner_feed);
        assert_eq!(owner_move.len(), 1);
        assert_eq!(terse_position(&owner_move[0]), moved);
    }

    /// A deeded parent refuses the link before the lock: the children are never
    /// collected, nothing schedules, and the linking client still gets the
    /// root's properties.
    #[test]
    fn a_deeded_parent_refuses_the_link_and_still_answers_the_client() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(90);
        // The deeded root: owner and group are the same id, the agent's own.
        let mut deeded = link_part(11, owner, [120.0, 128.0, 30.0]);
        deeded.group_id = owner;
        let child = link_part(12, owner, [130.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![deeded],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let deeded_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);

        frame.object_link(owner, deeded_id, vec![child_id]).unwrap();
        wait_frames(&frame, 2);

        // The refusal commits the parent as it came in and leaves the child
        // admitted and untouched.
        assert_eq!(frame.objects.runtime_ids(), vec![deeded_id]);
        let facts = frame.objects.describe(child_id).expect("child facts");
        assert_eq!(facts.root_local_id, child_id);
        assert!(facts.is_root);
        let (fulls, kills) = wire_fulls_and_kills(&owner_feed);
        assert!(
            fulls.is_empty(),
            "the deeded refusal scheduled nothing: {fulls:?}"
        );
        assert!(kills.is_empty());
        assert_eq!(owner_feed.drain_properties(1_000).objects.len(), 1);
    }

    /// The frame collects every listed child's owner before any check: two
    /// children of different owners refuse the whole operation, and the
    /// administrator rule lets the permission gate pass so the owner gate is
    /// the one that answers.
    #[test]
    fn a_link_of_two_owners_refuses_before_any_check() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(90);
        let stranger = Uuid::from_u128(91);
        let admin = Uuid::from_u128(92);
        let parent = link_part(11, owner, [120.0, 128.0, 30.0]);
        let first_child = link_part(12, owner, [126.0, 128.0, 30.0]);
        let second_child = link_part(13, stranger, [132.0, 128.0, 30.0]);
        let parcels = link_parcels(owner);
        parcels.set_administrator(Arc::new(move |agent: Uuid| agent == admin));
        let frame = link_test_frame(
            parcels,
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![parent],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![first_child],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![second_child],
                },
            ],
        );
        let (_admin_id, admin_feed, _) = attach(&frame, admin);
        login(&frame, admin, pose_at([128.0, 128.0, 25.0]));
        let parent_id = frame.stored_groups()[0].parts[0].local_id;
        let first_id = frame.stored_groups()[1].parts[0].local_id;
        let second_id = frame.stored_groups()[2].parts[0].local_id;
        let _ = wire_fulls_and_kills(&admin_feed);

        frame
            .object_link(admin, parent_id, vec![first_id, second_id])
            .unwrap();
        wait_frames(&frame, 2);

        // Nothing committed, nothing scheduled, no properties, no kills: the
        // three groups stay admitted exactly as they came in.
        assert!(frame.objects.runtime_ids().is_empty());
        assert!(frame.objects.view(parent_id).is_some());
        assert!(frame.objects.view(first_id).is_some());
        assert!(frame.objects.view(second_id).is_some());
        let (fulls, kills) = wire_fulls_and_kills(&admin_feed);
        assert!(
            fulls.is_empty(),
            "the owner refusal scheduled nothing: {fulls:?}"
        );
        assert!(kills.is_empty());
        assert_eq!(admin_feed.drain_properties(1_000).objects.len(), 0);
    }

    /// A link then a child delink round trip: the delinked part leaves on its
    /// world pose with the old root's last owner and rezzer, the remainder
    /// keeps the group's metadata and renumbers to a solo root, and the new
    /// group starts without metadata. No properties and no kill leave the
    /// operation.
    #[test]
    fn delinking_a_child_leaves_solos_with_the_old_roots_identity() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(90);
        let last_owner = Uuid::from_u128(0x111);
        let rezzer = Uuid::from_u128(0x222);
        let mut root = link_part(11, owner, [120.0, 128.0, 30.0]);
        root.last_owner_id = last_owner;
        root.rezzer_id = rezzer;
        root.creation_date = 12_345;
        let mut child = link_part(12, owner, [130.0, 128.0, 30.0]);
        child.creation_date = 7_777;
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::from_u128(0xC1),
                    rez_parameter: Some("group param".to_owned()),
                    parts: vec![root],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let root_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);

        // Link the two, then delink the child back out.
        frame.object_link(owner, root_id, vec![child_id]).unwrap();
        wait_frames(&frame, 2);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![root_id, child_id])
        });
        assert_eq!(wait_fulls(&owner_feed, 2).len(), 2);
        // The link answers the linking client with the merged root's
        // properties; the delink after it answers with none.
        assert_eq!(owner_feed.drain_properties(1_000).objects.len(), 1);

        frame.object_delink(owner, vec![child_id]).unwrap();
        wait_frames(&frame, 2);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![child_id])
        });

        // Both parts are runtime solos now.
        let mut runtime = frame.objects.runtime_ids();
        runtime.sort_unstable();
        assert_eq!(runtime, vec![root_id, child_id]);
        assert!(frame.objects.describe(child_id).expect("child").is_root);
        assert!(frame.objects.describe(root_id).expect("root").is_root);
        assert_eq!(frame.objects.live_prim_count(), 2);

        // The delinked part leaves on its world pose: its group position is
        // where it stood, its offset and parent clear, the old root's last
        // owner and rezzer come with it, and it keeps its own creation date
        // (C# carries the old root's `Rezzed`, which Ferroan does not model,
        // docs/found/Q71.md).
        let delinked = frame.objects.view(child_id).expect("delinked").part;
        assert_eq!(delinked.group_position, [130.0, 128.0, 30.0]);
        assert_eq!(delinked.offset, [0.0, 0.0, 0.0]);
        assert_eq!(delinked.parent_id, 0);
        assert_eq!(delinked.link_num, 0);
        assert_eq!(delinked.last_owner_id, last_owner);
        assert_eq!(delinked.rezzer_id, rezzer);
        assert_eq!(delinked.creation_date, 7_777);
        // The remainder renumbers its root to a solo and keeps the group's
        // metadata; the new group starts without any.
        let remainder = frame.objects.view(root_id).expect("remainder").part;
        assert_eq!(remainder.link_num, 0);
        assert_eq!(remainder.group_position, [120.0, 128.0, 30.0]);
        assert_eq!(
            frame.objects.group_meta(root_id),
            (Uuid::from_u128(0xC1), Some("group param".to_owned()))
        );
        assert_eq!(frame.objects.group_meta(child_id), (Uuid::nil(), None));

        // A full update per solo, no properties, no kills.
        let offers = wait_fulls(&owner_feed, 2);
        assert_eq!(sorted_full_ids(&offers), vec![root_id, child_id]);
        let (_, kills) = wire_fulls_and_kills(&owner_feed);
        assert!(kills.is_empty());
        assert_eq!(owner_feed.drain_properties(1_000).objects.len(), 0);
    }

    /// A duplicate builds a distinct group beside an unchanged source: a fresh
    /// uuid and local id at the offset position, the sale copied rather than
    /// reset, the root's masks trimmed at the copy, and the source part
    /// byte-for-byte what it was. `CreateSelected` selects the copy's root;
    /// the plain duplicate leaves it unselected.
    #[test]
    fn duplicate_builds_a_distinct_group_beside_an_unchanged_source() {
        use crate::rez::CREATE_SELECTED;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(90);
        let mut source = link_part(11, owner, [120.0, 128.0, 30.0]);
        // A base mask wider than the copy trims to shows the trim.
        source.base_mask = u32::MAX;
        source.sale_type = 2;
        source.sale_price = 500;
        let frame = link_test_frame(
            link_parcels(owner),
            vec![crate::ObjectGroup {
                from_item_id: Uuid::from_u128(0xD1),
                rez_parameter: Some("dup param".to_owned()),
                parts: vec![source],
            }],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let source_id = frame.stored_groups()[0].parts[0].local_id;
        let source_before = frame.objects.view(source_id).expect("source").part;
        let _ = wire_fulls_and_kills(&owner_feed);

        frame
            .object_duplicate(owner, Uuid::nil(), [3.0, 0.0, 0.0], 0, vec![source_id])
            .unwrap();
        frame
            .object_duplicate(
                owner,
                Uuid::nil(),
                [-3.0, 0.0, 0.0],
                CREATE_SELECTED,
                vec![source_id],
            )
            .unwrap();
        wait_frames(&frame, 3);

        // Two runtime copies beside the admitted source.
        let mut runtime = frame.objects.runtime_ids();
        runtime.sort_unstable();
        assert_eq!(runtime.len(), 2);
        assert!(!runtime.contains(&source_id));
        let plain_id = *runtime
            .iter()
            .find(|id| {
                frame
                    .objects
                    .view(**id)
                    .is_some_and(|view| view.part.group_position == [123.0, 128.0, 30.0])
            })
            .expect("the plain copy");
        let selected_id = *runtime
            .iter()
            .find(|id| {
                frame
                    .objects
                    .view(**id)
                    .is_some_and(|view| view.part.group_position == [117.0, 128.0, 30.0])
            })
            .expect("the selected copy");

        // The plain copy: distinct from the source, at the offset, with the
        // duplicating agent as its rezzer, sale and creation date copied, and
        // the root's masks trimmed at the copy. The agent owns the source, so
        // no re-own and no propagation touch the copy — the pin records the
        // same (fixtures/link, duplicate-own-solo).
        let copy = frame.objects.view(plain_id).expect("copy").part;
        let before = frame.objects.view(source_id).expect("source").part;
        assert_ne!(copy.uuid, before.uuid);
        assert_ne!(copy.local_id, before.local_id);
        assert_eq!(copy.group_position, [123.0, 128.0, 30.0]);
        assert_eq!(copy.owner_id, owner);
        assert_eq!(copy.rezzer_id, owner);
        assert_eq!(copy.creation_date, before.creation_date);
        assert_eq!(copy.sale_type, 2);
        assert_eq!(copy.sale_price, 500);
        // `TrimPermissions` on the copied root: the wide base mask keeps only
        // what a user-exposed copy may carry.
        assert_eq!(copy.base_mask, ferroan_types::PERM_ALL_AND_EXPORT);
        assert_eq!(copy.owner_mask, ferroan_types::PERM_ALL_AND_EXPORT);
        assert_eq!(copy.group_mask, 0);
        assert_eq!(copy.link_num, 0);
        assert_eq!(copy.parent_id, 0);
        assert_eq!(copy.velocity, [0.0, 0.0, 0.0]);
        // The metadata the memberwise clone leaves: the copy inherits the
        // source group's.
        assert_eq!(
            frame.objects.group_meta(plain_id),
            (Uuid::from_u128(0xD1), Some("dup param".to_owned()))
        );

        // The source is unchanged, byte for byte.
        let source_now = frame.objects.view(source_id).expect("source").part;
        assert_eq!(*source_now, *source_before);

        // `CreateSelected` selects the copy's root; the plain copy stays
        // unselected.
        assert!(frame.objects.group_selected_for_test(selected_id));
        assert!(!frame.objects.group_selected_for_test(plain_id));

        // One full update per copy, no properties, no kills.
        let offers = wait_fulls(&owner_feed, 2);
        assert_eq!(sorted_full_ids(&offers), vec![plain_id, selected_id]);
        let (_, kills) = wire_fulls_and_kills(&owner_feed);
        assert!(kills.is_empty());
        assert_eq!(owner_feed.drain_properties(1_000).objects.len(), 0);
    }

    /// The region bound counts the copy's whole prim list: a two-prim group
    /// duplicates only when the room holds both prims. At or below the edge
    /// the request copies nothing and reports `region.objects` once per
    /// refusal; at the exact room the whole group lands. The pin's duplicate
    /// path has no capacity check; this is Ferroan's bound (D42).
    #[test]
    fn a_duplicate_at_the_bound_copies_nothing_and_reports() {
        use crate::objects::MAX_REGION_OBJECTS;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(92);
        let mut root = link_part(21, owner, [120.0, 128.0, 30.0]);
        root.link_num = 1;
        let mut child = link_part(22, owner, [130.0, 128.0, 30.0]);
        child.link_num = 2;
        child.offset = [10.0, 0.0, 0.0];
        let frame = link_test_frame(
            link_parcels(owner),
            vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let source_id = frame.stored_groups()[0].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);
        let kept = frame.objects.live_prim_count();
        assert_eq!(kept, 2);

        // No room at all: the copy is refused before any local id is drawn.
        frame.objects.set_object_cap(kept);
        let before = crate::parcels::limit_hits("region.objects", "refuse");
        frame
            .object_duplicate(owner, Uuid::nil(), [3.0, 0.0, 0.0], 0, vec![source_id])
            .unwrap();
        wait_frames(&frame, 3);
        assert!(frame.objects.runtime_ids().is_empty());
        let refused = crate::parcels::limit_hits("region.objects", "refuse");
        assert!(refused > before);

        // One prim of room still cannot take the two-prim copy.
        frame.objects.set_object_cap(kept + 1);
        frame
            .object_duplicate(owner, Uuid::nil(), [3.0, 0.0, 0.0], 0, vec![source_id])
            .unwrap();
        wait_frames(&frame, 3);
        assert!(frame.objects.runtime_ids().is_empty());
        let refused_again = crate::parcels::limit_hits("region.objects", "refuse");
        assert!(refused_again > refused);

        // The exact room takes the whole group, and reports nothing new.
        frame.objects.set_object_cap(kept + 2);
        frame
            .object_duplicate(owner, Uuid::nil(), [3.0, 0.0, 0.0], 0, vec![source_id])
            .unwrap();
        wait_frames(&frame, 3);
        assert_eq!(frame.objects.runtime_ids().len(), 2);
        // The copies count once each beside the admitted group: the tally
        // scans the runtime side and reads the admitted side through the
        // local-id map, so a runtime-only prim is never a shadow (Q71).
        assert_eq!(frame.objects.live_prim_count(), 4);
        assert_eq!(
            crate::parcels::limit_hits("region.objects", "refuse"),
            refused_again
        );
        frame.objects.set_object_cap(MAX_REGION_OBJECTS);
    }

    /// One packet naming two groups counts each copy against the updated
    /// total: the first copy takes the last prim of the room, and the second
    /// is refused and reported with the kept count one prim over the cap.
    #[test]
    fn a_duplicate_packet_counts_each_copy_against_the_updated_bound() {
        use crate::objects::MAX_REGION_OBJECTS;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(93);
        let first = link_part(31, owner, [120.0, 128.0, 30.0]);
        let second = link_part(32, owner, [124.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![first],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![second],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let first_id = frame.stored_groups()[0].parts[0].local_id;
        let second_id = frame.stored_groups()[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);
        let kept = frame.objects.live_prim_count();
        assert_eq!(kept, 2);

        // Room for exactly one of the two copies.
        frame.objects.set_object_cap(kept + 1);
        let before = crate::parcels::limit_hits("region.objects", "refuse");
        frame
            .object_duplicate(
                owner,
                Uuid::nil(),
                [3.0, 0.0, 0.0],
                0,
                vec![first_id, second_id],
            )
            .unwrap();
        wait_frames(&frame, 3);
        let runtime = frame.objects.runtime_ids();
        assert_eq!(runtime.len(), 1);
        // The survivor is the first source's copy: its root sits at the first
        // position plus the offset, not the second's.
        let survivor = frame.objects.view(runtime[0]).expect("copy").part;
        assert_eq!(survivor.group_position, [123.0, 128.0, 30.0]);
        assert!(crate::parcels::limit_hits("region.objects", "refuse") > before);
        frame.objects.set_object_cap(MAX_REGION_OBJECTS);
    }

    /// A packet naming a linkset member and its root, plus a solo, copies
    /// per named id from one clone per root: the bound spends once per
    /// admitted copy, and the second copy from the cached source is complete
    /// and at its own offset — the plan reads the source, never owns it (Q71).
    #[test]
    fn a_repeated_root_in_a_duplicate_packet_copies_per_id() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(99);
        let mut pair_root = link_part(61, owner, [120.0, 128.0, 30.0]);
        pair_root.link_num = 1;
        let mut pair_child = link_part(62, owner, [130.0, 128.0, 30.0]);
        pair_child.link_num = 2;
        pair_child.offset = [10.0, 0.0, 0.0];
        let solo = link_part(63, owner, [140.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![pair_root, pair_child],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![solo],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let stored = frame.stored_groups();
        let pair_id = stored[0].parts[0].local_id;
        let member_id = stored[0].parts[1].local_id;
        let solo_id = stored[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);
        let kept = frame.objects.live_prim_count();
        assert_eq!(kept, 3);

        // Room for all three copies — the cap sits exactly at the total: two
        // pair copies of two prims and one solo.
        frame.objects.set_object_cap(kept + 5);
        frame
            .object_duplicate(
                owner,
                Uuid::nil(),
                [3.0, 0.0, 0.0],
                0,
                vec![member_id, solo_id, pair_id],
            )
            .unwrap();
        wait_frames(&frame, 3);

        let runtime = frame.objects.runtime_ids();
        assert_eq!(runtime.len(), 5);
        let at = |position: [f32; 3]| {
            runtime
                .iter()
                .filter(|id| {
                    frame.objects.view(**id).expect("copy").part.group_position == position
                })
                .count()
        };
        // The two pair-copy roots sit at the offset and the solo copy at its
        // own; each pair copy carries its member under its own root at the
        // source offset — the second copy from the cached source is whole.
        assert_eq!(at([123.0, 128.0, 30.0]), 2);
        assert_eq!(at([143.0, 128.0, 30.0]), 1);
        for id in &runtime {
            let part = frame.objects.view(*id).expect("copy").part;
            if part.offset == [10.0, 0.0, 0.0] {
                let parent = frame.objects.view(part.parent_id).expect("parent").part;
                assert_eq!(parent.group_position, [123.0, 128.0, 30.0]);
            }
        }
        assert_eq!(
            runtime
                .iter()
                .filter(|id| frame.objects.view(**id).expect("copy").part.offset
                    == [10.0, 0.0, 0.0])
                .count(),
            2
        );
    }

    /// A refused child link reports through the diagnostics as the bound
    /// asks: the `region.linkset-prims` refusal counter steps, and the child
    /// stays solo beside the untouched parent (Q71).
    #[test]
    fn a_refused_link_reports_the_linkset_bound() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(98);
        let parent = link_part(41, owner, [120.0, 128.0, 30.0]);
        let child = link_part(42, owner, [130.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![parent],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let parent_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);

        // Two solo parts: a capacity of one leaves no room for the pair.
        frame.objects.set_linkset_capacity(1);
        let before = crate::parcels::limit_hits("region.linkset-prims", "refuse");
        frame.object_link(owner, parent_id, vec![child_id]).unwrap();
        wait_frames(&frame, 3);

        let refused = crate::parcels::limit_hits("region.linkset-prims", "refuse");
        assert!(refused > before);
        // The child stays solo: it never merged into the parent.
        let (_, root) = frame.objects.parts_of(child_id).expect("child survives");
        assert_eq!(root.local_id, child_id);
    }

    /// The parcel tally follows the merge: the two admitted solos count in
    /// their parcel while the shadow set is empty, and after the link the
    /// shadowed admitted groups count nothing and the runtime linkset counts
    /// once at its root with its member count. Four would be the double count
    /// the shadow skip prevents; one the member count the runtime tally would
    /// miss (Q71).
    #[test]
    fn the_parcel_tally_counts_a_runtime_linkset_once() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(94);
        let root = link_part(41, owner, [120.0, 128.0, 30.0]);
        let child = link_part(42, owner, [130.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![root],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![child],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let root_id = frame.stored_groups()[0].parts[0].local_id;
        let child_id = frame.stored_groups()[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);
        let sent = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let sink = Arc::clone(&sent);
        frame
            .set_parcel_sender(Arc::new(move |_agent, bytes| {
                sink.lock().unwrap().push(bytes.to_vec());
            }))
            .unwrap()
            .blocking_wait()
            .unwrap();

        // The test parcel covers the region, so the request box lands on it.
        let ask = || {
            sent.lock().unwrap().clear();
            frame
                .parcel_request(
                    owner,
                    crate::parcels::PropertiesRequest {
                        west: 118.0,
                        south: 126.0,
                        east: 134.0,
                        north: 130.0,
                        sequence_id: 1,
                        snap_selection: false,
                    },
                )
                .unwrap()
                .blocking_wait()
                .unwrap();
            String::from_utf8(sent.lock().unwrap().last().unwrap().clone()).unwrap()
        };

        // Both admitted solos count while nothing is shadowed.
        let before = ask();
        assert!(
            before.contains("<key>OwnerPrims</key><integer>2</integer>"),
            "{before}"
        );

        frame.object_link(owner, root_id, vec![child_id]).unwrap();
        wait_frames(&frame, 3);
        wait_until(&frame, |frame| {
            frame.objects.group_local_ids(child_id) == Some(vec![root_id, child_id])
        });

        // The merged group counts once at its root with its two prims.
        let after = ask();
        assert!(
            after.contains("<key>OwnerPrims</key><integer>2</integer>"),
            "{after}"
        );
    }

    /// A stranger holding transferable copy duplicates into their own object:
    /// `SetOwner` re-owns the copy and keeps the source owner as the last
    /// owner, the folded rez group stays nil, and the next-owner masks apply.
    /// A source without the copy bit refuses silently and copies nothing.
    #[test]
    fn a_stranger_duplicate_reowns_the_copy_and_a_no_copy_source_refuses() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(90);
        let stranger = Uuid::from_u128(91);
        let mut copyable = link_part(11, owner, [120.0, 128.0, 30.0]);
        // The everyone mask gives the stranger copy and transfer.
        copyable.everyone_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        let mut sealed = link_part(12, owner, [130.0, 128.0, 30.0]);
        // Transfer without copy: the stranger cannot duplicate it.
        sealed.everyone_mask = ferroan_types::PERM_MOVE | ferroan_types::PERM_TRANSFER;
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![copyable],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![sealed],
                },
            ],
        );
        let (_stranger_id, stranger_feed, _) = attach(&frame, stranger);
        login(&frame, stranger, pose_at([128.0, 128.0, 25.0]));
        let copyable_id = frame.stored_groups()[0].parts[0].local_id;
        let sealed_id = frame.stored_groups()[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&stranger_feed);

        frame
            .object_duplicate(
                stranger,
                Uuid::nil(),
                [3.0, 0.0, 0.0],
                0,
                vec![copyable_id, sealed_id],
            )
            .unwrap();
        wait_frames(&frame, 3);

        // Only the copyable source duplicated; the sealed one refused silently.
        let runtime = frame.objects.runtime_ids();
        assert_eq!(runtime.len(), 1);
        let copy_id = runtime[0];
        assert_ne!(copy_id, copyable_id);
        assert_ne!(copy_id, sealed_id);
        let copy = frame.objects.view(copy_id).expect("copy").part;
        assert_eq!(copy.owner_id, stranger);
        assert_eq!(copy.last_owner_id, owner);
        assert_eq!(copy.group_id, Uuid::nil());
        assert_eq!(
            copy.owner_mask,
            ferroan_types::PERM_MOVE | ferroan_types::PERM_TRANSFER
        );
        assert_eq!(copy.group_position, [123.0, 128.0, 30.0]);
        // The sealed source stays admitted and untouched.
        assert!(frame.objects.view(sealed_id).is_some());
        assert_eq!(frame.objects.live_prim_count(), 3);

        // The copy's full update, no alert for the refusal, no kills.
        let offers = wait_fulls(&stranger_feed, 1);
        assert_eq!(sorted_full_ids(&offers), vec![copy_id]);
        let (_, kills) = wire_fulls_and_kills(&stranger_feed);
        assert!(kills.is_empty());
        assert!(alert_texts(&stranger_feed).is_empty());
    }

    /// The packet's group folds through the membership cache as the client's
    /// `IsGroupMember` does (`LLClientView.cs` 9732): a group the duplicating
    /// agent belongs to reaches the copy's re-own, and one it does not belong
    /// to folds to the zero uuid (Q71).
    #[test]
    fn a_duplicate_folds_the_packet_group_through_the_membership_cache() {
        use crate::client_flags::OBJECT_MANIPULATE;

        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(95);
        let stranger = Uuid::from_u128(96);
        let member_group = Uuid::from_u128(0xA1);
        let foreign_group = Uuid::from_u128(0xB2);
        let mut copyable = link_part(51, owner, [120.0, 128.0, 30.0]);
        // The everyone mask gives the stranger copy and transfer.
        copyable.everyone_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        let frame = link_test_frame(
            link_parcels(owner),
            vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![copyable],
            }],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        let (_stranger_id, stranger_feed, _) = attach(&frame, stranger);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        login(&frame, stranger, pose_at([120.0, 128.0, 25.0]));
        let source_id = frame.stored_groups()[0].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);
        let _ = wire_fulls_and_kills(&stranger_feed);
        let mut rights = DeleteRights::default();
        rights.groups.insert(member_group, OBJECT_MANIPULATE);
        frame.set_delete_rights(stranger, rights).unwrap();

        // The member group reaches the copy; the foreign group folds away.
        frame
            .object_duplicate(stranger, member_group, [3.0, 0.0, 0.0], 0, vec![source_id])
            .unwrap();
        frame
            .object_duplicate(
                stranger,
                foreign_group,
                [-3.0, 0.0, 0.0],
                0,
                vec![source_id],
            )
            .unwrap();
        wait_frames(&frame, 3);

        let mut runtime = frame.objects.runtime_ids();
        runtime.sort_unstable();
        assert_eq!(runtime.len(), 2);
        let kept = *runtime
            .iter()
            .find(|id| {
                frame
                    .objects
                    .view(**id)
                    .is_some_and(|view| view.part.group_position == [123.0, 128.0, 30.0])
            })
            .expect("the member-group copy");
        let folded = *runtime
            .iter()
            .find(|id| {
                frame
                    .objects
                    .view(**id)
                    .is_some_and(|view| view.part.group_position == [117.0, 128.0, 30.0])
            })
            .expect("the foreign-group copy");
        assert_eq!(
            frame.objects.view(kept).expect("part").part.group_id,
            member_group
        );
        assert_eq!(
            frame.objects.view(folded).expect("part").part.group_id,
            Uuid::nil()
        );
    }

    /// A duplicate of a linked pair copies the whole linkset: the copy is a
    /// distinct runtime linkset at the offset, the source linkset untouched
    /// part for part.
    #[test]
    fn duplicating_a_linkset_copies_the_whole_group() {
        let _limits = crate::parcels::limits_lock();
        let owner = Uuid::from_u128(90);
        let first = link_part(11, owner, [120.0, 128.0, 30.0]);
        let second = link_part(12, owner, [130.0, 128.0, 30.0]);
        let frame = link_test_frame(
            link_parcels(owner),
            vec![
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![first],
                },
                crate::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![second],
                },
            ],
        );
        let (_owner_id, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([128.0, 128.0, 25.0]));
        let first_id = frame.stored_groups()[0].parts[0].local_id;
        let second_id = frame.stored_groups()[1].parts[0].local_id;
        let _ = wire_fulls_and_kills(&owner_feed);

        // Link the pair, then duplicate the linked set.
        frame.object_link(owner, first_id, vec![second_id]).unwrap();
        wait_frames(&frame, 2);
        let source_root = frame.objects.view(first_id).expect("root").part;
        let source_child = frame.objects.view(second_id).expect("child").part;
        assert_eq!(wait_fulls(&owner_feed, 2).len(), 2);
        assert_eq!(owner_feed.drain_properties(1_000).objects.len(), 1);

        frame
            .object_duplicate(owner, Uuid::nil(), [0.0, 4.0, 0.0], 0, vec![first_id])
            .unwrap();
        wait_frames(&frame, 3);

        // Four runtime parts: the source linkset and the copy beside it.
        let mut runtime = frame.objects.runtime_ids();
        runtime.sort_unstable();
        assert_eq!(runtime.len(), 4);
        let copy_root = runtime
            .iter()
            .copied()
            .find(|id| {
                frame.objects.view(*id).is_some_and(|view| {
                    view.part.parent_id == 0 && view.part.group_position == [120.0, 132.0, 30.0]
                })
            })
            .expect("the copy's root");
        assert_ne!(copy_root, first_id);
        let live = frame.objects.live_linkset(copy_root).expect("copy linkset");
        assert_eq!(live.children.len(), 1);
        let copy_child = live.children[0].local_id;
        assert_ne!(copy_child, second_id);

        // The copy's transforms: the root at the offset, the child under it
        // keeping the source's relative pose, the numbering the merge left.
        assert_eq!(live.root.link_num, 1);
        assert_ne!(live.root.uuid, source_root.uuid);
        assert_eq!(live.children[0].link_num, 2);
        assert_eq!(live.children[0].parent_id, copy_root);
        assert_eq!(live.children[0].offset, [10.0, 0.0, 0.0]);
        assert_eq!(live.children[0].group_position, [120.0, 128.0, 30.0]);

        // The committed wire blocks carry the copy's own numbering: each part's
        // block is built fresh and revised onto the copy's root, so the child's
        // block's parent is the copy's root and the root's block has parent 0 —
        // never the part's own id.
        let block_parent = |id: u32| {
            let view = frame.objects.view(id).expect("the copy's view");
            match &*view.update {
                Ok(update) => update.wire_parent_id(),
                Err(err) => panic!("the committed block for {id}: {err:?}"),
            }
        };
        assert_eq!(
            block_parent(copy_root),
            0,
            "the copy's root block has parent 0"
        );
        assert_eq!(
            block_parent(copy_child),
            copy_root,
            "the copy's child block names the copy's root"
        );

        // The source linkset is untouched, part for part.
        assert_eq!(
            *frame.objects.view(first_id).expect("root").part,
            *source_root
        );
        assert_eq!(
            *frame.objects.view(second_id).expect("child").part,
            *source_child
        );
        let source_live = frame.objects.live_linkset(first_id).expect("source live");
        assert_eq!(source_live.children.len(), 1);

        // One full update per copy part, no properties, no kills.
        let offers = wait_fulls(&owner_feed, 2);
        let mut offered = sorted_full_ids(&offers);
        offered.sort_unstable();
        let mut expected = vec![copy_root, copy_child];
        expected.sort_unstable();
        assert_eq!(offered, expected);
        let (_, kills) = wire_fulls_and_kills(&owner_feed);
        assert!(kills.is_empty());
        assert_eq!(owner_feed.drain_properties(1_000).objects.len(), 0);
    }

    // ------------------------------------------------------- link fixture

    /// Replay every case in [fixtures/link](../../../fixtures/link/README.md):
    /// rebuild the recorded world at the frame, run the recorded operation
    /// through the same inbound the viewer's packet raises, and compare the
    /// resulting groups, parts and wire to what the pin recorded.
    ///
    /// Not compared: the per-part crc, the update word and the rezzed date.
    /// Ferroan schedules offers and blocks rather than per-part words,
    /// accounts crc differently, and models no rezzed date
    /// (docs/found/Q71.md); the fixture records all three as evidence. The
    /// duplicated-child listing that throws `ArgumentException` at the pin
    /// replays as ferroan's documented dedupe — whose result equals the state
    /// the pin left behind — and the properties reply the pin's throw aborted
    /// lands where the pin left none.
    #[test]
    fn the_link_fixture_matches_pin10() {
        let text = include_str!("../../../fixtures/link/cases.json");
        let recorded = include_str!("../../../fixtures/link/digest.txt").trim();
        assert_eq!(
            link_fixture_sha256(text.as_bytes()),
            recorded,
            "the link fixture digest changed: regenerate with cargo xtask link generate"
        );
        let cases: serde_json::Value = serde_json::from_str(text).expect("the link fixture parses");
        let cases = cases.as_array().expect("the link fixture is an array");
        assert_eq!(cases.len(), 32, "the link fixture case count");
        for case in cases {
            replay_link_case(case);
        }
    }

    fn link_fixture_sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// One case: the world rebuild, the operation, the waits, then the scene
    /// and the wire against the recording.
    fn replay_link_case(case: &serde_json::Value) {
        let name = case["name"].as_str().unwrap_or("?").to_owned();
        let world = &case["world"];
        let mut agents: HashMap<String, Uuid> = HashMap::new();
        for key in ["owner", "stranger", "deed", "third", "group_g", "region"] {
            agents.insert(
                key.to_owned(),
                Uuid::parse_str(
                    world["agents"][key]
                        .as_str()
                        .unwrap_or_else(|| panic!("{name}: agent {key}")),
                )
                .expect("a fixture uuid"),
            );
        }
        let owner = agents["owner"];
        let stranger = agents["stranger"];

        // The parcel: the fixture owner's, with CreateObjects only when the
        // world says so.
        let mut flags = 1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29);
        if world["land_create_objects"].as_bool().unwrap_or(false) {
            flags |= 1 << 6;
        }
        let parcels = crate::parcels::ParcelMap::test_cover(owner, flags);

        // The groups: every part carries its root's group position — the way
        // the C# getter reports a child — and the world delta from the root
        // as its offset, the way the fixture world builds one.
        let mut groups = Vec::new();
        let mut part_names: Vec<(String, Uuid)> = Vec::new();
        for spec in world["groups"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: world groups"))
        {
            let parts = spec["parts"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: group parts"));
            let root_position = link_fixture_vec(&parts[0]["position"]);
            let mut built = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                let part =
                    link_fixture_part(part, root_position, &agents, world, index, parts.len());
                part_names.push((part.name.clone(), part.uuid));
                built.push(part);
            }
            groups.push(crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: built,
            });
        }
        let frame = link_test_frame(parcels, groups);
        let capacity = world["linkset_capacity"].as_u64().unwrap_or(0);
        if capacity > 0 {
            frame.set_linkset_capacity(capacity as u32);
        }

        // The two viewers, and the group powers the fixture's permissions
        // module grants the owner.
        let (_owner_id, owner_feed, _owner_seeds) = attach(&frame, owner);
        let (_stranger_id, stranger_feed, _stranger_seeds) = attach(&frame, stranger);
        login(&frame, owner, pose_at([132.0, 64.0, 25.0]));
        login(&frame, stranger, pose_at([136.0, 64.0, 25.0]));
        let mut rights = DeleteRights::default();
        rights
            .groups
            .insert(agents["group_g"], crate::client_flags::OBJECT_MANIPULATE);
        frame.set_delete_rights(owner, rights).unwrap();

        // `SendInitialData` never runs here; clear whatever the logins left so
        // the queues hold the operation only, the way the pin's setup clears.
        let _ = wire_fulls_and_kills(&owner_feed);
        let _ = wire_fulls_and_kills(&stranger_feed);
        let _ = owner_feed.drain_properties(10_000);
        let _ = stranger_feed.drain_properties(10_000);

        // The fixture uuid to the ferroan local id, and the part name to it.
        let mut build_local_of: HashMap<Uuid, u32> = HashMap::new();
        let mut fixture_uuids: HashSet<Uuid> = HashSet::new();
        for group in frame.stored_groups().iter() {
            for part in &group.parts {
                build_local_of.insert(part.uuid, part.local_id);
                fixture_uuids.insert(part.uuid);
            }
        }
        let name_local: HashMap<&str, u32> = part_names
            .iter()
            .map(|(part_name, uuid)| {
                (
                    part_name.as_str(),
                    *build_local_of
                        .get(uuid)
                        .unwrap_or_else(|| panic!("{name}: {part_name} was not admitted")),
                )
            })
            .collect();

        // The operation, resolved through the fixture's part names.
        let input = &case["input"];
        let agent = *agents
            .get(
                input["agent"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: agent")),
            )
            .unwrap_or_else(|| panic!("{name}: an unknown agent"));
        let resolve = |value: &serde_json::Value| -> u32 {
            match value.as_str() {
                Some(part_name) => *name_local
                    .get(part_name)
                    .unwrap_or_else(|| panic!("{name}: part {part_name}")),
                None => value
                    .as_u64()
                    .unwrap_or_else(|| panic!("{name}: a part name or a local id"))
                    as u32,
            }
        };
        let resolve_list = |value: &serde_json::Value| -> Vec<u32> {
            value
                .as_array()
                .unwrap_or_else(|| panic!("{name}: a list"))
                .iter()
                .map(resolve)
                .collect()
        };
        match input["op"].as_str().unwrap_or_else(|| panic!("{name}: op")) {
            "link" => frame
                .object_link(
                    agent,
                    resolve(&input["parent"]),
                    resolve_list(&input["children"]),
                )
                .unwrap(),
            "delink" => frame
                .object_delink(agent, resolve_list(&input["locals"]))
                .unwrap(),
            "duplicate" => {
                let group = match input["group"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: group"))
                {
                    "zero" => Uuid::nil(),
                    other => panic!("{name}: group {other}"),
                };
                frame
                    .object_duplicate(
                        agent,
                        group,
                        link_fixture_vec(&input["offset"]),
                        input["flags"].as_u64().unwrap_or(0) as u32,
                        vec![resolve(&input["local"])],
                    )
                    .unwrap();
            }
            other => panic!("{name}: op {other}"),
        }
        // The pin's one throwing case: the duplicated child listing. The pin
        // collected the child group twice and its second `LinkToGroup` threw
        // on the duplicate map key — after repositioning the absorbed root
        // through the group-position getter, which had already become the
        // parent's, so the fixture records that part's offset zeroed. Ferroan
        // dedupes by root and merges once; the replay compares that part
        // against the single-merge transform (docs/found/Q71.md).
        let artifact = case["threw"].as_str().map(|_| {
            let child_name = input["children"][0].as_str().expect("a child name");
            let parent_name = input["parent"].as_str().expect("a parent name");
            let world_part = |part_name: &str| {
                world["groups"]
                    .as_array()
                    .expect("world groups")
                    .iter()
                    .flat_map(|group| group["parts"].as_array().expect("parts"))
                    .find(|part| part["name"].as_str() == Some(part_name))
                    .unwrap_or_else(|| panic!("{name}: world part {part_name}"))
            };
            let child_position = link_fixture_vec(&world_part(child_name)["position"]);
            let parent_position = link_fixture_vec(&world_part(parent_name)["position"]);
            let delta = [
                child_position[0] - parent_position[0],
                child_position[1] - parent_position[1],
                child_position[2] - parent_position[2],
            ];
            let uuid = Uuid::parse_str(world_part(child_name)["uuid"].as_str().expect("a uuid"))
                .expect("a fixture uuid");
            (uuid, delta)
        });
        wait_frames(&frame, 3);

        // Every fixture part stays live; a duplicate adds its copy.
        let fixture_groups = case["scene"]["groups"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: scene groups"));
        let live: u64 = fixture_groups
            .iter()
            .map(|group| group["members"].as_array().expect("members").len() as u64)
            .sum();
        wait_until(&frame, |frame| frame.objects.live_prim_count() == live);

        let mut ferroan_local_of: HashMap<u32, u32> = HashMap::new();
        compare_link_scene(
            &frame,
            &name,
            fixture_groups,
            &build_local_of,
            &fixture_uuids,
            artifact.as_ref(),
            &mut ferroan_local_of,
        );
        // The pin's throw aborted the properties reply to the operating agent;
        // ferroan's dedupe completes the operation, so that one client holds
        // the reply the pin left out (docs/found/Q71.md).
        let threw_reply_client = case["threw"]
            .as_str()
            .map(|_| if agent == owner { "owner" } else { "stranger" });
        let wire_clients = case["wire"]["clients"].as_array().expect("wire clients");
        compare_link_wire(
            &name,
            wire_clients,
            &owner_feed,
            &stranger_feed,
            &ferroan_local_of,
            threw_reply_client,
        );
    }

    /// The scene: every fixture group matched to a ferroan group, then every
    /// part compared field by field.
    fn compare_link_scene(
        frame: &TerrainFrame,
        name: &str,
        fixture_groups: &[serde_json::Value],
        build_local_of: &HashMap<Uuid, u32>,
        fixture_uuids: &HashSet<Uuid>,
        artifact: Option<&(Uuid, [f32; 3])>,
        ferroan_local_of: &mut HashMap<u32, u32>,
    ) {
        // Ferroan's live groups: every true root among the runtime ids and the
        // admitted roots.
        let mut candidates: Vec<u32> = frame.objects.runtime_ids();
        for group in frame.stored_groups().iter() {
            if let Some(first) = group.parts.first() {
                candidates.push(first.local_id);
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        let mut ferroan_groups: Vec<(u32, Vec<u32>)> = Vec::new();
        for root in candidates {
            let Some(facts) = frame.objects.describe(root) else {
                continue;
            };
            if facts.root_local_id != root || !facts.is_root {
                continue;
            }
            ferroan_groups.push((
                root,
                frame
                    .objects
                    .group_local_ids(root)
                    .unwrap_or_else(|| vec![root]),
            ));
        }

        let mut taken = vec![false; ferroan_groups.len()];
        for group in fixture_groups {
            let members = group["members"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: members"));
            assert_eq!(
                members.len(),
                group["prims"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{name}: prims")) as usize,
                "{name}: a group whose prim count disagrees with its members"
            );
            let root_uuid = members[0]["uuid"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: a member uuid"));
            let counterpart = if root_uuid.starts_with("gen:") {
                // A generated group: the ferroan group whose root is not a
                // fixture part and whose position is the recording's.
                let position = link_fixture_vec(&group["position"]);
                let matches: Vec<usize> = ferroan_groups
                    .iter()
                    .enumerate()
                    .filter(|(index, (root, _))| {
                        !taken[*index]
                            && frame.objects.view(*root).is_some_and(|view| {
                                !fixture_uuids.contains(&view.part.uuid)
                                    && link_fixture_near3(view.part.group_position, position)
                            })
                    })
                    .map(|(index, _)| index)
                    .collect();
                assert_eq!(matches.len(), 1, "{name}: generated groups in the scene");
                matches[0]
            } else {
                let uuid = Uuid::parse_str(root_uuid).expect("a fixture uuid");
                let build_local = *build_local_of
                    .get(&uuid)
                    .unwrap_or_else(|| panic!("{name}: fixture group root {root_uuid}"));
                let root = frame
                    .objects
                    .describe(build_local)
                    .map(|facts| facts.root_local_id)
                    .unwrap_or(build_local);
                let Some(index) = ferroan_groups
                    .iter()
                    .enumerate()
                    .find(|(index, (candidate, _))| !taken[*index] && *candidate == root)
                    .map(|(index, _)| index)
                else {
                    let label = group["name"].as_str().unwrap_or("generated");
                    panic!("{name}: no ferroan group for {label}");
                };
                index
            };
            taken[counterpart] = true;
            let (ferroan_root, ferroan_members) = &ferroan_groups[counterpart];
            let ferroan_root = *ferroan_root;
            let ferroan_members = ferroan_members.clone();
            assert_eq!(
                members.len(),
                ferroan_members.len(),
                "{name}: a group member count"
            );
            let root_view = frame.objects.view(ferroan_root).expect("the group root");
            assert_eq!(
                root_view.part.owner_id.to_string(),
                group["owner"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: a group owner")),
                "{name}: a group owner"
            );
            assert_eq!(
                root_view.part.group_id.to_string(),
                group["group"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: a group id")),
                "{name}: a group id"
            );
            assert!(
                link_fixture_near3(
                    root_view.part.group_position,
                    link_fixture_vec(&group["position"])
                ),
                "{name}: a group position"
            );
            assert!(
                link_fixture_near4(
                    root_view.part.rotation,
                    link_fixture_quat(&group["rotation"])
                ),
                "{name}: a group rotation"
            );
            assert_eq!(
                frame.objects.group_selected_for_test(ferroan_root),
                group["selected"]
                    .as_bool()
                    .unwrap_or_else(|| panic!("{name}: selected")),
                "{name}: a group selection"
            );
            for (index, member) in members.iter().enumerate() {
                let fixture_local = member["local"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{name}: local"))
                    as u32;
                let member_uuid = member["uuid"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: uuid"));
                let ferroan_local = if member_uuid.starts_with("gen:") {
                    // The copy keeps the source's link order, root first.
                    ferroan_members[index]
                } else {
                    let uuid = Uuid::parse_str(member_uuid).expect("a fixture uuid");
                    let local = *build_local_of
                        .get(&uuid)
                        .unwrap_or_else(|| panic!("{name}: fixture part {member_uuid}"));
                    assert!(
                        ferroan_members.contains(&local),
                        "{name}: a part outside its group"
                    );
                    local
                };
                ferroan_local_of.insert(fixture_local, ferroan_local);
                let artifact_offset = match artifact {
                    Some((uuid, delta))
                        if Uuid::parse_str(member_uuid).is_ok_and(|parsed| parsed == *uuid) =>
                    {
                        Some(*delta)
                    }
                    _ => None,
                };
                compare_link_part(
                    frame,
                    member,
                    ferroan_local,
                    ferroan_local_of,
                    name,
                    artifact_offset,
                );
            }
        }
        assert_eq!(
            taken.iter().filter(|entry| **entry).count(),
            ferroan_groups.len(),
            "{name}: ferroan groups the fixture never listed"
        );
    }

    /// One part: identity, ownership, the five masks, the sale, the
    /// numbering, the relative and world transforms under the C# getter and
    /// world formulas, the flags, the creation date and the linkset data.
    /// The crc, the word and the rezzed date stay behind: the models differ
    /// (docs/found/Q71.md).
    fn compare_link_part(
        frame: &TerrainFrame,
        member: &serde_json::Value,
        local: u32,
        mapping: &HashMap<u32, u32>,
        name: &str,
        artifact_offset: Option<[f32; 3]>,
    ) {
        let view = frame
            .objects
            .view(local)
            .unwrap_or_else(|| panic!("{name}: no part at {local}"));
        let part = &view.part;
        let member_uuid = member["uuid"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: uuid"));
        if !member_uuid.starts_with("gen:") {
            assert_eq!(part.uuid.to_string(), member_uuid, "{name}: a part uuid");
        }
        if let Some(part_name) = member["name"].as_str() {
            assert_eq!(part.name, part_name, "{name}: a part name");
        }
        let fixture_parent = member["parent"]
            .as_u64()
            .unwrap_or_else(|| panic!("{name}: parent")) as u32;
        let expected_parent = if fixture_parent == 0 {
            0
        } else {
            *mapping
                .get(&fixture_parent)
                .unwrap_or_else(|| panic!("{name}: parent {fixture_parent} was not mapped"))
        };
        assert_eq!(part.parent_id, expected_parent, "{name}: a parent");
        assert_eq!(
            part.link_num as i64,
            member["link_num"]
                .as_i64()
                .unwrap_or_else(|| panic!("{name}: link num")),
            "{name}: a link number"
        );
        for (field, actual) in [
            ("owner", part.owner_id.to_string()),
            ("last_owner", part.last_owner_id.to_string()),
            ("rezzer", part.rezzer_id.to_string()),
            ("group", part.group_id.to_string()),
        ] {
            assert_eq!(
                actual,
                member[field]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: {field}")),
                "{name}: a {field}"
            );
        }
        for (field, actual) in [
            ("base_mask", part.base_mask),
            ("owner_mask", part.owner_mask),
            ("group_mask", part.group_mask),
            ("everyone_mask", part.everyone_mask),
            ("next_owner_mask", part.next_owner_mask),
        ] {
            assert_eq!(
                actual,
                member[field]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{name}: {field}")) as u32,
                "{name}: a {field}"
            );
        }
        assert_eq!(
            part.sale_type as u64,
            member["sale_type"]
                .as_u64()
                .unwrap_or_else(|| panic!("{name}: sale type")),
            "{name}: a sale type"
        );
        assert_eq!(
            part.sale_price as i64,
            member["sale_price"]
                .as_i64()
                .unwrap_or_else(|| panic!("{name}: sale price")),
            "{name}: a sale price"
        );
        // The pin's aborted second merge zeroes one part's offset; that part
        // compares against the single-merge transform (docs/found/Q71.md).
        let expected_offset =
            artifact_offset.unwrap_or_else(|| link_fixture_vec(&member["offset"]));
        assert!(
            link_fixture_near3(part.offset, expected_offset),
            "{name}: an offset"
        );
        assert!(
            link_fixture_near4(part.rotation, link_fixture_quat(&member["offset_rotation"])),
            "{name}: an offset rotation"
        );
        // The C# `GroupPosition` getter reports a child's root position, and
        // `GetWorldPosition`/`GetWorldRotation` compose through the root.
        let root_local = frame
            .objects
            .describe(local)
            .expect("part facts")
            .root_local_id;
        let root_view = frame.objects.view(root_local).expect("the part root");
        let (root_position, root_rotation) = if root_local == local {
            (part.group_position, part.rotation)
        } else {
            (root_view.part.group_position, root_view.part.rotation)
        };
        assert!(
            link_fixture_near3(root_position, link_fixture_vec(&member["group_position"])),
            "{name}: a group position"
        );
        let absolute = if root_local == local {
            root_position
        } else {
            let rotated = link_fixture_quat_rotate(root_rotation, part.offset);
            [
                root_position[0] + rotated[0],
                root_position[1] + rotated[1],
                root_position[2] + rotated[2],
            ]
        };
        let expected_absolute = match artifact_offset {
            Some(delta) => {
                let rotated = link_fixture_quat_rotate(root_rotation, delta);
                [
                    root_position[0] + rotated[0],
                    root_position[1] + rotated[1],
                    root_position[2] + rotated[2],
                ]
            }
            None => link_fixture_vec(&member["absolute"]),
        };
        assert!(
            link_fixture_near3(absolute, expected_absolute),
            "{name}: an absolute position"
        );
        let absolute_rotation = if root_local == local {
            root_rotation
        } else {
            link_fixture_quat_mul(root_rotation, part.rotation)
        };
        assert!(
            link_fixture_near4(
                absolute_rotation,
                link_fixture_quat(&member["absolute_rotation"])
            ),
            "{name}: an absolute rotation"
        );
        assert_eq!(
            part.flags,
            member["flags"]
                .as_u64()
                .unwrap_or_else(|| panic!("{name}: flags")) as u32,
            "{name}: flags"
        );
        assert_eq!(
            part.creation_date as i64,
            member["creation_date"]
                .as_i64()
                .unwrap_or_else(|| panic!("{name}: creation date")),
            "{name}: a creation date"
        );
        match &member["linkset_data"] {
            serde_json::Value::Null => assert!(
                part.linkset
                    .as_ref()
                    .is_none_or(|data| data.entries.as_ref().is_none_or(Vec::is_empty)),
                "{name}: linkset data where the pin has none"
            ),
            data => {
                let entries = data["entries"].as_array().expect("entries");
                let ferroan = part
                    .linkset
                    .as_ref()
                    .unwrap_or_else(|| panic!("{name}: linkset data missing"));
                assert_eq!(
                    ferroan.bytes_used as i64,
                    data["bytes_used"]
                        .as_i64()
                        .unwrap_or_else(|| panic!("{name}: bytes")),
                    "{name}: linkset bytes"
                );
                let ferroan_entries: &[crate::payloads::LinksetEntry] =
                    ferroan.entries.as_deref().unwrap_or(&[]);
                assert_eq!(
                    ferroan_entries.len(),
                    entries.len(),
                    "{name}: linkset entry count"
                );
                for (entry, recorded) in ferroan_entries.iter().zip(entries) {
                    assert_eq!(
                        entry.key,
                        recorded["key"]
                            .as_str()
                            .unwrap_or_else(|| panic!("{name}: key")),
                        "{name}: a linkset key"
                    );
                    assert_eq!(
                        entry.value.as_deref(),
                        recorded["value"].as_str(),
                        "{name}: a linkset value"
                    );
                    assert_eq!(
                        entry.password.as_ref().is_some_and(|pass| !pass.is_empty()),
                        recorded["protected"]
                            .as_bool()
                            .unwrap_or_else(|| panic!("{name}: protected")),
                        "{name}: a linkset password"
                    );
                }
            }
        }
    }

    /// The wire: each client's queued full updates as a multiset of
    /// `(ferroan local, flags)`, the properties count, no kills and no
    /// alerts.
    fn compare_link_wire(
        name: &str,
        wire_clients: &[serde_json::Value],
        owner_feed: &Arc<ViewerFeed>,
        stranger_feed: &Arc<ViewerFeed>,
        ferroan_local_of: &HashMap<u32, u32>,
        threw_reply_client: Option<&str>,
    ) {
        for client in wire_clients {
            let who = client["who"].as_str().expect("a client");
            let feed = match who {
                "owner" => owner_feed,
                "stranger" => stranger_feed,
                other => panic!("{name}: wire client {other}"),
            };
            let packets = client["packets"].as_array().expect("packets");
            assert!(
                packets.is_empty(),
                "{name}: the pin recorded packets the replay never sees"
            );
            let mut want: Vec<(u32, u32)> = client["updates"]
                .as_array()
                .expect("updates")
                .iter()
                .map(|update| {
                    let fixture_local = update["local"].as_u64().expect("local") as u32;
                    let ferroan_local =
                        *ferroan_local_of.get(&fixture_local).unwrap_or_else(|| {
                            panic!("{name}: an update for unmapped {fixture_local}")
                        });
                    (
                        ferroan_local,
                        update["flags"].as_u64().expect("flags") as u32,
                    )
                })
                .collect();
            let mut got = wait_fulls(feed, want.len());
            let (extra, kills) = wire_fulls_and_kills(feed);
            assert!(kills.is_empty(), "{name}: a kill arrived: {kills:?}");
            assert!(
                extra.is_empty(),
                "{name}: more updates than the pin left: {extra:?}"
            );
            got.extend(extra);
            want.sort_unstable();
            got.sort_unstable();
            assert_eq!(got, want, "{name}: the {who} client's updates");
            let drained = feed.drain_properties(10_000);
            let want_props = client["props"].as_array().expect("props").len();
            assert_eq!(
                drained.objects.len(),
                want_props + usize::from(threw_reply_client == Some(who)),
                "{name}: the {who} client's properties"
            );
            assert!(
                alert_texts(feed).is_empty(),
                "{name}: an alert the pin never sent"
            );
        }
    }

    /// One fixture part at the frame: the uuid, owner, masks, sale, the root's
    /// group position with the world delta as its offset, the mesh and
    /// animations the world flags, the linkset preset, and the numbering the
    /// pin's `AddPart` gives — a solo numbers 0, a root 1, each child the
    /// next.
    fn link_fixture_part(
        spec: &serde_json::Value,
        root_position: [f32; 3],
        agents: &HashMap<String, Uuid>,
        world: &serde_json::Value,
        index: usize,
        count: usize,
    ) -> crate::ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid =
            Uuid::parse_str(spec["uuid"].as_str().expect("a uuid")).expect("a fixture uuid");
        part.name = spec["name"].as_str().expect("a name").to_owned();
        part.owner_id = *agents
            .get(spec["owner"].as_str().expect("an owner"))
            .unwrap_or_else(|| panic!("an unknown agent"));
        if let Some(group) = spec["group_id"].as_str() {
            part.group_id = Uuid::parse_str(group).expect("a fixture uuid");
        }
        for (field, mask) in [
            ("base_mask", &mut part.base_mask),
            ("owner_mask", &mut part.owner_mask),
            ("group_mask", &mut part.group_mask),
            ("everyone_mask", &mut part.everyone_mask),
            ("next_owner_mask", &mut part.next_owner_mask),
        ] {
            *mask = spec[field].as_u64().expect("a mask") as u32;
        }
        part.last_owner_id =
            Uuid::parse_str(world["last_owner"].as_str().expect("a uuid")).expect("a fixture uuid");
        part.rezzer_id =
            Uuid::parse_str(world["rezzer"].as_str().expect("a uuid")).expect("a fixture uuid");
        part.creation_date = world["creation_date"].as_i64().expect("a date") as i32;
        part.sale_type = spec["sale_type"].as_u64().expect("a sale type") as u8;
        part.sale_price = spec["sale_price"].as_i64().expect("a sale price") as i32;
        let position = link_fixture_vec(&spec["position"]);
        part.group_position = root_position;
        part.offset = [
            position[0] - root_position[0],
            position[1] - root_position[1],
            position[2] - root_position[2],
        ];
        if let Some(rotation) = spec.get("rotation") {
            part.rotation = link_fixture_quat(rotation);
        }
        if spec["mesh"].as_bool().expect("a mesh flag") {
            // The MeshFlagEntry the fixture world carries: the extra-params
            // bytes that set the mesh bit and the flags word.
            part.shape.extra_params = vec![1, 0x70, 0, 4, 0, 0, 0, 1, 0, 0, 0];
        }
        if spec["animations"].as_bool().expect("an animations flag") {
            part.animations = Some(Vec::new());
        }
        if let Some(entries) = spec["linkset_data"].as_array() {
            let mut built = Vec::new();
            for entry in entries {
                built.push(crate::payloads::LinksetEntry {
                    key: entry["key"].as_str().expect("a key").to_owned(),
                    value: Some(entry["value"].as_str().expect("a value").to_owned()),
                    password: if entry["protected"].as_bool().expect("a protection flag") {
                        Some(String::new())
                    } else {
                        None
                    },
                });
            }
            let used: i32 = built
                .iter()
                .fold(0, |total, entry| total.wrapping_add(entry.cost()));
            part.linkset = Some(crate::payloads::LinksetData {
                entries: Some(built),
                bytes_used: used,
                bytes_free: crate::payloads::LINKSET_MAX - used,
            });
        }
        part.shape.pcode = 9;
        part.shape.scale = [1.0, 1.0, 1.0];
        part.link_num = if index == 0 {
            if count > 1 { 1 } else { 0 }
        } else {
            index as i32 + 1
        };
        part
    }

    /// The standard vector-by-quaternion rotation, the formula OpenMetaverse's
    /// `Vector3 * Quaternion` applies.
    fn link_fixture_quat_rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
        let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
        let first = [
            y * v[2] - z * v[1],
            z * v[0] - x * v[2],
            x * v[1] - y * v[0],
        ];
        let middle = [
            w * v[0] + first[0],
            w * v[1] + first[1],
            w * v[2] + first[2],
        ];
        let second = [
            y * middle[2] - z * middle[1],
            z * middle[0] - x * middle[2],
            x * middle[1] - y * middle[0],
        ];
        [
            v[0] + 2.0 * second[0],
            v[1] + 2.0 * second[1],
            v[2] + 2.0 * second[2],
        ]
    }

    /// The Hamilton product, xyzw.
    fn link_fixture_quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        [
            a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
            a[3] * b[1] + a[1] * b[3] + a[2] * b[0] - a[0] * b[2],
            a[3] * b[2] + a[2] * b[3] + a[0] * b[1] - a[1] * b[0],
            a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
        ]
    }

    fn link_fixture_near3(actual: [f32; 3], expected: [f32; 3]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(left, right)| (left - right).abs() <= 1e-3)
    }

    fn link_fixture_near4(actual: [f32; 4], expected: [f32; 4]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(left, right)| (left - right).abs() <= 1e-4)
    }

    fn link_fixture_vec(value: &serde_json::Value) -> [f32; 3] {
        let array = value.as_array().expect("a vector");
        [
            array[0].as_f64().expect("a number") as f32,
            array[1].as_f64().expect("a number") as f32,
            array[2].as_f64().expect("a number") as f32,
        ]
    }

    fn link_fixture_quat(value: &serde_json::Value) -> [f32; 4] {
        let array = value.as_array().expect("a quaternion");
        [
            array[0].as_f64().expect("a number") as f32,
            array[1].as_f64().expect("a number") as f32,
            array[2].as_f64().expect("a number") as f32,
            array[3].as_f64().expect("a number") as f32,
        ]
    }

    /// The object sale fixture: the digest, the case count, then one replay
    /// per case. [`tools/object-sale-oracle`] recorded it at the pin through
    /// the pin's own handler; the world rebuilds the way the link fixture's
    /// does, and the operation runs through the same inbound the packet
    /// raises.
    #[test]
    fn the_sale_info_fixture_matches_pin10() {
        let text = include_str!("../../../fixtures/object-sale/cases.json");
        let recorded = include_str!("../../../fixtures/object-sale/digest.txt").trim();
        assert_eq!(
            link_fixture_sha256(text.as_bytes()),
            recorded,
            "the object-sale fixture digest changed: regenerate with cargo xtask object-sale generate"
        );
        let cases: serde_json::Value = serde_json::from_str(text).expect("the sale fixture parses");
        let cases = cases.as_array().expect("the sale fixture is an array");
        assert_eq!(cases.len(), 21, "the sale fixture case count");
        for case in cases {
            replay_sale_case(case);
        }
    }

    /// One case: the world rebuild, the case's group powers, the blocks, then
    /// the scene and the wire against the recording. The god and attachment
    /// cases deviate by design (docs/found/Q710.md): the frame grants no god
    /// on a sale and a restored group is never an attachment, so those assert
    /// Ferroan's documented behaviour instead of the pin's.
    fn replay_sale_case(case: &serde_json::Value) {
        let name = case["name"].as_str().unwrap_or("?").to_owned();
        assert!(case["threw"].is_null(), "{name}: the pin threw");
        let world = &case["world"];
        let mut agents: HashMap<String, Uuid> = HashMap::new();
        for key in ["owner", "stranger", "deed", "third", "group_g", "region"] {
            agents.insert(
                key.to_owned(),
                Uuid::parse_str(
                    world["agents"][key]
                        .as_str()
                        .unwrap_or_else(|| panic!("{name}: agent {key}")),
                )
                .expect("a fixture uuid"),
            );
        }
        let owner = agents["owner"];
        let stranger = agents["stranger"];

        // The parcel: the fixture owner's, the default flags. A sale never
        // rez, so the land answers nothing the operation reads.
        let parcels = crate::parcels::ParcelMap::test_cover(
            owner,
            1 | 2 | 8 | (1 << 13) | (1 << 27) | (1 << 29),
        );

        let mut groups = Vec::new();
        let mut part_names: Vec<(String, Uuid)> = Vec::new();
        for spec in world["groups"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: world groups"))
        {
            let parts = spec["parts"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: group parts"));
            let root_position = link_fixture_vec(&parts[0]["position"]);
            let mut built = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                let part =
                    link_fixture_part(part, root_position, &agents, world, index, parts.len());
                part_names.push((part.name.clone(), part.uuid));
                built.push(part);
            }
            groups.push(crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: built,
            });
        }
        let frame = link_test_frame(parcels, groups);

        // The two viewers; the logins settle over their initial-data frames,
        // then the queues clear so a feed holds the operation only.
        let (_owner_id, owner_feed, _owner_seeds) = attach(&frame, owner);
        let (_stranger_id, stranger_feed, _stranger_seeds) = attach(&frame, stranger);
        login(&frame, owner, pose_at([132.0, 64.0, 25.0]));
        login(&frame, stranger, pose_at([136.0, 64.0, 25.0]));
        wait_frames(&frame, 6);
        let _ = wire_fulls_and_kills(&owner_feed);
        let _ = wire_fulls_and_kills(&stranger_feed);
        let _ = owner_feed.drain_properties(10_000);
        let _ = stranger_feed.drain_properties(10_000);
        let _ = agent_alert_texts(&owner_feed);
        let _ = agent_alert_texts(&stranger_feed);

        // The fixture uuid to the ferroan local id, and the part name to it.
        let mut build_local_of: HashMap<Uuid, u32> = HashMap::new();
        for group in frame.stored_groups().iter() {
            for part in &group.parts {
                build_local_of.insert(part.uuid, part.local_id);
            }
        }
        let name_local: HashMap<&str, u32> = part_names
            .iter()
            .map(|(part_name, uuid)| {
                (
                    part_name.as_str(),
                    *build_local_of
                        .get(uuid)
                        .unwrap_or_else(|| panic!("{name}: {part_name} was not admitted")),
                )
            })
            .collect();

        let input = &case["input"];
        let agent = *agents
            .get(
                input["agent"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name}: agent")),
            )
            .unwrap_or_else(|| panic!("{name}: an unknown agent"));
        let feed = if agent == owner {
            &owner_feed
        } else {
            &stranger_feed
        };

        // The group powers the case grants the acting viewer: Ferroan's
        // membership map is the login rights, the way the unit tests set it.
        if let Some(member) = input["member"].as_str() {
            let power = match input["power"].as_str().unwrap_or("none") {
                "object_set_for_sale" => crate::client_flags::OBJECT_SET_FOR_SALE,
                "object_manipulate" => crate::client_flags::OBJECT_MANIPULATE,
                other => panic!("{name}: power {other}"),
            };
            let mut rights = DeleteRights::default();
            rights.groups.insert(agents[member], power);
            frame.set_delete_rights(agent, rights).unwrap();
        }

        // The operation's blocks, resolved through the fixture's names.
        let blocks: Vec<(u32, u8, i32)> = input["blocks"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: blocks"))
            .iter()
            .map(|block| {
                let local = match block["local"].as_str() {
                    Some(part_name) => *name_local
                        .get(part_name)
                        .unwrap_or_else(|| panic!("{name}: part {part_name}")),
                    None => block["local"]
                        .as_u64()
                        .unwrap_or_else(|| panic!("{name}: a part name or a local id"))
                        as u32,
                };
                (
                    local,
                    block["type"]
                        .as_u64()
                        .unwrap_or_else(|| panic!("{name}: type")) as u8,
                    block["price"]
                        .as_i64()
                        .unwrap_or_else(|| panic!("{name}: price")) as i32,
                )
            })
            .collect();

        // The stamp baseline: the recording's changed flag is the operation's
        // own stamp — the oracle cleared the admission stamp at setup.
        let mut ticks_before: HashMap<u32, i64> = HashMap::new();
        for group in frame.stored_groups().iter() {
            for part in &group.parts {
                ticks_before.insert(
                    part.local_id,
                    frame.objects.changed_ticks_for_test(part.local_id),
                );
            }
        }

        // The pin's recorded starting state. The two preset-sale cases only
        // mean something from their preset, and an admitted sale overwrites
        // unconditionally, so the after-the-op assertions cannot tell a world
        // rebuilt at the fixture's sale fields from one rebuilt at (0, 0):
        // every case must start where the oracle recorded it starting.
        for recorded in case["before"]["parts"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: before parts"))
        {
            let part_name = recorded["name"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: a recorded part name"));
            let local = *name_local
                .get(part_name)
                .unwrap_or_else(|| panic!("{name}: recorded part {part_name}"));
            let part = frame.objects.parts_of(local).unwrap().0;
            assert_eq!(
                (part.sale_type, part.sale_price),
                (
                    recorded["sale_type"]
                        .as_u64()
                        .unwrap_or_else(|| panic!("{name}: a recorded sale type"))
                        as u8,
                    recorded["sale_price"]
                        .as_i64()
                        .unwrap_or_else(|| panic!("{name}: a recorded sale price"))
                        as i32,
                ),
                "{name}: {part_name} starts at the pin's sale fields"
            );
        }

        let god = input["god"].as_bool().unwrap_or(false);
        frame.object_sale_info(agent, blocks).unwrap();
        wait_frames(&frame, 3);

        if !input["attach"].is_null() {
            // The pin refused the attachment before god; Ferroan has neither
            // an attachment nor a granted god on this path, so the owner
            // selling their own transferable object is admitted (docs/found/
            // Q710.md records the divergence).
            let root_local = *name_local
                .get("a-root")
                .unwrap_or_else(|| panic!("{name}: a-root"));
            let part = frame.objects.parts_of(root_local).unwrap().0;
            assert_eq!(
                (part.sale_type, part.sale_price),
                (1, 100),
                "{name}: ferroan admits the owner's sale"
            );
            assert!(
                frame.objects.changed_ticks_for_test(root_local) > ticks_before[&root_local],
                "{name}: the stamp"
            );
            assert_eq!(
                feed.drain_properties(10_000).objects.len(),
                1,
                "{name}: the reply"
            );
            assert!(agent_alert_texts(feed).is_empty(), "{name}: no alert");
            assert!(
                stranger_feed.drain_properties(10_000).objects.is_empty(),
                "{name}: the stranger hears nothing"
            );
            assert!(
                agent_alert_texts(&stranger_feed).is_empty(),
                "{name}: no alert"
            );
            return;
        }
        if god {
            // The pin's god sold the untransferable object (god before the
            // masks); Ferroan grants no god on this path, so the mask refusal
            // reproduces instead (docs/found/Q710.md).
            let root_local = *name_local
                .get("a-root")
                .unwrap_or_else(|| panic!("{name}: a-root"));
            assert_eq!(
                agent_alert_texts(feed),
                ["You don't have permission to set object on sale"],
                "{name}: the refusal without a granted god"
            );
            let part = frame.objects.parts_of(root_local).unwrap().0;
            assert_eq!(
                (part.sale_type, part.sale_price),
                (0, 0),
                "{name}: unchanged"
            );
            assert_eq!(
                frame.objects.changed_ticks_for_test(root_local),
                ticks_before[&root_local],
                "{name}: no stamp"
            );
            assert!(
                feed.drain_properties(10_000).objects.is_empty(),
                "{name}: no reply"
            );
            assert!(
                stranger_feed.drain_properties(10_000).objects.is_empty(),
                "{name}: the stranger hears nothing"
            );
            assert!(
                agent_alert_texts(&stranger_feed).is_empty(),
                "{name}: no alert"
            );
            return;
        }

        // The pin's local ids to the fixture uuids, from the recording's own
        // scene section.
        let scene_groups = case["scene"]["groups"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: scene groups"));
        let mut pin_local_of: HashMap<u32, Uuid> = HashMap::new();
        for group in scene_groups {
            for member in group["members"].as_array().expect("members") {
                pin_local_of.insert(
                    member["local"].as_u64().expect("a local") as u32,
                    Uuid::parse_str(member["uuid"].as_str().expect("a uuid"))
                        .expect("a fixture uuid"),
                );
            }
        }

        // The scene: every recorded part's sale fields and every group's
        // changed flag. The crc, the update word and the flags are the pin's
        // internal scheduling state; the sale path touches none of them, and
        // Ferroan schedules offers rather than words (docs/found/Q710.md).
        for group in scene_groups {
            let root_uuid =
                Uuid::parse_str(group["uuid"].as_str().expect("a uuid")).expect("a fixture uuid");
            let root_local = *build_local_of
                .get(&root_uuid)
                .unwrap_or_else(|| panic!("{name}: the group root was not admitted"));
            let stamped =
                frame.objects.changed_ticks_for_test(root_local) > ticks_before[&root_local];
            assert_eq!(
                stamped,
                group["changed"].as_bool().expect("a changed flag"),
                "{name}: group {}",
                group["name"].as_str().unwrap_or("?")
            );
            for member in group["members"].as_array().expect("members") {
                let member_uuid = Uuid::parse_str(member["uuid"].as_str().expect("a uuid"))
                    .expect("a fixture uuid");
                let local = *build_local_of
                    .get(&member_uuid)
                    .unwrap_or_else(|| panic!("{name}: a part was not admitted"));
                let part = frame.objects.parts_of(local).unwrap().0;
                assert_eq!(
                    part.sale_type,
                    member["sale_type"].as_u64().expect("a sale type") as u8,
                    "{name}: {}",
                    member["name"].as_str().unwrap_or("?")
                );
                assert_eq!(
                    part.sale_price,
                    member["sale_price"].as_i64().expect("a sale price") as i32,
                    "{name}: {}",
                    member["name"].as_str().unwrap_or("?")
                );
            }
        }

        // The wire: the properties replies in the order the blocks ran, the
        // updates queue empty on both sides (a sale schedules no full update),
        // and the alerts. The pin's alert text carries the slash
        // SendAgentAlertMessage adds; Ferroan's scene passes the bare text and
        // the circuit adds the slash, so the replay strips it here.
        for client in case["wire"]["clients"].as_array().expect("wire clients") {
            let who = client["who"].as_str().expect("who");
            let target = if who == "owner" {
                &owner_feed
            } else {
                &stranger_feed
            };
            let drained = target.drain_properties(10_000);
            let ferroan_replies: Vec<Uuid> = drained
                .objects
                .iter()
                .map(|block| sale_block(block).object_id)
                .collect();
            let expected: Vec<Uuid> = client["props"]
                .as_array()
                .expect("props")
                .iter()
                .map(|row| {
                    let local = row["local"].as_u64().expect("a local") as u32;
                    *pin_local_of
                        .get(&local)
                        .unwrap_or_else(|| panic!("{name}: a prop local id the scene never holds"))
                })
                .collect();
            assert_eq!(ferroan_replies, expected, "{name}: the properties replies");
            assert!(
                client["updates"].as_array().expect("updates").is_empty(),
                "{name}: the pin scheduled an update"
            );
            let (fulls, kills) = wire_fulls_and_kills(target);
            assert!(fulls.is_empty(), "{name}: ferroan scheduled {fulls:?}");
            assert!(kills.is_empty(), "{name}: a kill");
            let fixture_alerts: Vec<String> = client["packets"]
                .as_array()
                .expect("packets")
                .iter()
                .map(|packet| {
                    assert_eq!(
                        packet["kind"].as_str().expect("a kind"),
                        "agent_alert",
                        "{name}: the pin sent another packet"
                    );
                    assert!(
                        !packet["modal"].as_bool().expect("a modal flag"),
                        "{name}: the alert is modal"
                    );
                    assert_eq!(
                        Uuid::parse_str(packet["agent"].as_str().expect("an agent"))
                            .expect("an agent uuid"),
                        agent,
                        "{name}: the alert went to the caller"
                    );
                    let message = packet["message"].as_str().expect("a message");
                    message.strip_prefix('/').unwrap_or(message).to_owned()
                })
                .collect();
            assert_eq!(
                agent_alert_texts(target),
                fixture_alerts,
                "{name}: the alerts"
            );
        }
    }

    fn avatar_kills(feed: &ViewerFeed) -> Vec<u32> {
        feed.take_avatar_packets(64)
            .into_iter()
            .filter_map(|packet| match packet {
                crate::avatars::AvatarPacket::Kill(ids) => Some(ids),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn a_refused_crossing_keeps_the_linkset_and_sends_it_again() {
        let owner = Uuid::from_u128(80);
        let watcher = Uuid::from_u128(81);
        let frame = crossing_frame(owner, false);
        let mut inbox = frame.cross_inbox().unwrap();
        assert!(frame.cross_inbox().is_none());
        let (_, owner_feed, _) = attach(&frame, owner);
        let (_, watcher_feed, _) = attach(&frame, watcher);
        login(&frame, owner, pose_at([172.0, 128.0, 35.0]));
        login(&frame, watcher, pose_at([150.0, 128.0, 35.0]));
        let root = frame.stored_groups()[0].parts[0].local_id;
        let child = frame.stored_groups()[0].parts[1].local_id;
        let _ = full_flags(&owner_feed, owner);
        let _ = full_flags(&watcher_feed, watcher);

        frame
            .object_change(owner, vec![prim_edit(root, 9, [264.0, 128.0, 40.0])])
            .unwrap();
        let job = wait_cross_job(&frame, &mut inbox);
        assert_eq!(job.root, root);
        assert_eq!(job.root_id, Uuid::from_u128(0x6500));
        assert_eq!(job.target, [264.0, 128.0, 40.0]);
        assert!(job.modified);
        // The setter does not move the root: the XML carries the old place.
        assert_eq!(job.group.parts.len(), 2);
        assert_eq!(job.group.parts[0].group_position, [130.0, 128.0, 40.0]);
        assert_eq!(job.group.parts[1].offset, [1.0, 2.0, 0.5]);
        assert!(frame.objects.in_transit(root) && frame.objects.in_transit(child));
        // While the group is in transit its queued terse updates are dropped.
        assert!(drain_updates(&owner_feed).is_empty());
        assert!(drain_updates(&watcher_feed).is_empty());
        // A second edit past the border does not start another crossing.
        frame
            .object_change(owner, vec![prim_edit(root, 9, [270.0, 128.0, 40.0])])
            .unwrap();
        let _ = frames(&frame);
        assert!(inbox.try_recv().is_none());

        frame.finish_crossing(root, false).unwrap();
        let _ = frames(&frame);
        assert!(!frame.objects.in_transit(root) && !frame.objects.in_transit(child));
        assert_eq!(
            frame.objects.view(root).unwrap().part.group_position,
            [130.0, 128.0, 40.0]
        );
        for feed in [&owner_feed, &watcher_feed] {
            let ids: Vec<u32> = drain_updates(feed)
                .into_iter()
                .filter_map(|update| match update {
                    crate::terse::ViewerUpdate::Full { queued, .. } => Some(queued.local_id),
                    _ => None,
                })
                .collect();
            assert_eq!(ids.len(), 2, "{ids:?}");
            assert!(ids.contains(&root) && ids.contains(&child));
            assert!(avatar_kills(feed).is_empty());
        }
        // An answer for a crossing the frame did not send changes nothing.
        frame.finish_crossing(root, true).unwrap();
        let _ = frames(&frame);
        assert!(frame.objects.view(root).is_some());
    }

    #[test]
    fn a_successful_crossing_deletes_the_linkset_silently_and_from_the_store() {
        let owner = Uuid::from_u128(80);
        let watcher = Uuid::from_u128(81);
        let frame = crossing_frame(owner, false);
        let mut backups = frame.take_backup_inbox().unwrap();
        let mut inbox = frame.cross_inbox().unwrap();
        let (_, owner_feed, _) = attach(&frame, owner);
        let (_, watcher_feed, _) = attach(&frame, watcher);
        login(&frame, owner, pose_at([172.0, 128.0, 35.0]));
        login(&frame, watcher, pose_at([150.0, 128.0, 35.0]));
        let root = frame.stored_groups()[0].parts[0].local_id;
        let child = frame.stored_groups()[0].parts[1].local_id;
        let _ = full_flags(&owner_feed, owner);
        let _ = full_flags(&watcher_feed, watcher);

        frame
            .object_change(owner, vec![prim_edit(root, 9, [-8.0, 128.0, 40.0])])
            .unwrap();
        let job = wait_cross_job(&frame, &mut inbox);
        assert_eq!(job.target, [-8.0, 128.0, 40.0]);
        frame.finish_crossing(root, true).unwrap();
        let _ = frames(&frame);
        assert!(frame.objects.view(root).is_none());
        assert!(frame.objects.view(child).is_none());
        assert!(!frame.objects.in_transit(root) && !frame.objects.in_transit(child));
        for feed in [&owner_feed, &watcher_feed] {
            assert!(drain_updates(feed).is_empty());
            assert!(avatar_kills(feed).is_empty());
        }
        let queued = backups.try_recv().expect("the store delete is queued");
        assert!(queued.batch.save.is_empty());
        assert_eq!(queued.batch.delete, vec![Uuid::from_u128(0x6500)]);
    }

    #[test]
    fn a_die_at_edge_root_is_killed_instead_of_crossing() {
        let owner = Uuid::from_u128(80);
        let frame = crossing_frame(owner, true);
        let mut inbox = frame.cross_inbox().unwrap();
        let (_, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([172.0, 128.0, 35.0]));
        let root = frame.stored_groups()[0].parts[0].local_id;
        let _ = full_flags(&owner_feed, owner);
        frame
            .object_change(owner, vec![prim_edit(root, 9, [264.0, 128.0, 40.0])])
            .unwrap();
        wait_until(&frame, |frame| frame.objects.view(root).is_none());
        let _ = frames(&frame);
        assert!(inbox.try_recv().is_none());
        assert!(!frame.objects.in_transit(root));
        assert_eq!(avatar_kills(&owner_feed), vec![root]);
    }

    #[test]
    fn the_sixteenth_crossing_fills_the_bound_and_the_seventeenth_is_refused() {
        let _guard = CROSS_JOBS_METRICS.lock().unwrap();
        let owner = Uuid::from_u128(80);
        let frame = crossing_frames(owner, crate::crossing::CROSS_JOBS + 1, false);
        let mut inbox = frame.cross_inbox().unwrap();
        let (_, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([172.0, 128.0, 35.0]));
        let groups = frame.stored_groups();
        let roots: Vec<u32> = groups.iter().map(|group| group.parts[0].local_id).collect();
        let children: Vec<u32> = groups.iter().map(|group| group.parts[1].local_id).collect();
        let _ = full_flags(&owner_feed, owner);
        let before = refuse_count(&ferroan_diag::metrics(), REGION_CROSS_JOBS);

        // The first sixteen groups ride to the inbox, and the test keeps
        // the jobs: the channel drains while all sixteen crossings stay in
        // flight, so the bound is tested as a count of crossings in flight,
        // not of jobs buffered in the channel.
        let edits: Vec<crate::object_change::PrimEdit> = roots
            .iter()
            .take(crate::crossing::CROSS_JOBS)
            .map(|root| prim_edit(*root, 9, [264.0, 128.0, 40.0]))
            .collect();
        frame.object_change(owner, edits).unwrap();
        for (index, root) in roots.iter().take(crate::crossing::CROSS_JOBS).enumerate() {
            let job = wait_cross_job(&frame, &mut inbox);
            assert_eq!(job.root, *root);
            assert_eq!(job.root_id, Uuid::from_u128(0x6500 + 2 * index as u128));
            assert_eq!(job.target, [264.0, 128.0, 40.0]);
        }
        for index in 0..crate::crossing::CROSS_JOBS {
            assert!(
                frame.objects.in_transit(roots[index]) && frame.objects.in_transit(children[index]),
                "group {index} left transit at the bound"
            );
        }

        // With the channel empty and sixteen crossings in flight, a send
        // would succeed: the seventeenth edit must be refused by the bound
        // before it is marked, and the refusal reported.
        let last = crate::crossing::CROSS_JOBS;
        frame
            .object_change(owner, vec![prim_edit(roots[last], 9, [264.0, 128.0, 40.0])])
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut ids = Vec::new();
        loop {
            let _ = frames(&frame);
            ids.extend(
                drain_updates(&owner_feed)
                    .into_iter()
                    .filter_map(|update| match update {
                        crate::terse::ViewerUpdate::Full { queued, .. } => Some(queued.local_id),
                        _ => None,
                    }),
            );
            if ids.len() >= 2 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the refused group was never sent again"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = frames(&frame);
        assert!(
            inbox.try_recv().is_none(),
            "the bound let a seventeenth job through"
        );
        // The seventeenth group (root at x = 194) stays as if the neighbour
        // had refused it: out of transit, at its old place, stopped, and
        // sent again — every part, though the bound path passes no ids.
        assert!(!frame.objects.in_transit(roots[last]));
        assert!(!frame.objects.in_transit(children[last]));
        assert_eq!(
            frame.objects.view(roots[last]).unwrap().part.group_position,
            [194.0, 128.0, 40.0]
        );
        assert_eq!(
            refuse_count(&ferroan_diag::metrics(), REGION_CROSS_JOBS),
            before + 1,
            "the bound must be reported"
        );
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(ids.contains(&roots[last]) && ids.contains(&children[last]));
        assert!(avatar_kills(&owner_feed).is_empty());
    }

    #[test]
    fn a_closed_cross_queue_keeps_the_group_without_reporting() {
        let _guard = CROSS_JOBS_METRICS.lock().unwrap();
        let owner = Uuid::from_u128(80);
        let frame = crossing_frame(owner, false);
        // No worker holds the queue: the send reports `Closed`, which keeps
        // the group and logs — it is not a bound hit and reports nothing.
        drop(frame.cross_inbox().unwrap());
        let (_, owner_feed, _) = attach(&frame, owner);
        login(&frame, owner, pose_at([172.0, 128.0, 35.0]));
        let root = frame.stored_groups()[0].parts[0].local_id;
        let child = frame.stored_groups()[0].parts[1].local_id;
        let _ = full_flags(&owner_feed, owner);
        let before = refuse_count(&ferroan_diag::metrics(), REGION_CROSS_JOBS);

        frame
            .object_change(owner, vec![prim_edit(root, 9, [264.0, 128.0, 40.0])])
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut ids = Vec::new();
        loop {
            let _ = frames(&frame);
            ids.extend(
                drain_updates(&owner_feed)
                    .into_iter()
                    .filter_map(|update| match update {
                        crate::terse::ViewerUpdate::Full { queued, .. } => Some(queued.local_id),
                        _ => None,
                    }),
            );
            if ids.len() >= 2 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the kept group was never sent again"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = frames(&frame);
        assert!(!frame.objects.in_transit(root) && !frame.objects.in_transit(child));
        assert_eq!(
            frame.objects.view(root).unwrap().part.group_position,
            [130.0, 128.0, 40.0]
        );
        assert!(ids.contains(&root) && ids.contains(&child), "{ids:?}");
        assert!(avatar_kills(&owner_feed).is_empty());
        assert_eq!(
            refuse_count(&ferroan_diag::metrics(), REGION_CROSS_JOBS),
            before,
            "a closed queue must not report the bound"
        );
    }

    /// Wait until `feed` holds one of the money answers (the economy packet,
    /// the balance reply or an alert), then return every packet taken.
    fn next_money_packet(feed: &ViewerFeed) -> Vec<AvatarPacket> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let seen = feed.take_avatar_packets(usize::MAX);
            let money: Vec<&AvatarPacket> = seen
                .iter()
                .filter(|packet| {
                    matches!(
                        packet,
                        AvatarPacket::EconomyData(_)
                            | AvatarPacket::MoneyBalanceReply(_)
                            | AvatarPacket::Alert(_)
                    )
                })
                .collect();
            if !money.is_empty() {
                return seen;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no money answer arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `EconomyDataRequest` reaches the frame and the registered module's
    /// economy packet goes to the asking viewer with the shipped prices.
    #[test]
    fn an_economy_data_request_answers_the_registered_module() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(614_001);
        let (_, feed, _) = attach(&frame, agent);
        frame.economy_data_request(agent).unwrap();
        let seen = next_money_packet(&feed);
        let data = seen
            .into_iter()
            .find_map(|packet| match packet {
                AvatarPacket::EconomyData(data) => Some(data),
                _ => None,
            })
            .expect("the economy packet");
        assert_eq!(data.info.price_upload, 0);
        assert_eq!(data.info.price_group_create, -1);
        assert_eq!(data.info.price_public_object_decay, 4);
        assert_eq!(data.info.object_capacity, 15_000);
        assert_eq!(data.info.object_count, 0);
    }

    /// A matching balance request answers the frame's viewer with the zero
    /// balance reply.
    #[test]
    fn a_matching_money_balance_request_replies_at_the_frame() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(614_002);
        let session = Uuid::from_u128(614_102);
        let transaction = Uuid::from_u128(614_202);
        let (_, feed, _) = attach(&frame, agent);
        frame
            .money_balance_request(agent, session, agent, session, transaction)
            .unwrap();
        let seen = next_money_packet(&feed);
        let reply = seen
            .into_iter()
            .find_map(|packet| match packet {
                AvatarPacket::MoneyBalanceReply(reply) => Some(reply),
                _ => None,
            })
            .expect("the balance reply");
        assert_eq!(reply.money_data.agent_id, agent);
        assert_eq!(reply.money_data.transaction_id, transaction);
        assert!(reply.money_data.transaction_success);
        assert_eq!(reply.money_data.money_balance, 0);
    }

    /// A mismatched balance request alerts at the frame instead of replying —
    /// the branch the wire never reaches, driven directly as the oracle drives
    /// the C# module.
    #[test]
    fn a_mismatched_money_balance_request_alerts_at_the_frame() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(614_003);
        let session = Uuid::from_u128(614_103);
        let other = Uuid::from_u128(614_303);
        let (_, feed, _) = attach(&frame, agent);
        frame
            .money_balance_request(agent, session, other, session, Uuid::from_u128(614_203))
            .unwrap();
        let seen = next_money_packet(&feed);
        assert!(
            !seen
                .iter()
                .any(|packet| matches!(packet, AvatarPacket::MoneyBalanceReply(_))),
            "the mismatch branch replies nothing"
        );
        let text = seen
            .into_iter()
            .find_map(|packet| match packet {
                AvatarPacket::Alert(text) => Some(text),
                _ => None,
            })
            .expect("the alert");
        assert_eq!(text, crate::money::BALANCE_MISMATCH_ALERT);
    }

    /// A disabled module registers nothing: neither request sends a packet at
    /// the frame (`AddRegion`'s guard skips every subscription).
    #[test]
    fn a_disabled_money_module_answers_nothing_at_the_frame() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(614_004);
        let session = Uuid::from_u128(614_104);
        let (_, feed, _) = attach(&frame, agent);
        let config = crate::money::MoneyModuleConfig {
            enabled: false,
            ..crate::money::MoneyModuleConfig::default()
        };
        frame
            .set_money_config(config)
            .unwrap()
            .blocking_wait()
            .unwrap();
        frame.economy_data_request(agent).unwrap();
        frame
            .money_balance_request(agent, session, agent, session, Uuid::from_u128(614_204))
            .unwrap();
        wait_frames(&frame, 4);
        let seen = feed.take_avatar_packets(usize::MAX);
        assert!(
            !seen.iter().any(|packet| matches!(
                packet,
                AvatarPacket::EconomyData(_)
                    | AvatarPacket::MoneyBalanceReply(_)
                    | AvatarPacket::Alert(_)
                    | AvatarPacket::AgentAlert(_)
            )),
            "a disabled module sends no economy packet and no balance reply: {seen:?}"
        );
    }
}
