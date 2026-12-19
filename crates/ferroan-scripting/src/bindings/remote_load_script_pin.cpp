// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llRemoteLoadScriptPin (Q452, the P4.G6.6 row's load): a key target, the
// script name, the pin, the running flag and the start parameter — the
// signature the Phlox table declares `VarType.Void` over
// `VarType.Key`, `VarType.String` and three `VarType.Integer`s (Defaults.cs
// 1784-1791 at Pin10 7dbaf74dd6), the engine's builtins declare the same
// (builtins.txt 354) and the grammar carries (funcs.txt 253). The pin's body
// (LSLSystemAPI.cs 2965-2968) hands all five to the shared
// `RemoteLoadScriptPin` (2979-3074), which runs the refusals in its own
// order — a zero pin, an unparseable target, a target the scene does not
// resolve, a target owned by someone else, the script's own part, a missing
// script item in the source's task inventory (`Type == 10`, the LSL asset
// type), a destination without Modify, a destination with no pin set and a
// destination whose pin differs — and on the passing path copies the source
// item into the target's task inventory and rez's it
// (`World.RezScriptFromPrim`, Scene.Inventory.cs 2753-2856) with the running
// flag and the start parameter. Every path, the refusals included, ends in
// `ScriptSleep(3000)` (3073, and 2984, 2991, 3000, 3006, 3012 and 3035 for
// the early refusals' own); the engine's
// `NextWakeup` is overwritten by the last sleep, so the 15 ms a throttled
// say or shout leaves under it is subsumed and the run sleeps three seconds
// (the pin's own test rig, which accumulates the delays, reads 3015 —
// RemoteLoadPinTests.cs — and the engine is the reference here).
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs the refusal chain against the
// stored scene in the pin's order and answers the code the trampoline below
// turns into the pin's own chat — the shout texts and the two `llSay` texts
// verbatim, the not-found's target in the pin's `destId.ToString()` spelling
// (`canonical_uuid_text` mirrors `omv_uuid`'s acceptance of the pin's
// `UUID.TryParse`). The passing path writes the copied item into the
// target's stored task inventory here and posts the start to the region's
// remote-load worker, which fetches the item's asset and rez's it on the
// script thread (the frame does no I/O); the code the answer carries is the
// pin's `1/0/-1/-2` return collapsed to the one outcome the void LSL
// signature can show — the codes below — and never reaches the script.
//
// The sleep is the trampoline's, through the engine's own sleep the llSleep
// binding writes (`ll_start_sleep` below the include site does the same
// write): the drive reads it at the slice boundary and parks the session for
// the three seconds, as the pin's scheduler parks the sleeping script
// (PhloxExecutionScheduler.cs CheckSleepingScripts 1564). A frame refusal
// never returns here — it stops the script — so the sleep belongs to the
// paths the pin survives, which are all of them.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_key,
// scene_invoke and the FERROAN_SCENE_* enum sit above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding, and a scene
// binding's row edits no shared Rust file at all: the answer is the frame's
// handler.

// ferroan-binding id=45201 name=REMOTE_LOAD_SCRIPT_PIN args=ksiii result=int lsl=RemoteLoadScriptPin cfn=ll_remote_load_script_pin tables=ll scene=write

// `host_shout` and `host_say` are defined below this include site
// (executor.cpp); `canonical_uuid_text` above it. The signatures are their
// own, and the definitions follow these declarations in the same
// translation unit.
void host_shout(lua_State *L, const std::string &detail);
void host_say(lua_State *L, int32_t channel, const std::string &text);
bool canonical_uuid_text(const char *text, size_t len, char *out);

