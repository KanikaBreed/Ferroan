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
// Cite Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs 1–29 and
// Source/Phlox.ScriptEngine/PhloxEngine.cs 1–29. The full Halcyon terms are
// also in licenses/Halcyon.txt.
//
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Cite OpenMetaverse.Types/Enums.cs (InventoryType.LSL). The full terms are
// also in licenses/OpenMetaverse-BSD-3-Clause.txt.
//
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
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//   Source/OpenSim.Region.ScriptEngine.Shared/Interfaces/IScriptInstance.cs
//   Source/OpenSim.Framework/TaskInventoryItem.cs
//   Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs
//   Source/Phlox.ScriptEngine/PhloxEngine.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse.Types/Enums.cs (InventoryType.LSL)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// The fresh-start gate, the posted events, the arrival change and the parcel
// rule follow the scheduler; `ScriptMayRunHere` follows the engine. The C#
// sources are not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One loaded prim's LSL item at a fresh start — the region start's, and
//! the agent-inventory rez's (Q450b).
//!
//! `Scene.CreateScriptInstances` walks every stored group's parts and offers
//! each `InventoryType.LSL` item to the engine
//! (`SceneObjectPartInventory.CreateScriptInstances`), with
//! `StateSource.RegionStart` and no `PostOnRez`. The engine fetches the
//! item's asset, compiles it and starts it: `state_entry` runs first, then
//! `changed(CHANGED_REGION_START)` only when the state has `changed()`. An
//! item whose `ScriptRunning` flag is off is held, not started. A parcel
//! that does not allow the script pauses it with those events queued
//! (`EvaluateParcelRule` → `PauseForParcel`: "Pause, never stop or reset").
//!
//! The rez calls the same walk with the rez's own load facts
//! (`InventoryAccessModule.cs` 1114, `CreateScriptInstances(0, true, …, 1)`):
//! `state_entry`, then the `on_rez` post with the start parameter
//! (`PhloxExecutionScheduler.cs` 542-549), then no changed —
//! `ArrivalChange`'s default for a rez's state source is 0 (619-638). The
//! instance keeps the parameter for `llGetStartParameter` (Q508); the pin
//! does not persist it (SVC-2251). [`StartArrival`] carries the trio and
//! [`crate::TerrainFrame::start_rez_script`] is the frame's door for it.
//!
//! This module holds the item's identity, the frame's answer for one item,
//! and the decision the frame thread makes on the region's script thread.
//! The walk and the asset fetch are the region's (`ferroan-region`), which
//! skips a fetch failure as the pin's `CreateScriptInstance` skips a missing
//! asset (`StoreScriptError`: "asset ID {0} could not be found"). Until
//! Phase 5 supplies parcel script rules, the caller passes the parcel
//! answer; the region's default is that the parcel allows the script.

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, GateFacts, HostSay, ItemFacts, Refusal, RegionSink,
    RegionStart, ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

use crate::objects::{InventoryItem, ObjectPart};

/// `InventoryType.LSL` (`OpenMetaverse.Types/Enums.cs`): the only item type
/// a region start offers. The fixture `fixtures/region-start/start.txt`
/// records it from the pin.
pub const INV_TYPE_LSL: i32 = 10;

/// One loaded item the region offers to start. The frame re-reads the item
/// from its stored state, so a part or item removed between the walk and
/// the answer is answered [`RegionScriptOutcome::Stopped`], as the pin's
/// `req.Prim.Inventory?.GetInventoryItem(req.ItemID)` finds nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionScriptItem {
    /// `TaskInventoryItem.ItemID`.
    pub item_id: Uuid,
    /// The part `uuid` that stores the item.
    pub part_id: Uuid,
    /// `TaskInventoryItem.AssetID`, the script asset the region fetches.
    pub asset_id: Uuid,
}

/// What one agent-inventory rez answers (Q450b): whether
/// `DoPostRezWhenFromItem` deletes the item, and the `on_rez` seeds the
/// rezzed object carries — every LSL item of its task inventory, each with
/// the part `uuid` the frame just inserted. The worker fetches each seed's
/// asset and starts it through
/// [`crate::TerrainFrame::start_rez_script`], and deletes a consumed item
/// only after the seeds are under way, the pin's order:
/// `CreateScriptInstances` runs at `InventoryAccessModule.cs` 1114, before
/// the delete the consumed path makes. A refused or gone part seeds nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RezInventoryAnswer {
    /// Whether the item is consumed (`DoPostRezWhenFromItem`'s delete).
    pub consumed: bool,
    /// The LSL items the rezzed object carries, in the object's inventory
    /// order, each naming the part that holds it.
    pub seeds: Vec<RegionScriptItem>,
}

