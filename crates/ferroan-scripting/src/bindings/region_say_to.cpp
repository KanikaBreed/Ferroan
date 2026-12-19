// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llRegionSayTo (Q365, the P4.F3.2 region say / region say to / owner say
// row): a key destination, an integer channel and a string message, no
// answer. The pin's body is `LSLSystemAPI.cs` 1640-1676 at Pin10
// 7dbaf74dd6, and the Phlox table declares it `VarType.Void` over a
// `VarType.Key`, a `VarType.Integer` and a `VarType.String`
// (`InWorldz.Phlox/Types/Defaults.cs` 2716-2723, the parameter named
// "destination") while the engine's builtins declare the same
// (`builtins.txt` 347, the parameter named "target"). Five paths, in the
// pin's order:
//
// - a null host returns at 1641 with no shout and no sleep.
// - `DEBUG_CHANNEL` is a refusal: `ScriptShoutError("Cannot use
//   llRegionSayTo() on DEBUG_CHANNEL.")` (1644-1647), which is `ShoutError`
//   (269-272 over 658-663) — `"Script error: "` in front, `CapChatBytes` over
//   the whole line, spoken as `ChatTypeEnum.Say` on `DEBUG_CHANNEL` — then
//   `ChatSleep` (258-261) and `return`. The destination is never parsed and
//   nothing is addressed.
// - a destination that does not parse, or is `NULL_KEY`, returns at 1649 with
//   no shout and no sleep. The parse is the pin's `UUID.TryParse` over the
//   text the boundary carries, and it is the frame's: a string argument
//   crosses as its own text (`executor.cpp` 2348-2352), so a malformed key
//   reaches the body as the pin's body receives it and is refused there, not
//   at this trampoline.
// - otherwise the text takes `CapChatBytes` (1550, 1570-1582): 1024 UTF-8
//   bytes, a character the cut would split dropped whole. On channel 0 to a
//   present non-child avatar the pin sends `ChatTypeEnum.Direct` straight to
//   that client — `SendChatMessage` at 1652-1659, source id and owner id both
//   the prim's UUID — and does not also call `DeliverMessageTo` (1668).
// - the listens are `ListenManager.DeliverChat(ChatTypeEnum.Direct, channel,
//   name, m_host.UUID, msg, position, targetId)` (1661-1662): whole region,
//   and only a destination that matches hears it (`PhloxListenManager.cs`
//   540-557 and `DestIdMatches` 589-596 — the destination prim, or an
//   attachment whose owner is the destination), the sender's own prim never
//   (538). Then `ChatSleep`.
//
// The cut, the delivery and the pause are the frame's and the region's, not
// this file's: the frame thread answers this call (D39), and the handler in
// crates/ferroan-scene/src/frame.rs runs the pin's refusals in the pin's
// order, applies the cut and hands the computed chat — the kind, the channel,
// the destination and the one agent the Direct packet is for — to the installed
// scene-chat sink. The refusal rides the answer's shout, the shape the pin's
// other in-call `ShoutError`s take; the 15 ms `ChatSleep` is the P4.19o
// recording and its implementation is P4.23 (Q275), so this call carries no
// pause here. The pin's `DeliverMessageTo` (1668-1673) is the core WorldComm's
// YEngine listeners and is not ported, the same absence Q364 records.
//
// The destination crosses through the scene key reader into this trampoline's
// own buffer, alive through the call, exactly as Q443's and Q496's key
// arguments do; the message crosses as the engine holds it and the conversion
// to the pin's encoding is the frame's, for the reason `whisper.cpp`'s header
// records — `scene_region_say_to` runs `ferroan_scripting::strict_utf8_text`
// over it before its lossy read. Neither conversion runs in this file because a
// block this frame owns would be alive at the closure push at the head of
// `scene_invoke`, which that function documents as a longjmp crossing nothing
// its caller owns.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_key,
// pure_int, pure_string, scene_invoke and the FERROAN_SCENE_* enum sit above.
// build.rs scans this directory and generates the enum, the registration and
// the Rust dispatch from the marker below, so no shared file lists this
// binding, and a scene binding's row edits no shared Rust file at all: the
// answer is the frame's handler.

// ferroan-binding id=36501 name=REGION_SAY_TO args=kis result=void lsl=RegionSayTo cfn=ll_region_say_to tables=ll scene=write

int ll_region_say_to(lua_State *L) {
    FerroanSceneArgs args{};
    size_t len = 0;
    // The destination rides the scene key reader into this trampoline's own
    // buffer, alive through the call: a compact key answers its canonical
    // UUID text and a string answers as it is, so the frame's parse sees the
    // text the pin's `UUID.TryParse` would see.
    char destination_text[FERROAN_SCENE_KEY_BYTES + 1];
    const uint8_t *destination =
        scene_key(L, 1, &len, destination_text, sizeof(destination_text));
    args.text[0] = destination;
    args.text_len[0] = len;
    args.text_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    size_t msg_len = 0;
    args.text[1] = pure_string(L, 3, &msg_len);
    args.text_len[1] = msg_len;
    args.text_count = 2;
    return scene_invoke(L, FERROAN_SCENE_REGION_SAY_TO, args);
}