// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llRegionSay (Q365, the P4.F3.2 region say / region say to / owner say row):
// an integer channel and a string message, no answer. The pin's body is
// `LSLSystemAPI.cs` 1607-1617 at Pin10 7dbaf74dd6, and the Phlox table
// declares it `VarType.Void` over a `VarType.Integer` and a `VarType.String`
// (`InWorldz.Phlox/Types/Defaults.cs` 2323-2330) while the engine's builtins
// declare the same (`builtins.txt` 346). Three paths, in the pin's order:
//
// - channel 0 is a refusal: `ScriptShoutError("llRegionSay: cannot use
//   channel 0")` (1608-1612), which is `ShoutError` (269-272 over 658-663) —
//   `"Script error: "` in front, `CapChatBytes` over the whole line, spoken as
//   `ChatTypeEnum.Say` on `DEBUG_CHANNEL` — then `ChatSleep` (258-261) and
//   `return`. Nothing else is sent.
// - any other channel cuts the text with `CapCharacters` to
//   `MaxRegionSayCharacters` (1564, 1585-1591): 1024 UTF-16 code units, a
//   high surrogate the cut would split dropped whole. That is a *character*
//   cut and not `CapChatBytes`'s byte cut, and the two differ on a text of
//   supplementary characters.
// - then `HostSimChat(msg, ChatTypeEnum.Region, channel)` (670-683),
//   `ChatToWorldComm(Region, channel, msg)` (1625-1633, the core WorldComm's
//   YEngine listeners) and `ChatSleep`.
//
// The cut, the delivery and the pause are the frame's and the region's, not
// this file's: the frame thread answers this call (D39), and the handler in
// crates/ferroan-scene/src/frame.rs runs the pin's cut and hands the computed
// chat to the installed scene-chat sink, which reaches the viewers on channel 0
// and `DEBUG_CHANNEL` alone — `ChatModule.OnChatFromWorld` 189-195 — and the
// script listens on every channel at the spoken type's reach. Region chat has
// no range on either side (`PhloxListenManager.DeliverChat` 506-508 gives it
// positive infinity, `ChatModule.TrySendChatMessage`'s `default` arm 438-441
// gives it no cap), so the whole region hears it. The refusal rides the
// answer's shout, the shape the pin's other in-call `ShoutError`s take; the
// 15 ms `ChatSleep` is the P4.19o recording and its implementation is P4.23
// (Q275), so this call carries no pause here, as Q364's whisper and shout
// carry none. `ChatToWorldComm` is not ported: Ferroan has no core WorldComm
// delivery, the same absence Q364 records for the three typed calls.
//
// The message crosses the boundary as the engine holds it, and the conversion
// to the pin's encoding is the frame's, for the reason `whisper.cpp`'s header
// records: the pin's `CapCharacters` counts the UTF-16 units of the one .NET
// string its VM holds, and the engine hands an unpaired unit over as its
// three-byte UTF-8-style encoding `ED [A0-BF] [80-BF]`. `scene_region_say` in
// crates/ferroan-scene/src/frame.rs runs
// `ferroan_scripting::strict_utf8_text` over this argument before its lossy
// read and counts the result's UTF-16 units, so a supplementary character is
// the two units the pin counts and a lone half is the one U+FFFD its encoder
// writes. The conversion is not run in this file because a block this frame
// owns would be alive at the closure push at the head of `scene_invoke`, which
// that function documents as a longjmp crossing nothing its caller owns.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_int,
// pure_string, scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs
// scans this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and a
// scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=36500 name=REGION_SAY args=is result=void lsl=RegionSay cfn=ll_region_say tables=ll scene=write

int ll_region_say(lua_State *L) {
    FerroanSceneArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    size_t msg_len = 0;
    args.text[0] = pure_string(L, 2, &msg_len);
    args.text_len[0] = msg_len;
    args.text_count = 1;
    return scene_invoke(L, FERROAN_SCENE_REGION_SAY, args);
}