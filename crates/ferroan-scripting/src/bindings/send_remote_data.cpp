// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSendRemoteData (Q443, the P4.G5.1 remote-data row's outbound send): the
// key channel, the destination, the integer and the data text, in the LSL
// signature's order (`key llSendRemoteData(key channel, string dest,
// integer idata, string sdata)`, Defaults.cs 1798-1804 at Pin10
// 7dbaf74dd6; grammar/funcs.txt 255), and a key answer — the request id's
// text. The pin's body (LSLSystemAPI.cs 15511-15534) returns the all-zeros
// key text and sleeps three seconds when the module is absent (15517),
// returns the empty text without sleeping when its own outbound pre-check
// refuses the destination (15521-15522 — `OutboundAllowed` 15193-15202,
// which answers yes when no HTTP module is registered), and otherwise
// sleeps three seconds (15523) and returns the request id's text the module
// answered, the all-zeros text included when the module's own filter
// refused (`XMLRPCModule.cs` 385-389). An exception answers the sleep and
// the all-zeros text (15531-15532). The pre-check is ported: the door runs
// it before the module (`RemoteDataDoor::outbound_allowed`), the frame's
// handler answers the empty text where the pin's body returns
// `string.Empty` (15522), and this trampoline tells the refusal by that
// answer — the empty-text key, which no surviving path answers — and gives
// it the pre-check's own one-second sleep (15200) and its YEngine-form
// shout (15199, `YEngineError` 15212-15219: no "Script error: " prefix,
// cut to 1023 characters). Every other answer this trampoline receives
// carries 36-character UUID text and sleeps the three seconds. With no HTTP
// module installed the pre-check answers yes, as the pin's world does with
// none registered (15195) — every Ferroan region today, and the state the
// recording's harness is in.
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs the module's `send_remote_data`
// through the installed [`RemoteDataDoor`] — the send runs inline in the
// call, as the module's own contract states (docs/found/Q568.md) — and
// answers the request id's text, the all-zeros text on a filter refusal.
// The pin sleeps before the send and this sleeps after it; both park the
// script for the same three seconds around a send that completes inside the
// call, so the recording cannot tell them apart. The module's bound
// refusals (the 8,192-byte text cap and the outbound queue cap, under
// their own limit ids) answer the refusal, which stops the script: the pin
// bounds nothing here, and a refusal is Ferroan's own bound reporting
// through the frame's established shape.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke,
// the scene readers and the FERROAN_SCENE_* enum sit above. build.rs scans
// this directory and generates the enum, the registration and the Rust
// dispatch from the marker below, so no shared file lists this binding, and
// a scene binding's row edits no shared Rust file at all: the answer is the
// frame's handler.

// ferroan-binding id=44301 name=SEND_REMOTE_DATA args=ksis result=key lsl=SendRemoteData cfn=ll_send_remote_data tables=ll scene=write

// `host_yengine_error` is defined below this include site (executor.cpp);
// the signature is its own, and the definition follows this declaration in
// the same translation unit.
void host_yengine_error(lua_State *L, const std::string &text);

int ll_send_remote_data(lua_State *L) {
    FerroanSceneArgs args{};
    size_t len = 0;
    // The key channel rides the scene key reader: a key object answers its
    // text — the compact bytes formatted as the engine's key-to-string cast
    // writes them, a string or LSL-mode key as they are — and the cap
    // refuses a key past it. The channel is the raw text on the wire — the
    // method name when it is not a UUID (`XMLRPCModule.cs` 706-711) — and the
    // pin carries it at any length (`LSLSystemAPI.cs` 15511-15534 takes it as
    // a `string`, `XMLRPCModule.cs` 383-400 stores it with no length test), so
    // the cap is a Ferroan bound this call does not match: a channel text past
    // `FERROAN_SCENE_KEY_BYTES` stops the script here where the pin sends it,
    // the divergence `docs/found/Q443.md` records. The buffer is the
    // trampoline's own and stays alive through the call.
    char channel_text[FERROAN_SCENE_KEY_BYTES + 1];
    const uint8_t *channel = scene_key(L, 1, &len, channel_text, sizeof(channel_text));
    args.text[0] = channel;
    args.text_len[0] = len;
    args.text_count = 1;
    // The destination keeps its own length: the refusal shout below reads
    // it after the call, and `len` carries the last reader's length by then.
    size_t dest_len = 0;
    const uint8_t *dest = pure_string(L, 2, &dest_len);
    args.text[1] = dest;
    args.text_len[1] = dest_len;
    args.text_count = 2;
    args.ints[0] = pure_int(L, 3);
    args.int_count = 1;
    const uint8_t *sdata = pure_string(L, 4, &len);
    args.text[2] = sdata;
    args.text_len[2] = len;
    args.text_count = 3;
    int pushed = scene_invoke(L, FERROAN_SCENE_SEND_REMOTE_DATA, args);
    // The pin's outbound pre-check refusal (LSLSystemAPI.cs 15521-15522,
    // OutboundAllowed 15193-15202): the frame's handler answers the empty
    // text where the pin's body returns `string.Empty` (15522), and the
    // engine's string-to-key cast makes it the empty-text key (llsl.cpp
    // 410-412 and 1251: "(key)\"\" is distinct from NULL_KEY in LSL"). The
    // empty text is the refusal's whole signal — every other surviving
    // answer carries 36-character UUID text and the body's three-second
    // sleep (15517, 15523) — so it reads as the engine's key and decides
    // the sleep and the shout: the pre-check's own one-second
    // `ScriptSleep(1000)` (15200) and its YEngine-form shout (15199). The
    // text rides the argument's own bytes, which stay rooted on the stack
    // for the call and the push that followed it; the string is built here,
    // after the protected call, so no copy is alive across a longjmp.
    float sleep_seconds = 3.0f;
    if (pushed == 1 && luaSL_lsl_type(L, -1) == static_cast<uint8_t>(LSLIType::LST_KEY)) {
        bool compressed = false;
        const char *answer = luaSL_checkuuid(L, -1, &compressed);
        if (answer != nullptr && !compressed && answer[0] == '\0') {
            std::string detail = "llSendRemoteData: Request to ";
            detail.append(reinterpret_cast<const char *>(dest), dest_len);
            detail += " disallowed by filter";
            host_yengine_error(L, detail);
            sleep_seconds = 1.0f;
        }
    }
    // The pin's ScriptSleep through the engine's own sleep the llSleep
    // binding writes: the drive reads it at the slice boundary and parks the
    // session — three seconds on every path the body survives (15517,
    // 15523, 15531), the pre-check's one second on its refusal (15200).
    Script *script = Script::fromLuaState(L);
    if (script != nullptr) {
        script->setSleep(script->getSleep() + sleep_seconds);
        // The trampoline's sleep is one the host glue wrote for
        // the script: the drive marks it and serves it as the
        // script's park, and drops an unmarked sleep as the
        // engine's (Q630a).
        mark_host_sleep(script);
    }
    // The pushed key answer is the trampoline's return: the request id's
    // text, the all-zeros text the module's filter refusal answered, or the
    // empty text the pre-check's refusal answered.
    return pushed;
}