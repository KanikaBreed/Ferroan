// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llRemoteLoadScript (Q452, the P4.G6.6 row's deprecated call): two text and
// two integer arguments, no answer, and the pin's whole body
// (LSLSystemAPI.cs 10520-10524 at Pin10 7dbaf74dd6) is the shout
// `ShoutError("llRemoteLoadScript: Command deprecated - Use
// llRemoteLoadScriptPin instead")` (658-663, "Script error: " and all, on
// DEBUG_CHANNEL as Say chat) plus `ScriptSleep(3000)` — the SL wiki's
// "Command deprecated", which the body's own comment names. It reads and
// writes no scene state: every argument is ignored, the target is never
// parsed and nothing is loaded. The signature the Phlox table declares
// `VarType.Void` over `VarType.Key`, `VarType.String` and two
// `VarType.Integer`s (Defaults.cs 6937-6943), and the engine's builtins
// declare the same (builtins.txt 353); the name is in no grammar file — it
// is a table entry, as llRemoteDataSetRegion's is.
//
// The frame thread answers this call the way Q443's deprecated
// llRemoteDataSetRegion is answered: the handler in
// crates/ferroan-scene/src/frame.rs reads no state and writes none and
// answers void, which keeps the row's entries on the one bridge and holds a
// context-less run to the convention Q432c set (a scene call without a host
// stops the script with its own text — a divergence from the pin's body,
// which reaches no host at all, recorded in docs/found/Q452.md). The shout
// and the sleep are the host's, not the scene's: the trampoline below runs
// the shout through `host_shout` — the pin's ShoutError through this
// environment's chat path — and the sleep through the engine's own sleep the
// llSleep binding writes, and the script keeps running either way, as the
// pin's does.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_key,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=45202 name=REMOTE_LOAD_SCRIPT args=ksii result=void lsl=RemoteLoadScript cfn=ll_remote_load_script tables=ll scene=read

// `host_shout` is defined below this include site (executor.cpp); the
// signature is its own, and the definition follows this declaration in the
// same translation unit.
void host_shout(lua_State *L, const std::string &detail);

int ll_remote_load_script(lua_State *L) {
    FerroanSceneArgs args{};
    size_t len = 0;
    // The target rides the scene key reader into this trampoline's own
    // buffer, alive through the call, and the name the pure path's string
    // reader: the arguments cross as the pin's shim crosses them (the body
    // ignores all four), so a wrong-typed argument refuses here as the
    // engine's own conversion does.
    char target_text[FERROAN_SCENE_KEY_BYTES + 1];
    const uint8_t *target = scene_key(L, 1, &len, target_text, sizeof(target_text));
    args.text[0] = target;
    args.text_len[0] = len;
    args.text_count = 1;
    const uint8_t *name = pure_string(L, 2, &len);
    args.text[1] = name;
    args.text_len[1] = len;
    args.text_count = 2;
    args.ints[0] = pure_int(L, 3);
    args.ints[1] = pure_int(L, 4);
    args.int_count = 2;
    scene_invoke(L, FERROAN_SCENE_REMOTE_LOAD_SCRIPT, args);
    // The pin's one statement (LSLSystemAPI.cs 10522): the deprecation
    // shout on DEBUG_CHANNEL — `host_shout` prepends "Script error: " and
    // caps the text the way ShoutError's CapChatBytes does. Then the pin's
    // ScriptSleep(3000) (10523), through the engine's own sleep the llSleep
    // binding writes (`ll_start_sleep` below the include site does the same
    // write): the drive reads it at the slice boundary and parks the session
    // for the three seconds. A frame refusal never returns here — it stops
    // the script — so the sleep belongs to the paths the pin survives, which
    // are all of them.
    host_shout(
        L, "llRemoteLoadScript: Command deprecated - Use llRemoteLoadScriptPin instead");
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