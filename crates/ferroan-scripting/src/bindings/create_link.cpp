// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llCreateLink (Q507, P4.G12.10): one target key and one int parent
// number, no answer. The pin's body (LSLSystemAPI.cs 6797-6837 at Pin10
// 7dbaf74dd6) gates on the script's own item's PERMISSION_CHANGE_LINKS mask
// bit and its granter, then on the region's edit permission on both objects,
// and runs CreateLinkCore (6847-6878): the absorbed group links into the
// surviving one from link 2 (`LinkToGroup(group2, true)`), the surviving
// group's parts take the LINK event, the group-level full update schedules
// and the script sleeps a second. The frame thread answers and applies this
// call (D39: it owns the scene state): the handler in
// crates/ferroan-scene/src/frame.rs runs those rules through the stored
// scene's link plan, and the write reaches the viewers with the frame's next
// offer, in frame order.
//
// The target is the pin's `key` parameter — 6797's `string target` is the
// host's view of it — so it rides the scene key reader into this
// trampoline's own buffer, alive through the call, and not `pure_string`:
// the engine hands a key argument over as its key object, and a
// UUID-shaped literal arrives as the sixteen compact bytes rather than as
// the script's own text, which the text reader refuses and the key reader
// answers — the compact form as the hyphenated thirty-six characters the
// engine's key-to-string cast writes from those bytes. The key still
// crosses the bridge as the marker's text slot, which is where a key and a
// string land alike.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// scene_key, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the
// Rust dispatch from the marker below, so no shared file lists this
// binding, and a scene binding's row edits no shared Rust file at all: the
// answer is the frame's handler.

// ferroan-binding id=50700 name=CREATE_LINK args=ki result=void lsl=CreateLink cfn=ll_create_link tables=ll scene=write

int ll_create_link(lua_State *L) {
    FerroanSceneArgs args{};
    size_t target_len = 0;
    char target_text[FERROAN_SCENE_KEY_BYTES + 1];
    args.text[0] = scene_key(L, 1, &target_len, target_text, sizeof(target_text));
    args.text_len[0] = target_len;
    args.text_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return scene_invoke(L, FERROAN_SCENE_CREATE_LINK, args);
}