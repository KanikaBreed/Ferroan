// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llOpenRemoteDataChannel (Q443, the P4.G5.1 remote-data row's open): no
// arguments, and the LSL signature is void (the Phlox table declares it
// `VarType.Void` with no parameters, Defaults.cs 1791-1797 at Pin10
// 7dbaf74dd6; the grammar carries `llOpenRemoteDataChannel()` with no
// answer, grammar/funcs.txt 254). The pin's body (LSLSystemAPI.cs
// 15484-15510) asks the world for the module, returns without sleeping when
// the module is absent or not enabled (15490 — a disabled module is never
// registered, `XMLRPCModule.cs` 142-153, so the world's answer is null),
// opens the channel under the item's holder lock (`WhileOurs`, 586-597:
// the lock guards against the region removing the script mid-setup; the
// frame handler runs inside the script's own drive, where the script is
// alive by definition, so the guard has no Ferroan counterpart), posts the
// `remote_data` open event {1, channel, NULL_KEY, "", 0, ""} to the script's
// own item (15502-15503), and sleeps one second (15509, `ScriptSleep`
// 241-250: the scheduler parks the session on its sleep heap,
// PhloxExecutionScheduler.cs CheckSleepingScripts 1564). The router
// registration at 15497-15500 has no Ferroan counterpart: the router is how
// an inbound HTTP receiver names itself, and the transport row owns that.
//
// The frame thread answers this call (D39): the handler in
// crates/ferroan-scene/src/frame.rs runs the body's rules through the
// installed [`RemoteDataDoor`], posts the open event to the script thread
// without waiting for it, and answers with the integer this trampoline reads
// as its sleep signal — 1 the module answered and the body's one-second
// sleep runs, 0 the module is absent or disabled and the body returned
// without one. The integer never reaches the script (the LSL answer is
// void); a module bound refusal answers 1 without the event, as the pin's
// catch answers the sleep with no post (15505-15509).
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure and
// register_scene site in executor.cpp, where FerroanSceneArgs, scene_invoke
// and the FERROAN_SCENE_* enum sit above. build.rs scans this directory and
// generates the enum, the registration and the Rust dispatch from the marker
// below, so no shared file lists this binding, and a scene binding's row
// edits no shared Rust file at all: the answer is the frame's handler.

// ferroan-binding id=44300 name=OPEN_REMOTE_DATA_CHANNEL args= result=int lsl=OpenRemoteDataChannel cfn=ll_open_remote_data_channel tables=ll scene=read

int ll_open_remote_data_channel(lua_State *L) {
    FerroanSceneArgs args{};
    int pushed = scene_invoke(L, FERROAN_SCENE_OPEN_REMOTE_DATA_CHANNEL, args);
    // The generated arm admitted the frame's answer as the marker's `int`:
    // the sleep signal, popped here so the void LSL answer carries nothing.
    if (pushed == 1) {
        int32_t signal = lua_tointegerx(L, -1, nullptr);
        lua_pop(L, 1);
        if (signal == 1) {
            // The pin's ScriptSleep(1000) (15509) through the engine's own
            // sleep the llSleep binding writes (`ll_start_sleep` below the
            // include site does the same write): the drive reads it at the
            // slice boundary and parks the session, as the pin's scheduler
            // parks the sleeping script.
            Script *script = Script::fromLuaState(L);
            if (script != nullptr) {
                script->setSleep(script->getSleep() + 1.0f);
                // The trampoline's sleep is one the host glue wrote for
                // the script: the drive marks it and serves it as the
                // script's park, and drops an unmarked sleep as the
                // engine's (Q630a).
                mark_host_sleep(script);
            }
        }
    }
    return 0;
}