/// What one start's load posts, the pin's `PhloxLoadRequest` trio reduced to
/// its three facts (Q450b): `StartParam`, `PostOnRez` and the arrival change
/// `ArrivalChange` reads off `StateSource` (`PhloxExecutionScheduler.cs`
/// 619-638 at Pin10 `7dbaf74dd6`). The two doors this repository has:
///
/// - the fresh region start (`Scene.Inventory.cs` 75,
///   `CreateScriptInstances(0, false, DefaultScriptEngine, 0)`): the
///   `CHANGED_REGION_START` arrival change, no `on_rez`, no parameter —
///   [`REGION_START_ARRIVAL`];
/// - the agent-inventory rez (`InventoryAccessModule.cs` 1114,
///   `CreateScriptInstances(0, true, m_Scene.DefaultScriptEngine, 1)`): no
///   arrival change (`ArrivalChange`'s default for `NewRez` is 0, so the
///   pin posts no changed even when the state has the handler), the `on_rez`
///   post with the start parameter — which door passes 0, and the instance
///   keeps it for `llGetStartParameter` (Q508's read) whatever door fills
///   it.
///
/// The string parameter is not one of the facts: the agent-inventory rez
/// nulls `RezStringParameter` before the call that starts the scripts
/// (`InventoryAccessModule.cs` 1099; the call is 1114), and
/// [`crate::inventory_rez`]'s `plan_rez` carries that null as
/// `rez_parameter = None`. The one door that keeps a string is
/// `llRezObjectWithParams` (`LSL_Api.cs` 3964, 3999), a later row's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartArrival {
    /// The arrival change the load posts with: `changed` runs only when this
    /// is non-zero and the state has `changed()` (the pin's gate at
    /// `PhloxExecutionScheduler.cs` 562-566).
    pub change: i32,
    /// `PostOnRez`: the load posts `on_rez` with the start parameter after
    /// `state_entry` and before the arrival changed (542-549), whether or
    /// not the state has the handler — the delivery drops a post no handler
    /// takes.
    pub post_on_rez: bool,
    /// `StartParam`: the integer `on_rez` carries and the instance keeps
    /// (368) for `llGetStartParameter` (Q508). The pin does not persist it
    /// across restarts or region change (SVC-2251, SVC-3258).
    pub start_parameter: i32,
}

/// The fresh region start's arrival: `CHANGED_REGION_START`, no `on_rez`,
/// no parameter — `CreateScriptInstances(0, false, engine, 0)` at
/// `Scene.Inventory.cs` 75.
pub(crate) const REGION_START_ARRIVAL: StartArrival = StartArrival {
    change: CHANGED_REGION_START,
    post_on_rez: false,
    start_parameter: 0,
};

/// The agent-inventory rez's arrival shape with the door's start parameter:
/// no arrival change (`ArrivalChange`'s default for `NewRez`), the `on_rez`
/// post, and the parameter the door passes (`InventoryAccessModule.cs` 1114
/// passes 0; the shape exists so Q450d's scripted door — which passes the
/// call's parameter — fills the same fields through the same seam).
pub(crate) const fn rez_arrival(start_parameter: i32) -> StartArrival {
    StartArrival {
        change: 0,
        post_on_rez: true,
        start_parameter,
    }
}

