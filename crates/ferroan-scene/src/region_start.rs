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

/// Run one item's fresh region start on the region's script thread without
/// waiting for it: `done` receives the outcome on the script thread when the
/// start ran or was refused (Q432c). The change is `CHANGED_REGION_START`,
/// and `parcel_allows` is the parcel's answer: false runs nothing, then or
/// later, and keeps the events queued, as `PauseForParcel` does at the pin.
/// `sink` takes every drive's says on the script thread; it must not wait on
/// the frame.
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
/// ([`gate_facts`], Q347), which the script thread holds for every drive.
/// Nine arguments: the gate facts are the eighth and the completion the
/// ninth, and every one of them names a different part of the frame's view
/// of one item's start.
#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_async(
    thread: &ScriptThread,
    item: RegionScriptItem,
    source: &[u8],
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
        CHANGED_REGION_START,
        parcel_allows,
        sink,
        routing,
        facts,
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
            lane_parked: false,
            ran: Vec::new(),
            head_outcome: ferroan_scripting::HeadOutcome::Stays,
            timer_request: None,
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

    /// The gate's facts are read off the part and its group's root together
    /// (Q347): the host owner is the part's own and not the root's, and the
    /// host position is the part's world pose — the root's position with the
    /// part's offset under the root's rotation — while the part's own group
    /// position plays no part in it. The item carries its own owner, creator,
    /// group and permissions. A part no group holds, and a group whose root is
    /// gone, answer `None`, which drives the session with the nil host and
    /// refuses the owner and creator grants those reads would have answered.
    #[test]
    fn the_gate_facts_come_off_the_part_and_its_root() {
        let root_id = Uuid::from_u128(11);
        let child_id = Uuid::from_u128(12);
        let root_owner = Uuid::from_u128(31);
        let child_owner = Uuid::from_u128(21);
        let item_owner = Uuid::from_u128(22);
        let item_group = Uuid::from_u128(23);

        let mut root = crate::xml::blank_part();
        root.uuid = root_id;
        root.parent_id = 0;
        root.owner_id = root_owner;
        root.group_position = [100.0, 200.0, 300.0];
        root.rotation = [0.0, 0.0, 0.0, 1.0];

        let mut child = crate::xml::blank_part();
        child.uuid = child_id;
        child.parent_id = 1;
        child.owner_id = child_owner;
        // A group position of its own, so a read that took the part's position
        // instead of the root's answers something else.
        child.group_position = [7.0, 8.0, 9.0];
        child.offset = [1.5, -2.5, 0.25];
        child.rotation = [0.0, 0.0, 0.0, 1.0];
        child.shape.scale = [2.0, 3.0, 4.0];

        let mut item = crate::xml::blank_item(1);
        item.item_id = Uuid::from_u128(41);
        item.owner_id = item_owner;
        item.creator_id = "00010203-0405-0607-0809-0a0b0c0d0e0f;the text after".to_owned();
        item.group_id = item_group;
        item.current_permissions = 0x0000_0005;

        let groups = [ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        }];

        let facts = gate_facts(&groups, child_id, &item).expect("the part and its root are held");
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

        // The part asked for is the one whose facts are read: the root of this
        // group answers its own position and its own owner.
        let as_root = gate_facts(&groups, root_id, &item).expect("the root is held");
        assert_eq!(as_root.host_owner, root_owner);
        assert_eq!(as_root.host_position, [100.0, 200.0, 300.0]);

        // A part no group holds, and a group whose root is gone: its only part
        // is a child, so nothing in it answers `parent_id == 0`.
        assert!(gate_facts(&groups, Uuid::nil(), &item).is_none());
        let mut no_root_part = crate::xml::blank_part();
        no_root_part.uuid = Uuid::from_u128(51);
        no_root_part.parent_id = 1;
        let rootless = [ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![no_root_part],
        }];
        assert!(gate_facts(&rootless, Uuid::from_u128(51), &item).is_none());
        let empty = [ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: Vec::new(),
        }];
        assert!(gate_facts(&empty, Uuid::from_u128(51), &item).is_none());
    }

    /// The frame's wiring end to end: [`gate_facts`] off a stored part and
    /// item, [`decide_async`] into a script thread holding the region's gate, and the
    /// gated call reading the owner those facts carry. The gate allows
    /// `osRegexIsMatch` to one owner and no one else, so the answer is 1 with
    /// the facts and the gate's denial without them. That is the difference the
    /// region frame's one call makes, and the one a hand-built `GateFacts` in
    /// `crates/ferroan-scripting/tests/regex_calls.rs` cannot show.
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
        let groups = [ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }];
        let stored = &groups[0].parts[0].items[0];
        let facts = gate_facts(&groups, part_id, stored).expect("the part and its root");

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
        // [`decide_async`] hands the outcome to `done` on the script thread;
        // this test waits for each start through the channel, one at a time,
        // as the synchronous start it was written against answered.
        let decide = |item_id: Uuid, facts: Option<GateFacts>| -> RegionScriptOutcome {
            let (tx, rx) = std::sync::mpsc::channel();
            decide_async(
                &thread,
                item(item_id),
                source,
                true,
                sink(),
                0,
                layout(),
                facts,
                Box::new(move |outcome| {
                    let _ = tx.send(outcome);
                }),
            )
            .expect("the start schedules");
            rx.recv().expect("the start answers")
        };

        let outcome = decide(item_id, Some(facts));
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
        let outcome = decide(Uuid::from_u128(63), None);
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
