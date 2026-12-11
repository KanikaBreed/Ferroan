// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSetScale (Q432c, the G12 Scale row's write): one vector argument, no
// answer. The pin's body (LSLSystemAPI.cs 2039-2049 at Pin10
// 7dbaf74dd6) returns on the null host, does nothing on a physical prim
// (`ParentGroup.UsesPhysics`, then `PhySleep`), clamps each axis into
// [0.01, 64] and resizes the part (`SceneObjectPart.Resize`, 3304, which
// clamps again to the scene's nonphysical limits and schedules the full
// update). The frame thread answers and applies this call (D39): the
// handler in crates/ferroan-scene/src/frame.rs runs those rules through the
// stored scene's own change path, and the write reaches the viewers with the
// frame's next offer, in frame order.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=43201 name=SET_SCALE args=v result=void lsl=SetScale cfn=ll_set_scale tables=ll scene=write

int ll_set_scale(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    return scene_invoke(L, FERROAN_SCENE_SET_SCALE, args);
}