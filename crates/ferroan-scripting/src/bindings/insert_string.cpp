// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llInsertString (P4.F1.7, Q341): a string, an integer (the index) and a
// string, in the LSL order target, index, source — the `args=sis` of the
// marker — and a string result. The Rust body is
// crate::functions::insert_string; the pin's line is cited there.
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

// ferroan-binding id=5 name=INSERT_STRING rust=insert_string args=sis result=str lsl=InsertString cfn=ll_insert_string tables=ll

int ll_insert_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t src_len = 0;
    args.str[1] = pure_string(L, 3, &src_len);
    args.str_len[1] = src_len;
    args.str_count = 2;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_INSERT_STRING, args);
}