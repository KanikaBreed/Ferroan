// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llLookAt (Q467, the P4.G8.4 Look-at and target omega row): a vector, two
// floats, no answer. The pin's body (LSLSystemAPI.cs 11266-11300 at Pin10
// 7dbaf74dd6) returns on the null host, refuses a target within 0.01 of the
// prim, and otherwise builds the levelling rotation — the up axis to the
// target, the left axis kept level, the current turn about z kept when the
// target is straight up or down — and hands it to llRotLookAt with the
// strength and damping. The frame thread answers and applies this call (D39):
// the handler in crates/ferroan-scene/src/frame.rs runs the guards and the
// arithmetic in crates/ferroan-scene/src/look_at.rs, which is the pin's
// library to the bit (the SSE4.1 normalize shapes, the pairwise quaternion
// dot, the divide per component).
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// scene_float, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=46700 name=LOOK_AT args=vff result=void lsl=LookAt cfn=ll_look_at tables=ll scene=write

int ll_look_at(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    args.floats[0] = scene_float(L, 2);
    args.floats[1] = scene_float(L, 3);
    args.float_count = 2;
    return scene_invoke(L, FERROAN_SCENE_LOOK_AT, args);
}