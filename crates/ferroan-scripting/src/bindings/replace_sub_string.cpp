// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llReplaceSubString (P4.F1.7, Q341): three strings and an integer (the
// count), a string result. The Rust body is
// crate::functions::replace_sub_string_entry, which maps
// crate::functions::replace_sub_string onto the outcome: the pin's
// OverflowException at a count of i32::MIN and Ferroan's
// `script.replace-chars` refusal both throw, and the marker's
// `result=outcome` lets the body carry its own throw text. The pin's lines
// are cited there.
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

// ferroan-binding id=8 name=REPLACE_SUB_STRING rust=replace_sub_string_entry args=sssi result=outcome lsl=ReplaceSubString cfn=ll_replace_substring tables=ll

int ll_replace_substring(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t pattern_len = 0;
    args.str[1] = pure_string(L, 2, &pattern_len);
    args.str_len[1] = pattern_len;
    size_t replacement_len = 0;
    args.str[2] = pure_string(L, 3, &replacement_len);
    args.str_len[2] = replacement_len;
    args.str_count = 3;
    args.ints[0] = pure_int(L, 4);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_REPLACE_SUB_STRING, args);
}