// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The inbound queue and its application: the posts the region's
//! workers and its circuits queue, the match that applies one to the
//! scene, a presence's attachment list and the avatar body state the
//! frame steps.
//!
//! Q795b moved these out of `crate::frame` and edited no body, so a
//! feature that edits one of them lands here and not in `frame.rs`,
//! and a merge that changes one of them lands here too. The split
//! command runs only against an unsplit `frame.rs`: once the move
//! has landed, main's `frame.rs` declares this module and the command
//! refuses it, so a later round resolves in the child modules, or
//! restores the `frame.rs` from before the declarations landed and
//! re-runs `split all`. Every item is
//! `pub(super)`, which is the visibility a private item of
//! `crate::frame` had before the move: the frame module and its
//! descendants, and no one else. The measurement behind the split and
//! the rest of the map are in
//! [docs/found/Q795.md](../../../../docs/found/Q795.md).

use super::*;

/// Posts with no answer. These share the bounded inbound queue.
pub(super) enum Inbound {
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
    /// `ParcelPropertiesUpdate` (Q647). The frame stores the edit's fields,
    /// sends the parcel's properties to every presence and re-sends the
    /// overlay when SoundLocal moved (`LandManagementModule.cs` 1648-1695).
    ParcelPropertiesUpdate {
        agent: Uuid,
        local_id: i32,
        args: crate::parcels::edit::LandUpdateArgs,
    },
    /// `LLClientView.SendParcelMediaUpdate` (Q661, 13081-13097): the
    /// `ParcelMediaUpdate` (420) for every root viewer stamped on `parcel`.
    /// The script row that calls it is P4.G10.5 (Q491),
    /// `llParcelMediaCommandList` (`LSL_Api.cs` 14242 and 14255).
    ParcelMediaUpdate(crate::parcel_media::SendParcelMediaUpdate),
    /// `LLClientView.SendParcelMediaCommand` (Q661, 13071-13079): the
    /// `ParcelMediaCommandMessage` (419) for every root viewer stamped on
    /// `parcel`. The script row that calls it is P4.G10.5 (Q491),
    /// `llParcelMediaCommandList` (`LSL_Api.cs` 14275 and 14282).
    ParcelMediaCommand(crate::parcel_media::SendParcelMediaCommand),
    /// `ParcelBuy` (Q659). The args are the packet's as
    /// `HandleParcelBuyRequest` (LLClientView.cs 8958-8966) passes them,
    /// with the circuit's own agent id. The frame runs
    /// `Scene.ProcessParcelBuy` (Scene.PacketHandlers.cs 301-313): the
    /// validate trigger, the buy phase's listeners, then the transfer handler
    /// (`LandManagementModule.cs` 1806-1864). The transfer's sends
    /// (1818-1819) and `SellLandObjects` are P5.38's, so a stored parcel goes
    /// out with no packet from this row.
    ParcelBuy {
        args: crate::parcels::buy::LandBuyArgs,
    },
    /// `ParcelSetOtherCleanTime` (Q647): the one field, behind the
    /// LandOptions gate, with no send (`LandManagementModule.cs` 2375-2390).
    ParcelCleanTime {
        agent: Uuid,
        local_id: i32,
        seconds: i32,
    },
    /// `ParcelDwellRequest` (Q654): the `ParcelDwellReply` for the addressed
    /// parcel, or silence when the parcel is missing, its `LandData` is null
    /// or the `[Dwell]` module is off (`DwellModule.cs` 92-106).
    ParcelDwellRequest {
        agent: Uuid,
        local_id: i32,
    },
    /// `ParcelDivide` (Q649): chop a proper subset of one parcel out. The four
    /// bounds are whole metres, as `HandleParcelDivide` (LLClientView.cs
    /// 10883-10890) rounds them. The frame stores the parent and the new
    /// parcel, sends each one's properties to the avatars over it and the
    /// overlay to every client (`LandManagementModule.cs` 1320-1322).
    ParcelDivide {
        agent: Uuid,
        west: i32,
        south: i32,
        east: i32,
        north: i32,
    },
    /// `ParcelInfoRequest` (Q701b): the requested parcel id, answered by a
    /// `ParcelInfoReply` from the 30-second cache or a fresh lookup
    /// (`LandManagementModule.cs` 2296-2373). The zero id, a failed parse, a
    /// foreign handle and an unmarked cell each answer nothing; two of them
    /// cache the pin's null — the failed parse and the foreign handle — while
    /// the zero id returns before the cache is touched (2298-2299) and the
    /// unmarked cell throws before the `Add` (2339).
    ParcelInfoRequest {
        agent: Uuid,
        parcel_id: Uuid,
    },
    /// `ParcelReturnObjects` (Q657): the parcel branch's local id and return
    /// type, the packet's owner list and task id list (`LLClientView.cs`
    /// 10975-10990). Each list rides at most 255 ids, the wire format's own
    /// u8 count. One post, no answer.
    ParcelReturnObjects {
        agent: Uuid,
        local_id: i32,
        return_type: u32,
        owner_ids: Vec<Uuid>,
        task_ids: Vec<Uuid>,
    },
    /// `ParcelAccessListUpdate` (Q651): the access and ban lists, as
    /// `ClientOnParcelAccessListUpdateRequest` (LandManagementModule.cs
    /// 683-730) reads them. One post, no answer: the pin's update path sends
    /// no packet. Each entry is the block's `(ID, Time)`; the block's own
    /// flags never reach a stored entry (LandObject.cs 1157-1162).
    ParcelAccessUpdate {
        agent: Uuid,
        flags: u32,
        transaction_id: Uuid,
        local_id: i32,
        entries: Vec<(Uuid, i32)>,
    },
    /// `ParcelSelectObjects` (Q705). The parcel's local id, the request type
    /// and the owner list (`LLClientView.cs` 10935-10949). The frame forces the
    /// matching prims onto the requester
    /// (`LandObject.SendForceObjectSelect` 1743-1780). One post, no answer.
    ParcelSelectObjects {
        agent: Uuid,
        local_id: i32,
        request_type: u32,
        return_ids: Vec<Uuid>,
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
    /// `ObjectBuy`. Every block in packet order: the addressed local id, the
    /// sale type and the price, with the packet's `CategoryID` — where a
    /// bought copy lands. The frame runs the money module's gates, the
    /// module's sale checks and `BuySellModule.BuyObject`'s branch per block:
    /// the original branch commits here, and the copy and contents branches
    /// send a job to the region's buy worker, which runs the asset store, the
    /// inventory writes and the task move. A refused block gets the alert the
    /// pin sends, and the module ignores `BuyObject`'s answer (861).
    ObjectBuy {
        agent: Uuid,
        category: Uuid,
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
    /// `AgentRequestSit`: the viewer asks to sit on the part `target` at
    /// `offset`. The frame runs `HandleAgentRequestSit` (3569-3605),
    /// `SendSitResponse` (3483-3567) and the `HandleAgentSit` (3795-3941) that
    /// call ends with (Q198a).
    SitRequest {
        agent: Uuid,
        target: Uuid,
        offset: [f32; 3],
    },
    /// `AgentSit`: the viewer confirms the sit. `SendSitResponse` already
    /// seated the avatar inline, so this is the child and already-seated guards
    /// and nothing else (`HandleAgentSit` 3797-3801).
    AgentSit {
        agent: Uuid,
    },
    /// `ISoundModule.TriggerSound` (`SoundModule.cs` 163–209) with its own
    /// seven arguments. A viewer's `SoundTrigger` reaches this through
    /// `HandleSoundTrigger` (`LLClientView.cs` 9516–9525), which replaces the
    /// packet's owner, object and parent with the circuit's agent id, so the
    /// circuit posts the agent for all three.
    SoundTrigger(crate::sound::TriggerSound),
    /// `ISoundModule.TriggerSoundLimited` (`SoundModule.cs` 427–454). The
    /// script rows that call it are P4.G10.2 (Q488) and P4.G20.2 (Q539).
    SoundTriggerLimited(crate::sound::TriggerSoundLimited),
    /// `ISoundModule.LoopSound` (`SoundModule.cs` 323–346 and 348–368). The
    /// script rows that call it are P4.S10 and P4.S20 (`llLoopSound`,
    /// `osLoopSound`).
    LoopSound(crate::sound::LoopSound),
    /// `ISoundModule.SendSound` (`SoundModule.cs` 370–425). The script rows
    /// that call it are P4.S10 and P4.S20 (`llPlaySounds`, `llTriggerSound`,
    /// `osPlaySound` and their link forms).
    SendSound(crate::sound::SendSound),
    /// `SceneObjectPart.AdjustSoundGain` (`SceneObjectPart.cs` 2209–2220), the
    /// gain change `llAdjustSoundVolume` and `osAdjustSoundVolume` reach
    /// (P4.S10 and P4.S20).
    AdjustSoundGain(crate::sound::GainChange),
    /// The (260) `refreshmapvisibility` estate command (Q740):
    /// `HandleEstateOwnerMessage`'s case at LLClientView.cs 11290-11316,
    /// past the estate gate the region's dispatch closure runs. The frame
    /// runs the case's own checks — the world map module, the shared
    /// cooldown static — the regeneration and the alert to `agent`. One
    /// inbound slot, no answer: the case replies to nothing but the alert,
    /// so a refused post is lost.
    RefreshMapVisibility {
        agent: Uuid,
    },
    /// The (203) `EstateCovenantRequest` (Q724):
    /// `HandleEstateCovenantRequest` (EstateManagementModule.cs 1922-1924)
    /// answers it with `SendEstateCovenantInformation`
    /// (LLClientView.cs 6679-6689), reading the live model and sending the
    /// reply to the requesting client only. No gate: the pin's case reads no
    /// permission and the packet's own `NeedValidateIDs` check ran at the
    /// circuit. One inbound slot, no answer: the reply rides the agent's
    /// feed, so a refused post is lost.
    EstateCovenantRequest {
        agent: Uuid,
    },
    /// A viewer's `ModifyLand` packet (Q624), one post per packet carrying
    /// every `ParcelData` block in packet order:
    /// `HandlerModifyLand` (`LLClientView.cs` 9283-9307) fires
    /// `OnModifyTerrain` once per block, and the circuit has already applied
    /// the pin's brush-size rule (the extended block's `BrushSize`, or
    /// `1 << min(ModifyBlock.BrushSize, 2)` when the packet carries none) and
    /// its empty-`ParcelData` return. The frame runs each block through
    /// `client_OnModifyTerrain`'s own cooldown, lock and point branch
    /// (`TerrainModule.cs` 1365-1431, 1537-1541). One inbound slot, no
    /// answer: the pin's handler replies to nothing but the viewer's terrain
    /// patches, which the check frame sends.
    ModifyTerrain {
        agent: Uuid,
        blocks: Vec<crate::terrain_brush::BrushInput>,
    },
    /// The viewer's terrain `bake` (Q739): an `EstateOwnerMessage` (260)
    /// whose method is `terrain` and whose first parameter block is `bake`
    /// (`LLClientView.cs` 11235-11247). One post, no answer: the pin's
    /// delegate returns nothing to the viewer. Both gates have already run
    /// on the region side — the packet's estate-command gate (11236) and
    /// `client_OnBakeTerrain`'s owner gate (`TerrainModule.cs` 1551) — so
    /// the frame thread runs `UpdateBakedMap` (752-759) and nothing else.
    BakeTerrain,
    /// A viewer's `RequestRegionInfo` (141), the Region tab's read (Q714):
    /// `HandleRequestRegionInfo` (`LLClientView.cs` 11352-11356) invokes
    /// `OnRegionInfoRequest`, which `EstateManagementModule`'s
    /// `EventManager_OnNewClient` (2333, wired at 2355) binds to
    /// `HandleRegionInfoRequest` (1894-1920). That builds one
    /// `RegionInfoForEstateMenuArgs` from `Scene.RegionInfo` and calls
    /// `remote_client.SendRegionInfoToEstateMenu(args)` (6635-6677), so the
    /// reply is one packet to the client that asked and to no one else. No
    /// estate gate runs on this path, unlike the (260) `getinfo` of P5.13c:
    /// the packet handler at 8527 registers for every UDP client and the
    /// handler reads no permission. One inbound slot, no answer: the packet
    /// is the reply, so a refused post is lost.
    RequestRegionInfo {
        agent: Uuid,
    },
}

/// `m_reprioritizationBusy` and the last position, draw and tick
/// `checkRePrioritization` compares (`ScenePresence.cs` 1226–1233).
pub(super) struct Interest {
    pub(super) busy: bool,
    pub(super) last_position: [f32; 3],
    pub(super) last_draw: f32,
    pub(super) last_ms: i64,
}

/// `ScenePresence.m_attachments` (300) and its `AttachmentsSyncLock` (302, made
/// in the constructor at 1183). The frame loop owns the scene, so the lock is
/// structural: it mirrors the C# `lock (m_attachments)` and keeps the list safe
/// if a later part reaches a presence off the frame thread. Its bound is one id,
/// `region.attachments` — 38 per presence, the pin's
/// `Constants.MaxAgentAttachments` (`OpenSim.Framework/Constants.cs` 33). P2.13c
/// adds the refusal; this part names the id, and `Scene::add_attachment` is the
/// list's only writer, so no restore, copy or load path can append behind it.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Default)]
pub(super) struct AttachmentList {
    pub(super) inner: Mutex<Vec<PresenceAttachment>>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl AttachmentList {
    pub(super) fn lock(&self) -> std::sync::MutexGuard<'_, Vec<PresenceAttachment>> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `ScenePresence.AddAttachment` (5858) on the list: append in insertion
    /// order. The C# also clears `gobj.IsDeleted` here, for an attachment that
    /// comes back from serialization after login; Ferroan has no attachment
    /// serialization at this part, so there is nothing to clear yet.
    pub(super) fn add(&self, attachment: PresenceAttachment) {
        self.lock().push(attachment);
    }

    /// `ScenePresence.GetAttachmentsCount` (5873). The C# reads `Count` outside
    /// the lock; the frame loop is single-threaded, so the lock is unobservable.
    pub(super) fn count(&self) -> usize {
        self.lock().len()
    }

    /// `ScenePresence.GetAttachments()` (5882): a copy in insertion order.
    pub(super) fn snapshot(&self) -> Vec<PresenceAttachment> {
        self.lock().clone()
    }

    /// `ScenePresence.GetAttachments(uint attachmentPoint)` (5893): the groups
    /// at one point, in insertion order, empty when none match. The C# guard
    /// `if (attachmentPoint >= 0)` is a tautology for a `uint`; the point is a
    /// byte here, so every value is in range and the filter always runs.
    pub(super) fn at_point(&self, point: u8) -> Vec<PresenceAttachment> {
        self.lock()
            .iter()
            .copied()
            .filter(|attachment| attachment.point == point)
            .collect()
    }

    /// Lift the attachment `root` carries, returning whether it was worn. The
    /// C# `RemoveAttachment` (5991) takes the lock at 5993 and does
    /// `m_attachments.Remove(gobj)` at 5994, which drops the first equal entry
    /// of a `List<SceneObjectGroup>` (300) and no others; this drops every
    /// entry carrying the root. The two agree on every state the pin can reach,
    /// because `AddAttachment` (5858) has one caller, `AttachmentsModule.cs`
    /// 1152, reached only behind the duplicate refusal at 681–691, so no root
    /// is ever listed twice — and the all-form is what keeps this list agreeing
    /// with the registry, which is keyed by root alone, so a root seated twice
    /// has one mark and not two. Recorded in `docs/found/Q571a.md`. The C# also
    /// ends with `EndAttachmentPhysics` (5996); the physics half is P2.13c/d, so
    /// this part only lifts the list entry.
    pub(super) fn remove(&self, root: u32) -> bool {
        let mut list = self.lock();
        let before = list.len();
        list.retain(|attachment| attachment.root_local_id != root);
        list.len() != before
    }

    /// `ScenePresence.ClearAttachments` (6002): lift every entry. As with
    /// `remove`, the `EndAttachmentPhysics` tail is P2.13c/d.
    pub(super) fn clear(&self) -> Vec<PresenceAttachment> {
        let mut list = self.lock();
        std::mem::take(&mut *list)
    }
}

pub(super) struct Avatar {
    pub(super) pose: Presence,
    pub(super) body: Body,
    /// `ScenePresence.Overrides` (`ScenePresence.cs` 1187-1188 at Pin10,
    /// created beside the animator): the movement-state overrides scripts set
    /// (Q476, P4.G9.2). Runtime presence state like the animator's — the pin
    /// never stores it — and it leaves with the presence.
    pub(super) overrides: AnimationOverrides,
    /// `ScenePresence`'s health, heal rate and invulnerability (Q572): 391–393,
    /// 598 and 1316. The heal tick reads it every frame and the door writes it.
    pub(super) health: AvatarHealth,
    pub(super) gate: ChildGate,
    /// `ScenePresence.PresenceType` (`ScenePresence.cs` 130–137), whose setter
    /// sets `IsNPC`. `Avatar::new` leaves it at [`PresenceType::User`], which is
    /// every presence the admission, hop and view-child paths seat, and `AddNpc`
    /// and the create are the only writers of [`PresenceType::Npc`] (Q627,
    /// Q628). An NPC has no viewer circuit, so no hop or child of it can carry
    /// the kind.
    pub(super) presence: crate::npc::PresenceType,
    /// The NPC seat state (Q628): the look and the local id a created NPC
    /// carries on its presence, as `ScenePresence.Appearance` (set by
    /// `AddNewAgent` from the circuit data, `Scene.cs` 3436) and
    /// `ScenePresence.LocalId` (`ScenePresence.cs` 1204) do for every
    /// presence. `None` for every presence the admission, hop and view-child
    /// paths seat; [`Scene::create_npc`] is the only writer.
    pub(super) npc: Option<NpcSeat>,
    /// `ScenePresence.currentParcelUUID`. Stamped at `CompleteMovement`
    /// from the parcel under the avatar, and again when a land update or a
    /// move of more than half a metre names a different parcel. Absent when
    /// no land is loaded, the position has none, or `MakeChildAgent` has
    /// zeroed it.
    pub(super) parcel: Option<Uuid>,
    /// `ScenePresence.m_currentParcelHide`, set with the parcel id.
    /// `ParcelHideThisAvatar` reads this and does not scan the land.
    pub(super) parcel_hide: bool,
    /// `ScenePresence.posLastMove`. Starts at the pose this avatar was built with.
    pub(super) last_move: [f32; 3],
    pub(super) interest: Interest,
    /// Circuit generation that seated this presence. A later generation's
    /// remove leaves it in place.
    pub(super) owner: Uuid,
    /// `ScenePresence.ParentPart`, `ParentID` and the seat offset `m_pos`, when
    /// the avatar sits on a prim's sit target (Q198a). `None` stands, or sits
    /// on the ground (`Body::seated`), which is not an object seat.
    pub(super) seat: Option<crate::sit::ObjectSeat>,
    #[cfg_attr(not(test), allow(dead_code))]
    /// `ScenePresence.m_attachments`, the groups this presence wears (Q571a).
    pub(super) attachments: AttachmentList,
    #[cfg_attr(not(test), allow(dead_code))]
    /// `ScenePresence.GotAttachmentsData` (88). P2.13f's receiver sets it and
    /// nothing reads it at Pin10 — its one read, `if(!GotAttachmentsData)` at
    /// 4291, sits inside the block comment at 4290–4298 — so no arrival waits on
    /// it and this part only declares the field.
    pub(super) got_attachments_data: bool,
}

/// The tests' two-argument entry: a post with no heightmap, as every post
/// but Q624's `ModifyTerrain` takes. A test that writes terrain goes through
/// [`apply_inbound`] with the map.
#[cfg(test)]
pub(super) fn apply(post: Inbound, scene: &mut Scene) {
    apply_inbound(post, scene, None);
}

/// One inbound post, with or without the frame's heightmap. The map rides
/// only the posts that write terrain (Q624's `ModifyTerrain`); the tests'
/// posts do not, and [`apply`] is their two-argument entry.
pub(super) fn apply_inbound(post: Inbound, scene: &mut Scene, map: Option<&mut Heightmap>) {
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
            let applied = scene
                .presences
                .get_mut(&agent)
                .map(|avatar| avatar.body.apply(&update, &mut avatar.pose));
            // `HandleAgentUpdate` (2831-2843): the STAND_UP control runs the
            // pin's full `StandUp`, which releases the object seat and its
            // claim and broadcasts the corrected block (3420-3426). The body's
            // CONTROL_STAND_UP branch clears only the body's flags, so a
            // stand-up that left the seat reference bound is reconciled here —
            // after `apply`, whose drop and movement-significance gates decide
            // whether the branch ran at all. A ground sitter, a dropped
            // update and a standing avatar all match the seat state, and the
            // reconciliation does nothing for them.
            if update.control_flags & crate::motion::CONTROL_STAND_UP != 0 {
                scene.release_object_seat_after_stand(agent);
            }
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
        Inbound::ObjectBuy {
            agent,
            category,
            blocks,
        } => scene.buy_object(agent, category, &blocks),
        Inbound::ParcelPropertiesUpdate {
            agent,
            local_id,
            args,
        } => scene.apply_parcel_properties(agent, local_id, &args),
        Inbound::ParcelMediaUpdate(request) => scene.send_parcel_media_update(&request),
        Inbound::ParcelMediaCommand(request) => scene.send_parcel_media_command(&request),
        Inbound::ParcelBuy { args } => scene.apply_parcel_buy(args),
        Inbound::ParcelCleanTime {
            agent,
            local_id,
            seconds,
        } => scene.apply_parcel_clean_time(agent, local_id, seconds),
        Inbound::ParcelDwellRequest { agent, local_id } => {
            scene.answer_parcel_dwell(agent, local_id)
        }
        Inbound::ParcelDivide {
            agent,
            west,
            south,
            east,
            north,
        } => scene.apply_parcel_divide(agent, west, south, east, north),
        Inbound::ParcelInfoRequest { agent, parcel_id } => {
            scene.apply_parcel_info_request(agent, parcel_id, Instant::now())
        }
        Inbound::ParcelReturnObjects {
            agent,
            local_id,
            return_type,
            owner_ids,
            task_ids,
        } => scene.return_objects_in_parcel(agent, local_id, return_type, &owner_ids, &task_ids),
        Inbound::ParcelAccessUpdate {
            agent,
            flags,
            transaction_id,
            local_id,
            entries,
        } => scene.apply_access_list_update(agent, flags, transaction_id, local_id, &entries),
        Inbound::ModifyTerrain { agent, blocks } => scene.apply_modify_terrain(agent, &blocks, map),
        Inbound::BakeTerrain => scene.apply_bake_terrain(map.as_deref()),
        Inbound::ParcelSelectObjects {
            agent,
            local_id,
            request_type,
            return_ids,
        } => scene.apply_parcel_select_objects(agent, local_id, request_type, &return_ids),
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
        Inbound::SoundTrigger(sound) => scene.trigger_sound(&sound),
        Inbound::SoundTriggerLimited(limited) => scene.trigger_sound_limited(&limited),
        Inbound::LoopSound(sound) => scene.loop_sound(&sound),
        Inbound::SendSound(sound) => scene.send_sound(&sound),
        Inbound::AdjustSoundGain(change) => scene.adjust_sound_gain(&change),
        Inbound::RefreshMapVisibility { agent } => scene.refresh_map_visibility(agent),
        Inbound::EstateCovenantRequest { agent } => scene.estate_covenant_request(agent),
        Inbound::RequestRegionInfo { agent } => scene.send_region_info_to_client(agent),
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
        Inbound::SitRequest {
            agent,
            target,
            offset,
        } => scene.sit_request(agent, target, offset),
        Inbound::AgentSit { agent } => scene.agent_sit(agent),
    }
}

impl Avatar {
    pub(super) fn new(agent: Uuid, pose: Presence, fly_slow: bool) -> Self {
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
            overrides: AnimationOverrides::default(),
            // 1243: the constructor's `HealRate = 0.5f`, with the frame's own
            // `FrameTime` as `Scene.FrameTime` (1047–1048).
            health: AvatarHealth::new(FRAME_TIME),
            gate: ChildGate::default(),
            presence: crate::npc::PresenceType::default(),
            npc: None,
            parcel: None,
            parcel_hide: false,
            last_move: pose.position,
            interest,
            owner: Uuid::nil(),
            seat: None,
            attachments: AttachmentList::default(),
            got_attachments_data: false,
        }
    }
}
