// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGetScale (Q432c, the G12 Scale row's read): no arguments, a vector
// answer. The pin's body is `m_host?.Scale ?? Vector3.One`
// (LSLSystemAPI.cs 2033 at Pin10 7dbaf74dd6): the part the script belongs
// to answers its own scale, and the null host — the part gone while the
// script runs — answers <1, 1, 1>. The frame thread answers this call (D39:
// it owns the scene state): the handler in crates/ferroan-scene/src/frame.rs
// resolves the owner against the stored scene and runs that rule, and the
// pin's answer for the gone part is the frame's, not this file's.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke
// and the FERROAN_SCENE_* enum sit above. build.rs scans this directory and
// generates the enum, the registration and the Rust dispatch from the marker
// below, so no shared file lists this binding, and a scene binding's row
// edits no shared Rust file at all: the answer is the frame's handler.

// ferroan-binding id=43200 name=GET_SCALE args= result=vector lsl=GetScale cfn=ll_get_scale tables=ll scene=read

int ll_get_scale(lua_State *L) {
    FerroanSceneArgs args{};
    return scene_invoke(L, FERROAN_SCENE_GET_SCALE, args);
}