// The frame's outcome codes, the handler's mirror of the pin's paths. Code
// 0 is the pin's passing path (its `ret = 1`); 1 to 9 are the pin's nine
// refusals in the pin's order, the codes 8 and 9 the pin's `-2` and `-1`
// returns and the rest its `0`; 10 and 11 are Ferroan's own — the start
// queue full and the part's task inventory at its cap — the exceptions the
// pin's `catch` cannot reach synchronously, reported on their limit ids and
// recorded in docs/found/Q452.md.
int ll_remote_load_script_pin(lua_State *L) {
    FerroanSceneArgs args{};
    size_t len = 0;
    // The target rides the scene key reader into this trampoline's own
    // buffer, alive through the call: a key object answers its text — the
    // compact bytes rendered as the engine's key-to-string cast writes them
    // — and a string or LSL-mode key answers as it is, which is the form the
    // pin's boundary carries (the scene readers' comment, executor.cpp).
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
    args.ints[2] = pure_int(L, 5);
    args.int_count = 3;
    int pushed = scene_invoke(L, FERROAN_SCENE_REMOTE_LOAD_SCRIPT_PIN, args);
    // The generated arm admitted the frame's answer as the marker's `int`:
    // the outcome code, popped here so the void LSL answer carries nothing
    // (the LSL signature is void, Defaults.cs 1784-1791), the shape
    // Q443's llOpenRemoteDataChannel runs for its sleep signal.
    if (pushed == 1) {
        int32_t code = lua_tointegerx(L, -1, nullptr);
        lua_pop(L, 1);
        switch (code) {
        case 1:
            // LSLSystemAPI.cs 2983: the zero pin.
            host_shout(L, "llRemoteLoadScriptPin: PIN cannot be zero.");
            break;
        case 2: {
            // 2990: the unparseable target, on llSay's channel with the raw
            // text as the script wrote it — the pin concatenates the target
            // it was handed, not a parsed id.
            std::string text = "Could not parse key ";
            text.append(reinterpret_cast<const char *>(args.text[0]), args.text_len[0]);
            host_say(L, 0, text);
            break;
        }
        case 3: {
            // 2999: the target the scene does not resolve, the pin's
            // `destId.ToString()` — the dashed lowercase spelling of the
            // parsed target, which `canonical_uuid_text` mirrors.
            std::string text = "llRemoteLoadScriptPin: Target prim [";
            char canonical[37];
            if (canonical_uuid_text(
                    reinterpret_cast<const char *>(args.text[0]), args.text_len[0], canonical)) {
                text.append(canonical);
            } else {
                // The frame answers this code only after its own parse of
                // the same text succeeded, and the mirror and that parse
                // agree on every input the frame can admit; a disagreement
                // is the mirror's bug, and the raw text answers it rather
                // than kill the script over one.
                text.append(reinterpret_cast<const char *>(args.text[0]), args.text_len[0]);
            }
            text.append("] not found.");
            host_shout(L, text);
            break;
        }
        case 4:
            // 3005: the target owned by someone else.
            host_shout(L, "llRemoteLoadScriptPin: Target prim ownership does not match.");
            break;
        case 5:
            // 3011: the script's own part.
            host_shout(L, "llRemoteLoadScriptPin: Target prim cannot be the source prim.");
            break;
        case 6: {
            // 3034: the name the source's task inventory does not hold, on
            // llSay's channel with the raw name.
            std::string text = "Could not find script ";
            text.append(reinterpret_cast<const char *>(args.text[1]), args.text_len[1]);
            host_say(L, 0, text);
            break;
        }
        case 7:
            // 3046: the destination without Modify. The pin's `ScriptShoutError`.
            host_shout(L, "llRemoteLoadScriptPin: Destination lacks Modify permission.");
            break;
        case 8:
            // 3051: the destination with no pin set — the pin's `ret = -2`,
            // its plain `ShoutError`, which carries no ChatSleep of its own.
            host_shout(L, "llRemoteLoadScriptPin: Script update denied - PIN not set.");
            break;
        case 9:
            // 3056: the destination whose pin differs — the pin's `ret = -1`.
            host_shout(L, "llRemoteLoadScriptPin: Script update denied - PIN mismatch.");
            break;
        case 10:
            // Ferroan's own, where the pin's `catch` (3065-3070) has no
            // synchronous counterpart: the start queue is full, the copied
            // item stays and the script hears the refusal as the pin's catch
            // hears an exception, on this row's limit id
            // (`region.remote-load-jobs`).
            host_shout(L, "llRemoteLoadScriptPin: the remote-load start queue is full");
            break;
        case 11:
            // Ferroan's own, the task-inventory cap the pin does not have
            // (`object.task-items`): the part holds no room, nothing is
            // copied and nothing is posted.
            host_shout(L, "llRemoteLoadScriptPin: the part holds no room for another task item");
            break;
        default:
            // The handler answers no other code; an unknown one is the
            // internal mismatch the tests hold out, and the script goes on
            // silently rather than die on a text neither side wrote.
            break;
        }
    }
    // The pin's ScriptSleep(3000) runs on every path (3073, and 2984,
    // 2991, 3000, 3006, 3012 and 3035 for the early refusals' own), through
    // the engine's own sleep the llSleep binding
    // writes: the drive reads it at the slice boundary and parks the session
    // for the three seconds.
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