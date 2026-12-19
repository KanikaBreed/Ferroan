// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llCloseRemoteDataChannel (Q443, the P4.G5.1 remote-data row's close): the
// key channel (`void llCloseRemoteDataChannel(key channel)`, Defaults.cs
// 1812-1818 at Pin10 7dbaf74dd6; grammar/funcs.txt 257). The pin's body
// (LSLSystemAPI.cs 15550-15564) parses the channel with `UUID.Parse` inside
// its try — text the constructor does not accept throws there, the catch
// logs the warning (15559-15562) — closes the channel through the module
// when it is present (`XMLRPCModule.cs` 317-321: an unknown channel removes
// nothing and answers nothing), and sleeps one second on every path (15563,
// `ScriptSleep` 241-250).
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs the close through the installed
// [`RemoteDataDoor`], which parses the key the way the pin's constructor
// does and answers the parse refusal as the outcome the pin's catch turns
// into a logged warning, and answers void on every path the pin survives.
// The key crosses as its text — a key object's compact bytes formatted as
// the engine's key-to-string cast writes them, a string as it is — so a
// non-UUID key reaches the handler, which logs and answers void exactly as
// the pin's catch does; the sleep below runs on every path, as the pin's
// does.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke,
// the scene readers and the FERROAN_SCENE_* enum sit above. build.rs scans
// this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and
// a scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=44303 name=CLOSE_REMOTE_DATA_CHANNEL args=k result=void lsl=CloseRemoteDataChannel cfn=ll_close_remote_data_channel tables=ll scene=write

int ll_close_remote_data_channel(lua_State *L) {
    FerroanSceneArgs args{};
    size_t len = 0;
    // The key rides the scene key reader into this trampoline's own buffer,
    // alive through the call: a key object answers its text — the compact
    // bytes formatted as the engine's key-to-string cast writes them, a
    // string or LSL-mode key as they are.
    char channel_text[FERROAN_SCENE_KEY_BYTES + 1];
    const uint8_t *channel = scene_key(L, 1, &len, channel_text, sizeof(channel_text));
    args.text[0] = channel;
    args.text_len[0] = len;
    args.text_count = 1;
    scene_invoke(L, FERROAN_SCENE_CLOSE_REMOTE_DATA_CHANNEL, args);
    // The pin's ScriptSleep(1000) runs on every path (15563), through the
    // engine's own sleep the llSleep binding writes: the drive reads it at
    // the slice boundary and parks the session for the one second. A frame
    // refusal never returns here — it stops the script — so the sleep
    // belongs to the paths the pin survives, which are all of them.
    Script *script = Script::fromLuaState(L);
    if (script != nullptr) {
        script->setSleep(script->getSleep() + 1.0f);
        // The trampoline's sleep is one the host glue wrote for
        // the script: the drive marks it and serves it as the
        // script's park, and drops an unmarked sleep as the
        // engine's (Q630a).
        mark_host_sleep(script);
    }
    return 0;
}