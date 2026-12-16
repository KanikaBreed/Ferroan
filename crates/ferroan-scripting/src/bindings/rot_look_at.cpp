// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llRotLookAt (Q467, the P4.G8.4 Look-at and target omega row): a rotation,
// two floats, no answer. The pin's body (LSLSystemAPI.cs 11308-11327 at Pin10
// 7dbaf74dd6) returns on the null host, and on a physical group hands the
// group the rotation (`SceneObjectGroup.RotLookAt` 3808-3831 arms the root's
// APID fields — a strength at or below zero writes them without activating);
// on a non-physical group it stops any running look-at first and then sets
// the rotation: the group's when the prim is the root (`LinkNum < 2`,
// `UpdateGroupRotationR` 5973-5977) and the prim's own otherwise, through the
// part's gated, normalized write (`SceneObjectPart.UpdateRotation`
// 5188-5201). The frame thread answers and applies this call (D39): the
// handler in crates/ferroan-scene/src/frame.rs runs those rules through the
// stored scene's own state.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_rotation,
// scene_float, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=46702 name=ROT_LOOK_AT args=rff result=void lsl=RotLookAt cfn=ll_rot_look_at tables=ll scene=write

int ll_rot_look_at(lua_State *L) {
    FerroanSceneArgs args{};
    scene_rotation(L, 1, args, 0);
    args.floats[0] = scene_float(L, 2);
    args.floats[1] = scene_float(L, 3);
    args.float_count = 2;
    return scene_invoke(L, FERROAN_SCENE_ROT_LOOK_AT, args);
}