/// What the frame answered for one item at the fresh region start.
#[derive(Debug, PartialEq)]
pub enum RegionScriptOutcome {
    /// The item ran its start on the script thread: `state_entry`, then
    /// `on_rez` when the load posted one (Q450b — a rez's; a region start
    /// never posts one), then `changed(0x400)` when the start brings an
    /// arrival change and the state has `changed()`. `says` are
    /// the `llSay` calls the start's first drive made, in order, stopped
    /// after `ferroan_scripting::START_SAYS` says with `says_truncated`;
    /// the first drive is bounded by interpreter work —
    /// `ferroan_scripting::REGION_START_SLICES` slices of safepoint reads
    /// on the engine's work clock, `script.region-start-slices` (Q630a) —
    /// so how far it gets is a fact of the script's work and not of the
    /// host's speed, on any host the drive reaches the same point. The
    /// sink the caller passed was handed the same says, and is handed
    /// every later drive's. The instance stays held on the script thread by
    /// the item id, as the pin keeps the interpreter in `m_AllScripts`.
    /// `sleep` is the seconds the engine holds the script for when the
    /// script's own sleep parked it, and `finished` says the start sequence
    /// ran to its end; a start that is not finished is driven on by the
    /// script thread's own scheduler loop.
    Started {
        ran_state_entry: bool,
        ran_changed: bool,
        /// `on_rez` ran to completion (Q450b). False for a region start,
        /// which never posts one; false with the load having posted one is
        /// the pin's drop (no handler, or a state change took the post).
        ran_on_rez: bool,
        says: Vec<HostSay>,
        says_truncated: bool,
        /// The seconds the engine holds the script for: a sleep the start
        /// left parks it until the scheduler serves the wake. The sleep is
        /// the script's own — one the host glue wrote (llSleep, a module
        /// trampoline's pause) — and the engine's slowness punishment is
        /// dropped where the drive reads the sleep, never reported or
        /// served here (Q630a). `0.0` is not parked.
        sleep: f32,
        /// The start sequence ran to its end. The first drive stops at its
        /// work bound — `script.region-start-slices` slices of safepoint
        /// reads, interpreter work and not wall time (Q630a) — so a start
        /// unfinished here is unfinished independent of the host's speed,
        /// and the scheduler's own loop drives it on.
        finished: bool,
    },
    /// The parcel does not allow the script here. The script is paused,
    /// never stopped or reset, with those events queued: `queued_state_entry`,
    /// when the state has `changed()` and the start brings an arrival change,
    /// `queued_changed`, and when the load posted one, `queued_on_rez`
    /// (Q450b). The instance stays held with its queued events, so a later
    /// start has the session to resume; delivery of the queued events is a
    /// later row.
    Paused {
        queued_state_entry: bool,
        queued_changed: bool,
        queued_on_rez: bool,
    },
    /// The item's `ScriptRunning` flag is off, or the item is no longer
    /// stored. The item is not started and no event is queued, as the pin
    /// holds a stopped item fresh without posting its events.
    Stopped,
    /// The item's asset could not be fetched or was empty. The pin skips
    /// the item with `StoreScriptError("asset ID ... could not be found")`
    /// in `SceneObjectPartInventory.CreateScriptInstance`.
    MissingAsset,
    /// The asset service failed: a transport failure, an oversized reply
    /// or a malformed document. Kept apart from [`Self::MissingAsset`],
    /// which is the service answering that the asset is absent, so an
    /// operator can tell why the scripts did not start. The item does not
    /// start either way.
    FetchFailed,
    /// The frame or the script thread refused the start: no script thread,
    /// an oversize source, or an engine refusal. The text is the reason.
    Refused(String),
    /// A script only YEngine can compile: the region routes the item to
    /// YEngine (`ResolveScriptEngine` over the item's flags, its source and
    /// the region's engine layout) and the compile refused it. The script is
    /// not started and nothing is held; the script thread already reported
    /// the part, the item and the reason once under `script.yengine-only`
    /// (D125). The operator keeps that object on a C# region until it is
    /// ported.
    YEngineOnly(Refusal),
}

impl RegionScriptOutcome {
    /// Map one region-start record. A record run with the parcel's answer
    /// false is the paused form: the events were queued, nothing ran.
    fn from_start(start: RegionStart, parcel_allows: bool) -> Self {
        if parcel_allows {
            RegionScriptOutcome::Started {
                ran_state_entry: start.ran_state_entry,
                ran_changed: start.ran_changed,
                ran_on_rez: start.ran_on_rez,
                says: start.says,
                says_truncated: start.says_truncated,
                sleep: start.sleep,
                finished: start.finished,
            }
        } else {
            RegionScriptOutcome::Paused {
                queued_state_entry: start.queued_state_entry,
                queued_changed: start.queued_changed,
                queued_on_rez: start.queued_on_rez,
            }
        }
    }
}

