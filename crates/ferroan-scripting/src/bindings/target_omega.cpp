// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llTargetOmega (Q467, the P4.G8.4 Look-at and target omega row): a vector,
// two floats, no answer. The pin's body (LSLSystemAPI.cs 11204-11208 at Pin10
// 7dbaf74dd6) returns on the null host and otherwise runs `PrimTargetOmega`
// (11221-11228) on the prim the script names: a gain of zero stops the spin,
// and otherwise the omega is the axis times the spin rate — the axis not
// normalized, as the pin's own doc says. The physical-actor branch
// (`axis * (spinrate * gain)`) has no Ferroan counterpart this turn: no
// scene-prim rotational-velocity seam exists, and every harness recording
// takes the else branch. The write is `UpdateAngularVelocity`
// (SceneObjectPart.cs 1076-1083): the rotate-drag's refusal never fires on a
// scene with no drag, the `NotEqual` gate compares components, and the apply
// (1089-1094) stores through the setter's NaN/infinity guard, schedules the
// terse update and marks the group changed. The frame thread answers and
// applies this call (D39): the handler in crates/ferroan-scene/src/frame.rs
// runs those rules through the stored scene's own state, and the spin reaches
// the viewers with the frame's next offer, in frame order.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// scene_float, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=46703 name=TARGET_OMEGA args=vff result=void lsl=TargetOmega cfn=ll_target_omega tables=ll scene=write

int ll_target_omega(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    args.floats[0] = scene_float(L, 2);
    args.floats[1] = scene_float(L, 3);
    args.float_count = 2;
    return scene_invoke(L, FERROAN_SCENE_TARGET_OMEGA, args);
}