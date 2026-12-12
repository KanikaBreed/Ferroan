// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGroundSlope (Q457, the G7.5 Ground and water row's read): one vector
// argument, a vector answer — `ReturnType = VarType.Vector` in the pin's
// compiler table (Defaults.cs TableIndex 221) and a `Vector3` body, the
// downhill vector of the heightmap triangle under the point, not
// normalised. The pin's body is
// `if (World == null || m_host == null) return Vector3.Zero; Vector3 pos =
// GroundPoint(offset); return NormalToSlope(TriangleNormalAt(World.Heightmap,
// pos.X, pos.Y));` (LSLSystemAPI.cs 10185-10190 at Pin10 7dbaf74dd6).
// GroundPoint (10200-10207) holds the part's GetWorldPosition plus the
// offset on the heightmap by clamping into [0, Width - 0.01] × [0, Height -
// 0.01] — the clamp llGround does not have, and the reason the two families
// answer different numbers past an edge. The frame thread answers this call
// (D39: it owns the scene state): the handler in crates/ferroan-scene/src/
// frame.rs resolves the owner against the stored scene, clamps, walks the
// triangle and converts to the slope, and the signed zeros the pin's
// division and zero-delta arms answer ride through to the script's exact
// text.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_vector,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=45702 name=GROUND_SLOPE args=v result=vector lsl=GroundSlope cfn=ll_ground_slope tables=ll scene=read

int ll_ground_slope(lua_State *L) {
    FerroanSceneArgs args{};
    scene_vector(L, 1, args, 0);
    return scene_invoke(L, FERROAN_SCENE_GROUND_SLOPE, args);
}