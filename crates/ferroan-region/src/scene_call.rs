// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The scene-call dispatch: the match that posts one `SceneCall` to
//! the frame and answers it, and the conversion helpers the match
//! arms and the circuit's own calls read.
//!
//! Q795d moved these out of the region binary's `main.rs` and edited
//! no body, so a feature that edits one of them lands here and not
//! in `main.rs`, and a merge that changes one of them lands here too.
//! The split command runs only against an unsplit `main.rs`: once the
//! move has landed, main's `main.rs` declares this module and the
//! command refuses it, so a later round resolves in the child
//! modules, or restores the `main.rs` from before the declarations
//! landed and re-runs `split-region all`. Every item is
//! `pub(super)`, which is the visibility a private item of the crate
//! root had before the move: the whole binary, and no one outside
//! it. The measurement behind the split and the rest of the map are
//! in [docs/found/Q795.md](../../../docs/found/Q795.md).

use super::*;
use ferroan_client::AddedPrim;
use ferroan_client::AppearanceUpdate;
use ferroan_client::ExtraPhysicsUpdate;
use ferroan_client::FlagUpdate;
use ferroan_client::ObjectEdit;
use ferroan_client::PermissionUpdate;
use ferroan_client::SceneCall;
use ferroan_client::ShapeUpdate;

pub(super) fn motion_of(update: ferroan_client::AgentMotionUpdate) -> ferroan_scene::MotionUpdate {
    ferroan_scene::MotionUpdate {
        now_ms: ferroan_scene::clock_ms(update.received),
        sequence: update.sequence,
        child: update.child,
        in_transit: update.in_transit,
        body_rotation: update.body_rotation,
        head_rotation: update.head_rotation,
        state: update.state,
        camera_center: update.camera_center,
        camera_at: update.camera_at,
        camera_left: update.camera_left,
        camera_up: update.camera_up,
        far: update.far,
        control_flags: update.control_flags,
        flags: update.flags,
    }
}

pub(super) fn rez_of(added: AddedPrim) -> ferroan_scene::RezRequest {
    ferroan_scene::RezRequest {
        group: added.group,
        pcode: added.pcode,
        state: added.state,
        path_curve: added.path_curve,
        profile_curve: added.profile_curve,
        path_begin: added.path_begin,
        path_end: added.path_end,
        path_scale_x: added.path_scale_x,
        path_scale_y: added.path_scale_y,
        path_shear_x: added.path_shear_x,
        path_shear_y: added.path_shear_y,
        path_twist: added.path_twist,
        path_twist_begin: added.path_twist_begin,
        path_radius_offset: added.path_radius_offset,
        path_taper_x: added.path_taper_x,
        path_taper_y: added.path_taper_y,
        path_revolutions: added.path_revolutions,
        path_skew: added.path_skew,
        profile_begin: added.profile_begin,
        profile_end: added.profile_end,
        profile_hollow: added.profile_hollow,
        ray_start: added.ray_start,
        ray_end: added.ray_end,
        ray_target: added.ray_target,
        ray_end_is_intersection: added.ray_end_is_intersection,
        scale: added.scale,
        rotation: added.rotation,
        add_flags: added.add_flags,
    }
}

