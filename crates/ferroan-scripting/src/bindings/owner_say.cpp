// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llOwnerSay (Q365, the P4.F3.2 region say / region say to / owner say row):
// one string message, no answer. The pin's body is `LSLSystemAPI.cs`
// 1594-1605 at Pin10 7dbaf74dd6, and the Phlox table declares it
// `VarType.Void` over a `VarType.String` (`InWorldz.Phlox/Types/Defaults.cs`
// 2050-2056) while the engine's builtins declare the same (`builtins.txt`
// 328). Its whole body is:
//
// - `UUID ownerID = m_host?.OwnerID ?? UUID.Zero` (1595). A null host reads as
//   the zero key, and a group-owned prim's `OwnerID` *is* the group, so neither
//   case is distinguishable here: both leave `ownerID` at a value the next
//   test may or may not pass.
// - `ownerID != UUID.Zero` (1596) reads the presence and sends to its client:
//   `sp?.ControllingClient?.SendChatMessage(msg, (byte)ChatTypeEnum.Owner,
//   m_host.AbsolutePosition, m_host.Name, m_host.UUID, m_host.UUID,
//   (byte)ChatSourceType.Object, (byte)ChatAudibleLevel.Fully)` (1597-1601).
//   The fifth argument is the packet's source id and the sixth its owner id,
//   and both are `m_host.UUID` — the prim, not the avatar
//   (`LLClientView.SendChatMessage` 1115-1133 writes them in that order at
//   1130-1131). That is TB174, filed at
//   docs/tranquillity-bugs/tb174-llownersay-owner-id-is-the-prim.md and
//   proposed by the comms plan's TB table; the row names it too: "the packet
//   owner id on `llOwnerSay` is the prim UUID".
//   A missing owner sends nothing, and there is no `IsChildAgent` test, no
//   distance test and no parcel-hide test on this path — the chat module is
//   never entered, because `HostSimChat` is never called.
// - `ChatSleep()` (1603) runs whether or not the owner hears it, the comment
//   at 1602 saying so. A group-owned prim therefore sends no packet and still
//   sleeps 15 ms, which is the row's second named behaviour.
//
// No listen hears it: the chat never reaches `Scene.SimChat`, so
// `PhloxListenManager.DeliverChat` is never called (the plan's P4.F3.2 note,
// 1594-1605). The delivery, the absence of a listen and the pause are the
// frame's and the region's, not this file's: the frame thread answers this call
// (D39), and the handler in crates/ferroan-scene/src/frame.rs reads the part's
// owner and hands the computed chat — the owner type, the prim as both the
// source and the owner id, and the one agent it is for — to the installed
// scene-chat sink. The text takes no API cut, so unlike the other two it is
// the engine's text through to the packet's own 1024-byte field
// (`LLClientView.SendChatMessage` 1135-1148, `Util.StringToBytes1024`). The
// 15 ms `ChatSleep` is the P4.19o recording and its implementation is P4.23
// (Q275), so this call carries no pause here, as Q364's whisper and shout and
// Q365's other two carry none.
//
// The message crosses the boundary as the engine holds it, and the conversion
// to the pin's encoding is the frame's, for the reason `whisper.cpp`'s header
// records: `scene_owner_say` in crates/ferroan-scene/src/frame.rs runs
// `ferroan_scripting::strict_utf8_text` over this argument before its lossy
// read, so an unpaired UTF-16 unit travels as the U+FFFD the pin's encoder
// writes and not as the three bytes the engine hands over. The conversion is
// not run in this file because a block this frame owns would be alive at the
// closure push at the head of `scene_invoke`, which that function documents as
// a longjmp crossing nothing its caller owns.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, pure_string,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=36502 name=OWNER_SAY args=s result=void lsl=OwnerSay cfn=ll_owner_say tables=ll scene=write

int ll_owner_say(lua_State *L) {
    FerroanSceneArgs args{};
    size_t msg_len = 0;
    args.text[0] = pure_string(L, 1, &msg_len);
    args.text_len[0] = msg_len;
    args.text_count = 1;
    return scene_invoke(L, FERROAN_SCENE_OWNER_SAY, args);
}