/// Run one item's fresh start on the region's script thread without waiting
/// for it: `done` receives the outcome on the script thread when the start
/// ran or was refused (Q432c). `arrival` is what the load posts — the region
/// start's [`REGION_START_ARRIVAL`], or the agent-inventory rez's
/// [`rez_arrival`] (Q450b) — and `parcel_allows` is the parcel's answer:
/// false runs nothing, then or later, and keeps the events queued, as
/// `PauseForParcel` does at the pin. `sink` takes every drive's says on the
/// script thread; it must not wait on the frame.
///
/// The frame answers its own request loop while a start runs, so a
/// `state_entry` that makes a scene call is answered instead of the frame
/// waiting here for the reply it would need to answer with (D39: the frame
/// owns scene state, and the scene call waits on the frame). The caller
/// answers its own hold when this call is `Err`: the admission was refused
/// before the command was queued (an oversize source, a full queue, a
/// stopped thread), `done` does not run, and the refusal is the outcome.
///
/// `flags` are the stored item's flags and `layout` the region's engine
/// layout: the pin resolves the engine for each item it starts
/// (`SceneObjectPartInventory.cs` 551-553). A compile refusal on a script
/// the region routes to YEngine is [`RegionScriptOutcome::YEngineOnly`];
/// every other failure is [`RegionScriptOutcome::Refused`].
///
/// `facts` are the OSSL gate's host and item facts for the session
/// ([`gate_facts_from`], Q347), which the script thread holds for every
/// drive.
/// Ten arguments: the arrival is the fourth, the gate facts the ninth and
/// the completion callback the tenth, and every one of them names a
/// different part of the frame's view of one item's start.
///
/// The URL module is `None` until the region opens one with the
/// session (P4.F3.9, Q373): the frame's starts answer the pin's no-module
/// returns until the listener integration hands a bridge down.
#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_async(
    thread: &ScriptThread,
    item: RegionScriptItem,
    source: &[u8],
    arrival: StartArrival,
    parcel_allows: bool,
    sink: RegionSink,
    flags: u32,
    layout: EngineLayout,
    facts: Option<GateFacts>,
    done: Box<dyn FnOnce(RegionScriptOutcome) + Send>,
) -> Result<(), ScheduleError> {
    let routing = StartRouting {
        object: item.part_id,
        flags,
        layout,
    };
    thread.region_start_async(
        item.item_id,
        item.asset_id,
        source,
        arrival.change,
        arrival.post_on_rez,
        arrival.start_parameter,
        parcel_allows,
        sink,
        routing,
        facts,
        None,
        Box::new(move |start| {
            let outcome = match start {
                Ok(start) => RegionScriptOutcome::from_start(start, parcel_allows),
                Err(ScheduleError::Refused(refusal)) => RegionScriptOutcome::YEngineOnly(refusal),
                Err(error) => RegionScriptOutcome::Refused(error.to_string()),
            };
            done(outcome);
        }),
    )
}

