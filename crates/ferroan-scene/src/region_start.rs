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

//! One loaded prim's LSL item at a fresh region start.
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

use crate::objects::{InventoryItem, ObjectGroup};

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

/// What the frame answered for one item at the fresh region start.
#[derive(Debug, PartialEq)]
pub enum RegionScriptOutcome {
    /// The item ran its region start on the script thread: `state_entry`
    /// and, when the state has `changed()`, `changed(0x400)`. `says` are
    /// the `llSay` calls the start's first drive made, in order, stopped
    /// after `ferroan_scripting::START_SAYS` says with `says_truncated`;
    /// the sink the caller passed was handed the same says, and is handed
    /// every later drive's. The instance stays held on the script thread by
    /// the item id, as the pin keeps the interpreter in `m_AllScripts`.
    /// `sleep` is the seconds the engine holds the script for when a sleep
    /// parked it, and `finished` says the start sequence ran to its end; a
    /// start that is not finished is driven on by the script thread's own
    /// scheduler loop.
    Started {
        ran_state_entry: bool,
        ran_changed: bool,
        says: Vec<HostSay>,
        says_truncated: bool,
        /// The seconds the engine holds the script for: a sleep the start
        /// left parks it until the scheduler serves the wake. `0.0` is not
        /// parked.
        sleep: f32,
        /// The start sequence ran to its end.
        finished: bool,
    },
    /// The parcel does not allow the script here. The script is paused,
    /// never stopped or reset, with those events queued: `queued_state_entry`
    /// and, when the state has `changed()`, `queued_changed`. The instance
    /// stays held with its queued events, so a later start has the session
    /// to resume; delivery of the queued events is a later row.
    Paused {
        queued_state_entry: bool,
        queued_changed: bool,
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
                says: start.says,
                says_truncated: start.says_truncated,
                sleep: start.sleep,
                finished: start.finished,
            }
        } else {
            RegionScriptOutcome::Paused {
                queued_state_entry: start.queued_state_entry,
                queued_changed: start.queued_changed,
            }
        }
    }
}

/// Run one item's fresh region start on the region's script thread. The
/// change is `CHANGED_REGION_START`, and `parcel_allows` is the parcel's
/// answer: false runs nothing, then or later, and keeps the events queued,
/// as `PauseForParcel` does at the pin. `sink` takes every drive's says on
/// the script thread; it must not wait on the frame, which waits here for
/// the reply.
///
/// `flags` are the stored item's flags and `layout` the region's engine
/// layout: the pin resolves the engine for each item it starts
/// (`SceneObjectPartInventory.cs` 551-553). A compile refusal on a script
/// the region routes to YEngine is [`RegionScriptOutcome::YEngineOnly`];
/// every other failure is [`RegionScriptOutcome::Refused`].
///
/// `facts` are the OSSL gate's host and item facts for the session
/// ([`gate_facts`], Q347), which the script thread holds for every drive.
/// Eight arguments: the gate facts are the eighth, and every one of them
/// names a different part of the frame's view of one item's start.
#[allow(clippy::too_many_arguments)]
pub(crate) fn decide(
    thread: &ScriptThread,
    item: RegionScriptItem,
    source: &[u8],
    parcel_allows: bool,
    sink: RegionSink,
    flags: u32,
    layout: EngineLayout,
    facts: Option<GateFacts>,
) -> RegionScriptOutcome {
    let routing = StartRouting {
        object: item.part_id,
        flags,
        layout,
    };
    match thread.region_start_with(
        item.item_id,
        item.asset_id,
        source,
        CHANGED_REGION_START,
        parcel_allows,
        sink,
        routing,
        facts,
    ) {
        Ok(start) => RegionScriptOutcome::from_start(start, parcel_allows),
        Err(ScheduleError::Refused(refusal)) => RegionScriptOutcome::YEngineOnly(refusal),
        Err(error) => RegionScriptOutcome::Refused(error.to_string()),
    }
}

/// The stored item, as the frame sees it now: `Some` when the part and the
/// item are still stored, `None` when either is gone. A fresh start does
/// not start an item whose `ScriptRunning` flag is off, and it reads the
/// item's flags for the engine routing.
pub(crate) fn stored_item(
    groups: &[ObjectGroup],
    part_id: Uuid,
    item_id: Uuid,
) -> Option<&InventoryItem> {
    for group in groups {
        for part in &group.parts {
            if part.uuid != part_id {
                continue;
            }
            return part.items.iter().find(|item| item.item_id == item_id);
        }
    }
    None
}

/// The OSSL gate's host and item facts for one stored item (Q347). The pin
/// reads them at the call, off the script's host and its inventory row
/// (`LSLSystemAPI.cs` 11746-11749): `m_host` is the `SceneObjectPart` the
/// item sits in, so the host owner is the part's `OwnerID` (what
/// `llGetOwner` answers, 1793) and the host position is the part's
/// `AbsolutePosition` — its world pose through the group's root, the one
/// [`crate::obb::world_pose`] gives. The item facts are the stored row's
/// owner, creator (through [`crate::object_properties::creator_uuid`], the
/// `CreatorIdentification` text the pin's `TaskInventoryItem.CreatorID`
/// carries), group and current permissions.
///
/// `None` when the part or the group's root is gone: the caller does not
/// start those items anyway, and a session that somehow runs without its
/// part drives with the nil host and no item, which refuses the grants the
/// part would have answered.
pub(crate) fn gate_facts(
    groups: &[ObjectGroup],
    part_id: Uuid,
    item: &InventoryItem,
) -> Option<GateFacts> {
    for group in groups {
        let Some(part) = group.parts.iter().find(|part| part.uuid == part_id) else {
            continue;
        };
        let Some(root) = group.parts.iter().find(|part| part.parent_id == 0) else {
            continue;
        };
        let pose = crate::obb::world_pose(
            part.group_position,
            part.rotation,
            part.offset,
            part.shape.scale,
            part.parent_id,
            root.group_position,
            root.rotation,
        );
        return Some(GateFacts {
            host_owner: part.owner_id,
            host_position: pose.position,
            item: Some(ItemFacts {
                owner_id: item.owner_id,
                creator_id: crate::object_properties::creator_uuid(&item.creator_id),
                group_id: item.group_id,
                current_permissions: item.current_permissions,
            }),
        });
    }
    None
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
            ran_state_entry: false,
            ran_changed: false,
            says: Vec::new(),
            says_truncated: false,
            sleep: 0.0,
            finished: false,
            paused: true,
        };
        assert_eq!(
            RegionScriptOutcome::from_start(start, false),
            RegionScriptOutcome::Paused {
                queued_state_entry: true,
                queued_changed: true,
            }
        );
    }

    #[test]
    fn an_item_lookup_needs_the_part_and_the_item() {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(5);
        let mut item = crate::xml::blank_item(1);
        item.item_id = Uuid::from_u128(9);
        item.inv_type = INV_TYPE_LSL;
        part.items.push(item);
        let groups = [ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let part_id = groups[0].parts[0].uuid;
        let item_id = groups[0].parts[0].items[0].item_id;
        let found = stored_item(&groups, part_id, item_id).map(|item| item.item_id);
        assert_eq!(found, Some(item_id));
        assert!(stored_item(&groups, part_id, item_id).unwrap().running);
        assert!(stored_item(&groups, Uuid::nil(), item_id).is_none());
        assert!(stored_item(&groups, part_id, Uuid::nil()).is_none());
    }
}
