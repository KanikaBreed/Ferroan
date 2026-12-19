// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llRemoteDataReply (Q443, the P4.G5.1 remote-data row's inbound answer):
// the key channel, the key message id, the data text and the integer, in
// the LSL signature's order (`void llRemoteDataReply(key channel, key
// message_id, string sdata, integer idata)`, Defaults.cs 1805-1811 at Pin10
// 7dbaf74dd6; grammar/funcs.txt 256). The pin's body (LSLSystemAPI.cs
// 15535-15549) replies through the module when it is present — the module
// parses both keys and answers a missing entry with its warning
// (`XMLRPCModule.cs` 279-308) — and sleeps three seconds on every path, the
// absent module and the caught exception included (15548, `ScriptSleep`
// 241-250).
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs the module's `remote_data_reply`
// through the installed [`RemoteDataDoor`] and answers void on every path
// the pin survives: the module absent, a key the constructor does not
// accept (the pin's catch logs the warning and runs the sleep,
// 15544-15548), and the module's own not-found warning. The module's bound
// refusals (the 8,192-byte text cap under `xmlrpc.value-bytes`) answer the
// refusal, which stops the script: the pin bounds nothing here, and a
// refusal is Ferroan's own bound reporting through the frame's established
// shape. The keys cross as their text — a key object's compact bytes
// formatted as the engine's key-to-string cast writes them, a string as it
// is — and the data text crosses lossily as UTF-8, the shape every text
// answer of the bridge rides.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke,
// the scene readers and the FERROAN_SCENE_* enum sit above. build.rs scans
// this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and
// a scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=44302 name=REMOTE_DATA_REPLY args=kksi result=void lsl=RemoteDataReply cfn=ll_remote_data_reply tables=ll scene=write

int ll_remote_data_reply(lua_State *L) {
    FerroanSceneArgs args{};
    size_t len = 0;
    // Both keys ride the scene key reader, each into its own buffer: a key
    // object answers its text — the compact bytes formatted as the engine's
    // key-to-string cast writes them, a string or LSL-mode key as they are
    // — and the buffers are this trampoline's own, alive through the call.
    char channel_text[FERROAN_SCENE_KEY_BYTES + 1];
    char message_text[FERROAN_SCENE_KEY_BYTES + 1];
    const uint8_t *channel = scene_key(L, 1, &len, channel_text, sizeof(channel_text));
    args.text[0] = channel;
    args.text_len[0] = len;
    args.text_count = 1;
    const uint8_t *message_id = scene_key(L, 2, &len, message_text, sizeof(message_text));
    args.text[1] = message_id;
    args.text_len[1] = len;
    args.text_count = 2;
    const uint8_t *sdata = pure_string(L, 3, &len);
    args.text[2] = sdata;
    args.text_len[2] = len;
    args.text_count = 3;
    args.ints[0] = pure_int(L, 4);
    args.int_count = 1;
    scene_invoke(L, FERROAN_SCENE_REMOTE_DATA_REPLY, args);
    // The pin's ScriptSleep(3000) runs on every path (15548), through the
    // engine's own sleep the llSleep binding writes: the drive reads it at
    // the slice boundary and parks the session for the three seconds. A
    // frame refusal never returns here — it stops the script — so the sleep
    // belongs to the paths the pin survives, which are all of them.
    Script *script = Script::fromLuaState(L);
    if (script != nullptr) {
        script->setSleep(script->getSleep() + 3.0f);
        // The trampoline's sleep is one the host glue wrote for
        // the script: the drive marks it and serves it as the
        // script's park, and drops an unmarked sleep as the
        // engine's (Q630a).
        mark_host_sleep(script);
    }
    return 0;
}