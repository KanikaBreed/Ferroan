// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llStopLookAt (Q467, the P4.G8.4 Look-at and target omega row): no
// arguments, no answer. The pin's body (LSLSystemAPI.cs 11302-11306 at Pin10
// 7dbaf74dd6) returns on the null host and otherwise stops the group's
// look-at: the part-level switch-off (SceneObjectPart.cs 3377-3397) lowers
// the active flag and zeroes the root's angular velocity only when the
// look-at was active, no rotate-drag holds a spin and no actor-held target
// was released — the drag never exists in the scene and the release always
// answers false, so the active flag is the whole condition. The frame thread
// answers and applies this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs those rules through the stored
// scene's own state.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke
// and the FERROAN_SCENE_* enum sit above. build.rs scans this directory and
// generates the enum, the registration and the Rust dispatch from the marker
// below, so no shared file lists this binding, and a scene binding's row
// edits no shared Rust file at all: the answer is the frame's handler.

// ferroan-binding id=46701 name=STOP_LOOK_AT args= result=void lsl=StopLookAt cfn=ll_stop_look_at tables=ll scene=write

int ll_stop_look_at(lua_State *L) {
    FerroanSceneArgs args{};
    return scene_invoke(L, FERROAN_SCENE_STOP_LOOK_AT, args);
}