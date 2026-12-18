// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llCastRay (Q471, the G8.8 cast-ray row): two vector arguments (start, end)
// and the option list, a list answer. The pin's body is `LSLSystemAPI.cs`
// 17580-17741 at Pin10 7dbaf74dd6, with the refused-cast log at 17743-17764:
// a ray shorter than 0.001 m answers [0] before the engine is asked, the
// options are read in pairs (RC_MAX_HITS, RC_DETECT_PHANTOM, RC_DATA_FLAGS,
// RC_REJECT_TYPES), a count above 256 is clamped and a count at or below zero
// shouts on DEBUG_CHANNEL and answers the empty list, and the cast itself runs
// through the five-argument filtered entry because Jolt answers
// `SupportsRaycastWorldFiltered` true (`JoltScene.cs` 2380 at Pin9): the
// reject types become the engine's filter flags, the hits come back sorted by
// depth, the script's own linkset is left out of the answer, and the list ends
// with the hit count. Any exception inside the cast — the null host's
// dereference among them — answers [RCERR_CAST_TIME_EXCEEDED], -3.
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs resolves the owner against the stored
// scene, casts on the physics worker and runs the pin's loop over the hits;
// the rules the body reads are ported in crates/ferroan-scene/src/cast_ray.rs.
//
// A fragment of the shim's one translation unit, not a standalone source: the
// generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, SceneArena,
// scene_arena_drain, scene_arena_new, scene_arena_free, scene_vector,
// scene_list, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file for its answer: the answer is
// the frame's handler.
//
// The two readers' slots are counted per kind and not per argument, as
// llGetObjectDetails' header names: `scene_vector` sets `vector_count` to the
// slot plus one and `scene_list` sets `list_count` to its slot plus one, so
// the marker's two vectors and one list leave the counts the generated arm
// checks (0, 0, 0, 2, 0, 1).

// ferroan-binding id=47100 name=CAST_RAY args=vvl result=list lsl=CastRay cfn=ll_cast_ray tables=ll scene=read

int ll_cast_ray(lua_State *L) {
    scene_arena_drain();
    FerroanSceneArgs args{};
    SceneArena *arena = scene_arena_new();
    scene_vector(L, 1, args, 0);
    scene_vector(L, 2, args, 1);
    scene_list(L, 3, args, 0, *arena);
    int result = scene_invoke(L, FERROAN_SCENE_CAST_RAY, args);
    scene_arena_free(arena);
    return result;
}