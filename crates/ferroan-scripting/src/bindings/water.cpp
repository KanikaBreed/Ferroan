// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llWater (Q457, the G7.5 Ground and water row's read): one vector
// argument, a float answer. The pin's body is
// `return (float)(World?.RegionInfo?.RegionSettings?.WaterHeight ?? 20.0);`
// (LSLSystemAPI.cs 10253-10256 at Pin10 7dbaf74dd6): it never reads its
// offset argument and checks no host, so the answer is the region's water
// height at every position, past every edge and for a gone part alike. The
// frame thread answers this call (D39: it owns the scene state): the
// handler in crates/ferroan-scene/src/frame.rs reads the scene's own water
// height — the setting the region loaded, with the pin's 20.0 default
// already in it — and the recording's non-default heights are what tells
// that read apart from the default.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=45701 name=WATER args=v result=float lsl=Water cfn=ll_water tables=ll scene=read

int ll_water(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    return scene_invoke(L, FERROAN_SCENE_WATER, args);
}