/// The OSSL gate's host and item facts for one stored item (Q347, Q450b).
/// The pin reads them at the call, off the script's host and its inventory
/// row (`LSLSystemAPI.cs` 11746-11749): `m_host` is the `SceneObjectPart`
/// the item sits in, so the host owner is the part's `OwnerID` (what
/// `llGetOwner` answers, 1793) and the host position is the part's
/// `AbsolutePosition` — its world pose through the group's root, the one
/// [`crate::obb::world_pose`] gives. The item facts are the stored row's
/// owner, creator (through [`crate::object_properties::creator_uuid`], the
/// `CreatorIdentification` text the pin's `TaskInventoryItem.CreatorID`
/// carries), group and current permissions.
///
/// The caller hands over the part that holds the item and the live part
/// that is the group's root (from [`StoredScene::live_item`], Q450b), so a
/// rezzed object's item reads the same facts as an admitted group's. A
/// linkset member whose root no layer holds has no gate facts: the caller
/// drives the session with `None`, the nil host and no item, which refuses
/// the grants the part would have answered — as the pin's rootless group
/// refuses them.
pub(crate) fn gate_facts_from(
    part: &ObjectPart,
    root: &ObjectPart,
    item: &InventoryItem,
) -> GateFacts {
    let pose = crate::obb::world_pose(
        part.group_position,
        part.rotation,
        part.offset,
        part.shape.scale,
        part.parent_id,
        root.group_position,
        root.rotation,
    );
    GateFacts {
        host_owner: part.owner_id,
        host_position: pose.position,
        item: Some(ItemFacts {
            owner_id: item.owner_id,
            creator_id: crate::object_properties::creator_uuid(&item.creator_id),
            group_id: item.group_id,
            current_permissions: item.current_permissions,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture the region-start oracle writes at the pin records the
    /// LSL item type this module filters on.
    #[test]
    fn the_lsl_item_type_matches_the_pin_extract() {
        let text = include_str!("../../../fixtures/region-start/start.txt");
        let recorded: i64 = text
            .lines()
            .find_map(|line| line.strip_prefix("lsl-item-type "))
            .expect("the fixture records the LSL item type")
            .trim()
            .parse()
            .expect("the recorded item type is a number");
        assert_eq!(recorded, i64::from(INV_TYPE_LSL));
        assert!(text.contains("rule if (item.InvType == (int)InventoryType.LSL)"));
    }

    #[test]
    fn a_paused_record_keeps_the_queued_events() {
        let start = RegionStart {
            queued_state_entry: true,
            queued_changed: true,
            queued_on_rez: true,
            ran_state_entry: false,
            ran_changed: false,
            ran_on_rez: false,
            says: Vec::new(),
            says_truncated: false,
            sleep: 0.0,
            finished: false,
            paused: true,
            lane_parked: false,
            ran: Vec::new(),
            reset: false,
            timer_carried: false,
            listens: 0,
            head_outcome: ferroan_scripting::HeadOutcome::Stays,
            timer_request: None,
        };
        assert_eq!(
            RegionScriptOutcome::from_start(start, false),
            RegionScriptOutcome::Paused {
                queued_state_entry: true,
                queued_changed: true,
                queued_on_rez: true,
            }
        );
    }

    /// The gate's facts are read off the part and its group's root together
    /// (Q347, Q450b): the host owner is the part's own and not the root's,
    /// and the host position is the part's world pose — the root's position
    /// with the part's offset under the root's rotation — while the part's
    /// own group position plays no part in it. The item carries its own
    /// owner, creator, group and permissions. The gone-part and rootless
    /// cases no longer answer here: the frame reads the live layers through
    /// `StoredScene::live_item` (`the_live_item_reads_the_rezzed_part_and_
    /// its_root`), which carries `None` as the root for a child whose root
    /// is gone, and the frame then drives the session without facts — the
    /// nil host refuses the owner and creator grants those reads answered.
    #[test]
    fn the_gate_facts_come_off_the_part_and_its_root() {
        let root_owner = Uuid::from_u128(31);
        let child_owner = Uuid::from_u128(21);
        let item_owner = Uuid::from_u128(22);
        let item_group = Uuid::from_u128(23);

        let mut root = crate::xml::blank_part();
        root.parent_id = 0;
        root.owner_id = root_owner;
        root.group_position = [100.0, 200.0, 300.0];
        root.rotation = [0.0, 0.0, 0.0, 1.0];

        let mut child = crate::xml::blank_part();
        child.parent_id = 1;
        child.owner_id = child_owner;
        // A group position of its own, so a read that took the part's position
        // instead of the root's answers something else.
        child.group_position = [7.0, 8.0, 9.0];
        child.offset = [1.5, -2.5, 0.25];
        child.rotation = [0.0, 0.0, 0.0, 1.0];
        child.shape.scale = [2.0, 3.0, 4.0];

        let mut item = crate::xml::blank_item(1);
        item.owner_id = item_owner;
        item.creator_id = "00010203-0405-0607-0809-0a0b0c0d0e0f;the text after".to_owned();
        item.group_id = item_group;
        item.current_permissions = 0x0000_0005;

        let facts = gate_facts_from(&child, &root, &item);
        assert_eq!(
            facts.host_owner, child_owner,
            "the part's own owner, not the root's"
        );
        assert_eq!(
            facts.host_position,
            [101.5, 197.5, 300.25],
            "the root's position with the part's offset under the root's rotation, and not the part's own group position"
        );
        let held = facts.item.expect("the item is held");
        assert_eq!(held.owner_id, item_owner);
        assert_eq!(
            held.creator_id,
            Uuid::parse_str("00010203-0405-0607-0809-0a0b0c0d0e0f").unwrap(),
            "the text before the semicolon, and not the text after it"
        );
        assert_eq!(held.group_id, item_group);
        assert_eq!(held.current_permissions, 0x0000_0005);

        // The part asked for is the one whose facts are read: the root of
        // this group answers its own position and its own owner.
        let as_root = gate_facts_from(&root, &root, &item);
        assert_eq!(as_root.host_owner, root_owner);
        assert_eq!(as_root.host_position, [100.0, 200.0, 300.0]);
    }

    /// The frame's wiring end to end: [`gate_facts_from`] off a stored part
    /// and item, [`decide_async`] into a script thread holding the region's
    /// gate, and the gated call reading the owner those facts carry. The
    /// gate allows `osRegexIsMatch` to one owner and no one else, so the
    /// answer is 1 with the facts and the gate's denial without them. That
    /// is the difference the region frame's one call makes, and the one a
    /// hand-built `GateFacts` in `crates/ferroan-scripting/tests/regex_calls.rs`
    /// cannot show.
    #[test]
    fn the_frame_wiring_carries_the_owner_the_gate_grants() {
        let owner = Uuid::parse_str("00000000-0000-0000-0000-000000000347").unwrap();
        let part_id = Uuid::from_u128(61);
        let item_id = Uuid::from_u128(62);
        let mut part = crate::xml::blank_part();
        part.uuid = part_id;
        part.owner_id = owner;
        let mut row = crate::xml::blank_item(1);
        row.item_id = item_id;
        row.inv_type = INV_TYPE_LSL;
        row.owner_id = owner;
        part.items.push(row);
        let stored = &part.items[0];
        let facts = gate_facts_from(&part, &part, stored);

        let mut thread = ScriptThread::start().unwrap();
        let gate = ferroan_scripting::OsslGate::new(
            &ferroan_config::Config::parse(&format!("[OSSL]\nAllow_osRegexIsMatch = {owner}\n"))
                .expect("the [OSSL] text parses"),
        )
        .expect("the gate reads");
        thread.set_ossl_gate(std::sync::Arc::new(gate)).unwrap();

        let source =
            b"default { state_entry() { llSay(0, (string)osRegexIsMatch(\"abc\", \"b\")); } }";
        let layout = || EngineLayout::from_region("InWorldz.Phlox", true, true);
        // The first start holds the item on the thread, as the pin holds the
        // interpreter in `m_AllScripts`, so the second start uses another item.
        let item = |id: Uuid| RegionScriptItem {
            item_id: id,
            part_id,
            asset_id: Uuid::nil(),
        };
        let sink = || -> RegionSink {
            let (tx, _rx) = std::sync::mpsc::channel::<ferroan_scripting::RegionNote>();
            Box::new(move |note| {
                let _ = tx.send(note);
            })
        };

        let (tx, rx) = std::sync::mpsc::channel();
        let sent = decide_async(
            &thread,
            item(item_id),
            source,
            REGION_START_ARRIVAL,
            true,
            sink(),
            0,
            layout(),
            Some(facts),
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );
        sent.expect("the start is admitted");
        let outcome = rx.recv().expect("the start completes");
        match outcome {
            RegionScriptOutcome::Started { says, .. } => assert_eq!(
                says,
                vec![HostSay {
                    channel: 0,
                    message: b"1".to_vec(),
                }],
                "the owner's call ran and answered 1"
            ),
            other => panic!("the owner's call did not run: {other:?}"),
        }

        // The same start with the facts gone: the nil host owns nothing, so the
        // gate refuses the call and the script stops with the gate's own text.
        let (tx, rx) = std::sync::mpsc::channel();
        let sent = decide_async(
            &thread,
            item(Uuid::from_u128(63)),
            source,
            REGION_START_ARRIVAL,
            true,
            sink(),
            0,
            layout(),
            None,
            Box::new(move |outcome| {
                let _ = tx.send(outcome);
            }),
        );
        sent.expect("the second start is admitted");
        let outcome = rx.recv().expect("the second start completes");
        match outcome {
            RegionScriptOutcome::Refused(reason) => assert!(
                reason.contains("osRegexIsMatch permission denied"),
                "the refusal is the gate's: {reason}"
            ),
            other => panic!("the facts-less start did not stop: {other:?}"),
        }
        thread.stop().unwrap();
    }
}
