// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGround (Q457, the G7.5 Ground and water row's read): one vector
// argument, a float answer. The pin's body is
// `if (World == null || m_host == null) return 0f; Vector3 pos =
// m_host.AbsolutePosition + offset; return World.GetGroundHeight(pos.X,
// pos.Y);` (LSLSystemAPI.cs 10130-10135 at Pin10 7dbaf74dd6): the sample
// point is the part's own absolute position plus the offset, and the height
// is the terrain's, clamped nowhere — the past-edge offsets reach
// GetHeight's own edge arms. The frame thread answers this call (D39: it
// owns the scene state): the handler in crates/ferroan-scene/src/frame.rs
// resolves the owner against the stored scene, samples the frame's
// heightmap and runs that rule, and the pin's answer for the gone part and
// for the missing terrain is the frame's, not this file's.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=45700 name=GROUND args=v result=float lsl=Ground cfn=ll_ground tables=ll scene=read

int ll_ground(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    return scene_invoke(L, FERROAN_SCENE_GROUND, args);
}