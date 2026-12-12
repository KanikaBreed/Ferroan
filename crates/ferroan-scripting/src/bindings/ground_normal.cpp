// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGroundNormal (Q457, the G7.5 Ground and water row's read): one vector
// argument, a vector answer — `ReturnType = VarType.Vector` in the pin's
// compiler table (Defaults.cs TableIndex 222). The pin's body delegates:
// `Vector3 slope = llGroundSlope(offset); return new Vector3(slope.X,
// slope.Y, 1f);` (LSLSystemAPI.cs 10175-10179 at Pin10 7dbaf74dd6), with no
// null check of its own, so a gone part answers the slope's zero and this
// answers <0, 0, 1>. The frame thread answers this call (D39: it owns the
// scene state): the handler in crates/ferroan-scene/src/frame.rs delegates
// to the llGroundSlope handler and takes the two components plus 1, exactly
// as the pin's chain does.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=45703 name=GROUND_NORMAL args=v result=vector lsl=GroundNormal cfn=ll_ground_normal tables=ll scene=read

int ll_ground_normal(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    return scene_invoke(L, FERROAN_SCENE_GROUND_NORMAL, args);
}