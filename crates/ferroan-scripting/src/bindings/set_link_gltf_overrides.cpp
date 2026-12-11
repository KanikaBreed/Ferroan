// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSetLinkGLTFOverrides (Q505, the G12.8 GLTF and render materials row's
// write): a link, a face and the override list, an integer answer. The
// pin's body is `LSLSystemAPI.cs` 19809-19858 at Pin10 7dbaf74dd6: the
// list is OVERRIDE_GLTF_* constants each followed by its value, "" clearing
// that override; a face that does not exist changes nothing; Phlox answers
// TRUE when a face changed. The edits run through
// GltfMaterialOverride.Edit, and on a face with no render material only the
// texture transforms are kept. The frame thread answers and applies this
// call (D39): the handler in crates/ferroan-scene/src/frame.rs runs those
// rules through the stored scene's own change path.
//
// This is the first binding to carry a list argument, so it is the one
// that drives the shim's list walk through a script (D181's Notes): the
// walk's arena is the trampoline's own, registered with the per-call arena
// registry. The trampoline drains the registry at its entry — freeing what
// a raise the shim cannot intercept left behind — and the raises the shim
// controls drain it before they fire, so an engine reader's raise cannot
// leave a dead vector for a later drain to free.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_list, scene_invoke, the arena registry and the FERROAN_SCENE_* enum
// sit above. build.rs scans this directory and generates the enum, the
// registration and the Rust dispatch from the marker below, so no shared
// file lists this binding, and a scene binding's row edits no shared Rust
// file at all: the answer is the frame's handler.

// ferroan-binding id=50503 name=SET_LINK_GLTF_OVERRIDES args=iil result=int lsl=SetLinkGLTFOverrides cfn=ll_set_link_gltf_overrides tables=ll scene=write

int ll_set_link_gltf_overrides(lua_State *L) {
    scene_arena_drain();
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 2);
    args.int_count = 2;
    SceneArena *arena = scene_arena_new();
    scene_list(L, 3, args, 0, *arena);
    int result = scene_invoke(L, FERROAN_SCENE_SET_LINK_GLTF_OVERRIDES, args);
    scene_arena_free(arena);
    return result;
}