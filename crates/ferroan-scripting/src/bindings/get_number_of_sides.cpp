// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llGetNumberOfSides (Q499, the P4.G12.5 Colour and alpha row): no arguments,
// an integer answer. The pin's body is `m_host?.GetNumberOfSides() ?? 0`
// (LSLSystemAPI.cs 1849 at Pin10 7dbaf74dd6), and `GetNumberOfSides`
// (SceneObjectPart.cs 4031-4174) counts the part's own faces: a sculpt that
// is not a mesh is one, a mesh whose hollow nibble is not a triangle is
// eight, and otherwise the geometric type's sides plus the cut and hollow
// faces. A gone part answers 0. The frame thread answers this call (D39: it
// owns the scene state); the handler in crates/ferroan-scene/src/frame.rs
// resolves the owner against the stored scene and reads the count through
// `prim_appearance::number_of_sides`, the port of that body.
//
// A fragment of the shim's one translation unit, not a standalone source: the
// generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke
// and the FERROAN_SCENE_* enum sit above. build.rs scans this directory and
// generates the enum, the registration and the Rust dispatch from the marker
// below, so no shared file lists this binding, and a scene binding's row
// edits no shared Rust file at all: the answer is the frame's handler.

// ferroan-binding id=49905 name=GET_NUMBER_OF_SIDES args= result=int lsl=GetNumberOfSides cfn=ll_get_number_of_sides tables=ll scene=read

int ll_get_number_of_sides(lua_State *L) {
    FerroanSceneArgs args{};
    return scene_invoke(L, FERROAN_SCENE_GET_NUMBER_OF_SIDES, args);
}
