// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwReverseString (P4.F1.7, Q341): one string argument, a string result.
// The Rust body is crate::functions::reverse_string; the pin's line is
// cited there. The entry also goes on the SLua `iw` table through
// `register_iw` in executor.cpp, which creates that table (D124) and stays
// hand-written; the generated `register_pure` fills `ll`, the one table the
// marker names.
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

// ferroan-binding id=12 name=IW_REVERSE_STRING rust=reverse_string args=s result=str lsl=ReverseString cfn=ll_reverse_string tables=ll

int ll_reverse_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    return pure_invoke(L, FERROAN_PURE_IW_REVERSE_STRING, args);
}