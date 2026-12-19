// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llInstantMessage (Q369, P4.F3.5): a key and a string, no answer. The pin's
// body (LSLSystemAPI.cs 1678-1711 at Pin10 7dbaf74dd6; the signature is
// InWorldz.Phlox/Types/Defaults.cs 853-859, `VarType.Key` then `VarType.String`,
// returning void) runs `ScriptSleep(2000)` as its *first* statement (1680),
// before the key parse and before the module lookup, so the two seconds are on
// every path the body survives — a key `UUID.TryParse` refuses or that is the
// zero key returns with no shout (1681-1682), a missing
// `IMessageTransferModule` returns the same way (1684-1686), and an empty
// message stays empty and is still sent (1695 carries
// `CapInstantMessage(message)` with no check of its own). The message is cut to
// 1023 UTF-8 bytes by `CapInstantMessage` (1723) inside the body, and the
// grid message the body builds (1688-1708) goes to
// `tr.SendInstantMessage(msg, success => {})` (1710).
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs the pin's rules after the sleep — the
// parse, the module lookup, the cut and the message's fields — through the
// installed [`InstantMessageDoor`](ferroan_scene::instant_message::InstantMessageDoor),
// which is the region's transfer module once a row mounts one. Nothing installs
// one in this row, so a shipped region runs the pin's null-module case, and the
// recording's no-module section is that case.
//
// The sleep is the trampoline's and not the handler's, as the remote-data
// bindings' are: the pin's `ScriptSleep` is the body's first statement, so it
// runs on every path including the two returns above, and a frame refusal never
// returns here — it stops the script — so the sleep belongs to the paths the
// pin survives, which are all of them. The engine's own sleep is what the
// llSleep binding writes (`ll_start_sleep` below the include site does the same
// write): the drive reads it at the slice boundary and parks the session, as
// the pin's scheduler parks the sleeping script (`CheckSleepingScripts`,
// PhloxExecutionScheduler.cs 1564). The recording carries the wake as 2000 ms on
// all eight sections, which is what tells a handler that sleeps after the send
// — or only on the send — from this one.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke,
// the scene readers and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch from
// the marker below, so no shared file lists this binding, and a scene binding's
// row edits no shared Rust file at all: the answer is the frame's handler.

// ferroan-binding id=36900 name=INSTANT_MESSAGE args=ks result=void lsl=InstantMessage cfn=ll_instant_message tables=ll scene=write

int ll_instant_message(lua_State *L) {
    FerroanSceneArgs args{};
    size_t len = 0;
    // The recipient rides the scene key reader: a key object answers its text —
    // the compact bytes formatted as the engine's key-to-string cast writes
    // them, a string or LSL-mode key as it is — and the cap refuses a key past
    // it. The pin's body takes the argument as a `string` and parses it itself
    // (1681), so the text crosses whole and the handler runs the parse; a key
    // the engine would not have built still reaches the handler, which answers
    // the pin's return for it.
    char recipient_text[FERROAN_SCENE_KEY_BYTES + 1];
    const uint8_t *recipient = scene_key(L, 1, &len, recipient_text, sizeof(recipient_text));
    args.text[0] = recipient;
    args.text_len[0] = len;
    args.text_count = 1;
    // The message keeps the wire's own length: the cap counts UTF-8 bytes of it
    // (1573-1582), and `len` carries the last reader's length by then.
    size_t message_len = 0;
    const uint8_t *message = pure_string(L, 2, &message_len);
    args.text[1] = message;
    args.text_len[1] = message_len;
    args.text_count = 2;
    scene_invoke(L, FERROAN_SCENE_INSTANT_MESSAGE, args);
    // The pin's ScriptSleep(2000) (1680), through the engine's own sleep the
    // llSleep binding writes: two seconds on every path the body survives.
    Script *script = Script::fromLuaState(L);
    if (script != nullptr) {
        script->setSleep(script->getSleep() + 2.0f);
        // The trampoline's sleep is one the host glue wrote for
        // the script: the drive marks it and serves it as the
        // script's park, and drops an unmarked sleep as the
        // engine's (Q630a).
        mark_host_sleep(script);
    }
    return 0;
}