/// One circuit call onto the frame. Nothing here waits for the frame thread.
pub(super) fn scene_call(frame: &TerrainFrame, agent: Uuid, call: SceneCall) -> SceneAnswer {
    match call {
        SceneCall::Pose(pose, owner) => answered(
            frame.post_login(
                agent,
                ferroan_scene::Presence {
                    position: pose.position,
                    rotation: pose.rotation,
                    velocity: pose.velocity,
                    control_flags: pose.control_flags,
                    draw_distance: pose.draw_distance,
                },
                owner,
            ),
            |stored| Ok(pose_reply(stored)),
        ),
        SceneCall::Teleport(request) => answered(
            frame.teleport_local(
                agent,
                ferroan_scene::LocalTeleport {
                    position: request.position,
                    look_at: request.look_at,
                    half_height: request.half_height,
                    default_landing: request.default_landing,
                    size_x: request.size_x,
                    size_y: request.size_y,
                    flags: request.flags,
                },
            ),
            |stored| {
                Ok(SceneReply::Moved(ferroan_client::SceneMove {
                    position: stored.pose.position,
                    look_at: stored.look_at,
                    flags: stored.flags,
                }))
            },
        ),
        SceneCall::Complete(pose) => answered(
            frame.complete_hop(
                agent,
                ferroan_scene::HopReturn {
                    position: pose.position,
                    look_at: pose.look_at,
                    data: ferroan_scene::ReturnData {
                        velocity: pose.velocity,
                        far: pose.far,
                        body_rotation: pose.body_rotation,
                        head_rotation: pose.head_rotation,
                        control_flags: pose.control_flags,
                        always_run: pose.always_run,
                        animations: scene_animations(pose.animations),
                    },
                },
            ),
            |stored| Ok(pose_reply(stored)),
        ),
        SceneCall::Arrive(pose, look_at) => answered(
            frame.arrive(
                agent,
                ferroan_scene::Presence {
                    position: pose.position,
                    rotation: pose.rotation,
                    velocity: pose.velocity,
                    control_flags: pose.control_flags,
                    draw_distance: pose.draw_distance,
                },
                look_at,
            ),
            |stored| Ok(pose_reply(stored)),
        ),
        SceneCall::InitialLand => answered(frame.initial_land(agent), |()| Ok(SceneReply::Applied)),
        // `ClientSendDetailedEstateData` (Q715): the frame queues the
        // `estateupdateinfo` packet and the four `setaccess` lists onto this
        // viewer's own feed before it answers, so the post is applied and the
        // count carries nothing the circuit reads. The gate ran in the
        // login-scene closure, as the pin's runs in `HandleEstateOwnerMessage`
        // before it raises the event.
        SceneCall::EstateInfoRequest { invoice } => {
            answered(frame.estate_floater(agent, invoice), |_queued| {
                Ok(SceneReply::Applied)
            })
        }
        SceneCall::Read => answered(frame.presence(agent), |stored| {
            Ok(stored.map_or(SceneReply::Missing, pose_reply))
        }),
        SceneCall::Departure => answered(frame.departure(agent), |departure| {
            let departure = departure.map_or(
                ferroan_client::SceneDeparture {
                    flying: false,
                    pose: ferroan_client::HopPose::default(),
                },
                |departure| ferroan_client::SceneDeparture {
                    flying: departure.flying,
                    pose: ferroan_client::HopPose {
                        always_run: departure.always_run,
                        center: departure.camera_center,
                        head_rotation: departure.head_rotation,
                        body_rotation: departure.body_rotation,
                        animations: agent_animations(departure.animations),
                    },
                },
            );
            Ok(SceneReply::Departure(departure))
        }),
        SceneCall::Places(ids) => answered(frame.chat_positions(&ids), |places| {
            Ok(SceneReply::Places(places))
        }),
        SceneCall::AgentUpdate(update) => queued(frame.agent_update(agent, motion_of(update))),
        SceneCall::AlwaysRun(always_run) => queued(frame.set_always_run(agent, always_run)),
        SceneCall::AgentAnimation(changes) => queued(frame.agent_animation(agent, changes)),
        SceneCall::SetAppearance(input) => queued(frame.set_appearance(agent, input)),
        SceneCall::HandshakeReply(flags) => queued(frame.handshake_reply(agent, flags)),
        SceneCall::ParcelRequest(query) => answered(
            frame.parcel_request(
                agent,
                ferroan_scene::parcels::PropertiesRequest {
                    west: query.west,
                    south: query.south,
                    east: query.east,
                    north: query.north,
                    sequence_id: query.sequence_id,
                    snap_selection: query.snap_selection,
                },
            ),
            |()| Ok(SceneReply::Applied),
        ),
        SceneCall::PropertiesFamily {
            object_id,
            request_flags,
        } => queued(frame.properties_family(agent, object_id, request_flags)),
        SceneCall::ObjectSelect(local_ids) => queued(frame.object_select(agent, local_ids)),
        SceneCall::DeRezDelete {
            destination_id,
            local_ids,
        } => queued(frame.derez_delete(agent, destination_id, local_ids)),
        SceneCall::DeRezTake {
            take_copy,
            destination_id,
            local_ids,
        } => queued(frame.derez_take(agent, take_copy, destination_id, local_ids)),
        SceneCall::ObjectAdd(request) => queued(frame.object_add(agent, rez_of(request))),
        SceneCall::RezObject(rez) => queued(frame.rez_object(
            ferroan_scene::inventory_rez::RezObjectRequest {
                agent,
                item_id: rez.item_id,
                group: rez.group,
                ray_start: rez.ray_start,
                ray_end: rez.ray_end,
                ray_target: rez.ray_target,
                ray_end_is_intersection: rez.ray_end_is_intersection,
                rez_selected: rez.rez_selected,
            },
        )),
        SceneCall::InventoryOffer(offer) => queued(frame.offer_item(agent, offer)),
        SceneCall::ObjectName(edits) => queued(frame.object_name(agent, edits)),
        SceneCall::ObjectDescription(edits) => queued(frame.object_description(agent, edits)),
        SceneCall::ObjectSaleInfo(blocks) => queued(frame.object_sale_info(agent, blocks)),
        SceneCall::ObjectBuy { category, blocks } => {
            queued(frame.object_buy(agent, category, blocks))
        }
        SceneCall::ParcelPropertiesUpdate { local_id, args } => {
            queued(frame.parcel_properties_update(agent, local_id, args))
        }
        SceneCall::ParcelBuy(args) => queued(frame.parcel_buy(args)),
        SceneCall::ParcelSetOtherCleanTime { local_id, seconds } => {
            queued(frame.parcel_clean_time(agent, local_id, seconds))
        }
        SceneCall::ParcelDwellRequest { local_id } => {
            queued(frame.parcel_dwell_request(agent, local_id))
        }
        SceneCall::ParcelDivide {
            west,
            south,
            east,
            north,
        } => queued(frame.parcel_divide(agent, west, south, east, north)),
        SceneCall::ParcelInfoRequest(parcel_id) => {
            queued(frame.parcel_info_request(agent, parcel_id))
        }
        SceneCall::ParcelReturnObjects {
            local_id,
            return_type,
            owner_ids,
            task_ids,
        } => queued(frame.parcel_return_objects(agent, local_id, return_type, owner_ids, task_ids)),
        SceneCall::ParcelAccessRequest { local_id } => {
            answered(frame.parcel_access_request(agent, local_id), |()| {
                Ok(SceneReply::Applied)
            })
        }
        SceneCall::ParcelAccessUpdate {
            flags,
            transaction_id,
            local_id,
            entries,
        } => queued(frame.parcel_access_update(agent, flags, transaction_id, local_id, entries)),
        SceneCall::ModifyTerrain(blocks) => queued(frame.modify_terrain(agent, blocks)),
        SceneCall::ParcelSelectObjects {
            local_id,
            request_type,
            return_ids,
        } => queued(frame.parcel_select_objects(agent, local_id, request_type, return_ids)),
        SceneCall::ObjectDeselect(local_ids) => queued(frame.object_deselect(local_ids)),
        SceneCall::EconomyDataRequest => queued(frame.economy_data_request(agent)),
        SceneCall::MoneyBalance {
            client_session,
            request_agent,
            request_session,
            transaction_id,
        } => queued(frame.money_balance_request(
            agent,
            client_session,
            request_agent,
            request_session,
            transaction_id,
        )),
        SceneCall::RequestPayPrice { object_id } => {
            queued(frame.request_pay_price(agent, object_id))
        }
        SceneCall::SitRequest { target, offset } => {
            queued(frame.sit_request(agent, target, offset))
        }
        SceneCall::AgentSit => queued(frame.agent_sit(agent)),
        SceneCall::MultipleObjectUpdate(edits) => {
            queued(frame.object_change(agent, edits_of(edits)))
        }
        SceneCall::Objects(ids) => answered(frame.request_objects(agent, ids), |()| {
            Ok(SceneReply::Applied)
        }),
        SceneCall::PrimAppearance(edits) => {
            queued(frame.prim_appearance(agent, appearances_of(edits)))
        }
        SceneCall::PrimFlags(update) => queued(frame.prim_flags(agent, flag_of(update))),
        SceneCall::PrimPermissions(edits) => {
            queued(frame.prim_permissions(agent, permissions_of(edits)))
        }
        SceneCall::ObjectLink { parent, children } => {
            queued(frame.object_link(agent, parent, children))
        }
        SceneCall::ObjectDelink(local_ids) => queued(frame.object_delink(agent, local_ids)),
        SceneCall::ObjectDuplicate {
            group_id,
            offset,
            flags,
            local_ids,
        } => queued(frame.object_duplicate(agent, group_id, offset, flags, local_ids)),
        SceneCall::AgentDataUpdateRequest => {
            // The login-scene closure routes this call to the groups bridge
            // before it reaches the frame; the arm keeps the match exhaustive
            // and answers with no group if it is reached directly.
            SceneAnswer::Ready(Ok(SceneReply::Missing))
        }
        SceneCall::SetRegionInfo(_) => {
            // The login-scene closure routes this call to the region's write
            // queue before it reaches the frame; the arm keeps the match
            // exhaustive and refuses if it is reached directly, where there
            // is no queue to hand the write to.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::SetTerrainTextures(_) | SceneCall::SetTerrainHeights(_) => {
            // The same routing as `SetRegionInfo` above, for the same reason:
            // Q621's two (260) terrain methods go through the region's write
            // queue, which the login-scene closure installs before the frame
            // sees the call. Reaching this arm means the queue was never
            // installed, and there is no write to answer.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::ChangeEstateCovenant(_) => {
            // The same routing again (Q724): `estatechangecovenantid` goes
            // through the region's write queue behind the estate gate, which
            // the login-scene closure installs before the frame sees the call.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        // `HandleEstateCovenantRequest` (EstateManagementModule.cs
        // 1922-1924) answers the (203) request with the reply the frame builds
        // from the live model (Q724). No gate: the pin's case reads no
        // permission.
        SceneCall::EstateCovenantRequest => queued(frame.estate_covenant_request(agent)),
        SceneCall::SetRegionTerrain(_) => {
            // The same routing again for Q622's `setregionterrain`: the water
            // write mutates the one `RegionSettings` object the other three
            // paths carry, so it queues onto the same worker.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::RefreshMapVisibility => {
            // The login-scene closure routes this call behind the estate gate
            // before it reaches the frame; the arm keeps the match exhaustive
            // and refuses if it is reached directly, where the gate has not
            // run.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::BakeTerrain => {
            // The same routing for Q739's `terrain`/`bake`: the packet's
            // gate (LLClientView.cs 11236) and the handler's owner gate
            // (TerrainModule.cs 1551) run in the login-scene closure, which
            // this dispatcher does not carry. The arm keeps the match
            // exhaustive and refuses if it is reached directly, where
            // neither gate has run and the bake would write unasked.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        // `RequestRegionInfo` (141, Q714) reaches the frame directly, with no
        // gate ahead of it. `HandleRequestRegionInfo`
        // (`LLClientView.cs` 11352-11356) invokes `OnRegionInfoRequest` and
        // `HandleRegionInfoRequest` (`EstateManagementModule.cs` 1894-1920)
        // reads no permission, so unlike the (260) methods above there is no
        // `CanIssueEstateCommand` to run and nothing for the login-scene
        // closure to intercept. The frame answers with one `RegionInfo` packet
        // to the viewer who asked.
        SceneCall::RequestRegionInfo => queued(frame.request_region_info(agent)),
        SceneCall::SetRegionDebug(_) => {
            // The login-scene closure routes this call too (Q741): it needs
            // the staff gate and the commands module's presence, which this
            // dispatcher does not carry. The arm keeps the match exhaustive
            // and refuses if it is reached directly, where neither is in hand.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::CommitEstateTerrainTexture => {
            // `HandleCommitEstateTerrainTextureRequest`
            // (EstateManagementModule.cs 715–718) is the pin's empty handler:
            // its one line is the commented-out `sendRegionHandshakeToAll()`
            // (717), so a commit changes no setting and resends no handshake
            // (Q623, P5.18d). The case carries no estate gate
            // (LLClientView.cs 11092–11094), so unlike the gated terrain writes
            // and `refreshmapvisibility` above the login-scene closure does not
            // route this call and this arm is the handler: it answers without
            // touching the frame, as the empty handler does.
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        }
        SceneCall::EstateAccessDelta(_) => {
            // The login-scene closure routes this call to the estate delta
            // handler before it reaches the frame (Q617); the arm keeps the
            // match exhaustive and refuses if it is reached directly, where
            // the gate and the manager list are not in hand.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        // `HandleSoundTrigger` (`LLClientView.cs` 9516–9525) invokes
        // `OnSoundTrigger` with the circuit's agent id as the owner, the
        // object and the parent, so all three are this agent. The packet's own
        // three ids are never read.
        SceneCall::SoundTrigger {
            sound_id,
            gain,
            position,
            handle,
        } => queued(frame.trigger_sound(ferroan_scene::sound::TriggerSound {
            sound_id,
            owner_id: agent,
            object_id: agent,
            parent_id: agent,
            gain: f64::from(gain),
            position,
            handle,
        })),
    }
}

pub(super) fn flag_of(update: FlagUpdate) -> ferroan_scene::PrimFlagEdit {
    ferroan_scene::PrimFlagEdit::Flags {
        local_id: update.local_id,
        use_physics: update.use_physics,
        temporary: update.temporary,
        phantom: update.phantom,
        extra: update.extra.map(extra_of),
    }
}

pub(super) fn extra_of(extra: ExtraPhysicsUpdate) -> ferroan_scene::ExtraPhysics {
    ferroan_scene::ExtraPhysics {
        shape_type: extra.shape_type,
        density: extra.density,
        friction: extra.friction,
        restitution: extra.restitution,
        gravity_multiplier: extra.gravity_multiplier,
    }
}

/// God and the permission gate are decided on the frame. These two fields are placeholders.
pub(super) fn permissions_of(edits: Vec<PermissionUpdate>) -> Vec<ferroan_scene::PrimFlagEdit> {
    edits
        .into_iter()
        .map(|edit| ferroan_scene::PrimFlagEdit::Permissions {
            local_id: edit.local_id,
            field: edit.field,
            set: edit.set,
            mask: edit.mask,
            god: false,
            can_change: false,
        })
        .collect()
}

pub(super) fn appearances_of(edits: Vec<AppearanceUpdate>) -> Vec<ferroan_scene::AppearanceEdit> {
    edits
        .into_iter()
        .map(|edit| match edit {
            AppearanceUpdate::Texture { local_id, bytes } => {
                ferroan_scene::AppearanceEdit::Texture { local_id, bytes }
            }
            AppearanceUpdate::Shape { local_id, fields } => ferroan_scene::AppearanceEdit::Shape {
                local_id,
                fields: shape_of(fields),
            },
            AppearanceUpdate::Extra {
                local_id,
                kind,
                in_use,
                data,
            } => ferroan_scene::AppearanceEdit::Extra {
                local_id,
                kind,
                in_use,
                data,
            },
            AppearanceUpdate::Click { local_id, action } => {
                ferroan_scene::AppearanceEdit::Click { local_id, action }
            }
            AppearanceUpdate::Material { local_id, material } => {
                ferroan_scene::AppearanceEdit::Material { local_id, material }
            }
        })
        .collect()
}

pub(super) fn shape_of(fields: ShapeUpdate) -> ferroan_scene::ShapeFields {
    ferroan_scene::ShapeFields {
        path_begin: fields.path_begin,
        path_end: fields.path_end,
        path_scale_x: fields.path_scale_x,
        path_scale_y: fields.path_scale_y,
        path_shear_x: fields.path_shear_x,
        path_shear_y: fields.path_shear_y,
        path_skew: fields.path_skew,
        profile_begin: fields.profile_begin,
        profile_end: fields.profile_end,
        path_curve: fields.path_curve,
        profile_curve: fields.profile_curve,
        profile_hollow: fields.profile_hollow,
        path_radius_offset: fields.path_radius_offset,
        path_revolutions: fields.path_revolutions,
        path_taper_x: fields.path_taper_x,
        path_taper_y: fields.path_taper_y,
        path_twist: fields.path_twist,
        path_twist_begin: fields.path_twist_begin,
    }
}

pub(super) fn edits_of(edits: Vec<ObjectEdit>) -> Vec<ferroan_scene::PrimEdit> {
    edits
        .into_iter()
        .map(|edit| ferroan_scene::PrimEdit {
            local_id: edit.local_id,
            kind: edit.kind,
            data: edit.data,
        })
        .collect()
}
