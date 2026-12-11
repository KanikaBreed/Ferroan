// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwGetLocalTime (P4.G27.11, Q567): no arguments, an integer result — the
// Unix seconds of now plus the local zone's offset at now, the pin's line
// cited in the Rust body crate::functions::get_local_time. The entry also
// goes on the SLua `iw` table through `register_iw` in executor.cpp, which
// creates that table (D124) and stays hand-written; the generated
// `register_pure` fills `ll`, the one table the marker names.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure site
// in executor.cpp, where FerroanPureArgs, pure_string, pure_int and
// pure_invoke are already defined and the FERROAN_PURE_* enum sits above.
// build.rs scans this directory and generates the enum, the registration
// and the Rust dispatch from the marker below, so no shared file lists this
// binding. The row that adds one edits no shared listing on that side; its
// Rust body still goes into the `mod` declaration and the `pub(crate) use`
// list of src/functions/mod.rs, the one shared file a row edits.

// ferroan-binding id=56700 name=IW_GET_LOCAL_TIME rust=get_local_time args= result=int lsl=GetLocalTime cfn=ll_get_local_time tables=ll

int ll_get_local_time(lua_State *L) {
    FerroanPureArgs args{};
    return pure_invoke(L, FERROAN_PURE_IW_GET_LOCAL_TIME, args);
}