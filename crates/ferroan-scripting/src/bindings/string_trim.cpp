// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llStringTrim (P4.F1.7, Q341): a string and an integer (the trim type), a
// string result. The Rust body is crate::functions::string_trim; the pin's
// line is cited there.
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

// ferroan-binding id=6 name=STRING_TRIM rust=string_trim args=si result=str lsl=StringTrim cfn=ll_string_trim tables=ll

int ll_string_trim(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_STRING_TRIM, args);
}