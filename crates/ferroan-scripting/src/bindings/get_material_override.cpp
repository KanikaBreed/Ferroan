// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGetMaterialOverride (Q505, the G12.8 GLTF and render materials row's
// read): a face and the parameter list, a text answer. The pin's body is
// `LSLSystemAPI.cs` 21383-21401 at Pin10 7dbaf74dd6: it reads the face's
// stored GLTF override data — the compact LLSD text viewers read — and
// answers it verbatim, or the empty string when the face has none; the
// parameter list is declared but the body never reads it. The frame thread
// answers this call (D39): the handler in crates/ferroan-scene/src/frame.rs
// reads the stored part's override entry for the face.
//
// The list argument is marshalled like llSetLinkGLTFOverrides' (D181's
// arena registry), although the body ignores it: the marker's counts are
// the LSL signature's, and the generated arm checks them.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_list, scene_invoke, the arena registry and the FERROAN_SCENE_* enum
// sit above. build.rs scans this directory and generates the enum, the
// registration and the Rust dispatch from the marker below, so no shared
// file lists this binding, and a scene binding's row edits no shared Rust
// file at all: the answer is the frame's handler.

// ferroan-binding id=50505 name=GET_MATERIAL_OVERRIDE args=il result=text lsl=GetMaterialOverride cfn=ll_get_material_override tables=ll scene=read

int ll_get_material_override(lua_State *L) {
    scene_arena_drain();
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    SceneArena *arena = scene_arena_new();
    scene_list(L, 2, args, 0, *arena);
    int result = scene_invoke(L, FERROAN_SCENE_GET_MATERIAL_OVERRIDE, args);
    scene_arena_free(arena);
    return result;
}