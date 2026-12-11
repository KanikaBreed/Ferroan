// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// One entry for two LSL functions (P4.F1.7, Q341). `llSubStringIndex`
// imports `ll.SubStringIndex` (the compiler cuts `ll`, LSLCompiler.cpp
// 2066-2071) and `iwSubStringIndex` imports `iw.iwSubStringIndex` (D167);
// register_iw binds this same entry there. The arity tells them apart: two
// arguments are `llSubStringIndex(source, pattern)`, four are
// `iwSubStringIndex(source, pattern, offset, isCaseSensitive)`. The
// builtins file declares those signatures, and a call with another count is
// not a call to either function. The two ids carry one trampoline and one
// registration, so this file holds two markers: id 7 for the two-argument
// body crate::functions::sub_string_index and id 11 for the four-argument
// body crate::functions::sub_string_index_iw_entry, which carries the pin's
// past-the-end throw. Both markers name the same `cfn`, `lsl` and tables,
// and build.rs registers the entry once.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure site
// in executor.cpp, where FerroanPureArgs, pure_string, pure_int and
// pure_invoke are already defined and the FERROAN_PURE_* enum sits above.
// build.rs scans this directory and generates the enum, the registration
// and the Rust dispatch from the markers below, so no shared file lists
// this binding. The row that adds one edits no shared listing on that side;
// its Rust body still goes into the `mod` declaration and the
// `pub(crate) use` list of src/functions/mod.rs, the one shared file a row
// edits.

// ferroan-binding id=7 name=SUB_STRING_INDEX rust=sub_string_index args=ss result=int lsl=SubStringIndex cfn=ll_substring_index tables=ll
// ferroan-binding id=11 name=IW_SUB_STRING_INDEX rust=sub_string_index_iw_entry args=ssii result=outcome lsl=SubStringIndex cfn=ll_substring_index tables=ll

int ll_substring_index(lua_State *L) {
    int n = lua_gettop(L);
    if (n == 2 || n == 4) {
        FerroanPureArgs args{};
        size_t len = 0;
        args.str[0] = pure_string(L, 1, &len);
        args.str_len[0] = len;
        size_t pattern_len = 0;
        args.str[1] = pure_string(L, 2, &pattern_len);
        args.str_len[1] = pattern_len;
        args.str_count = 2;
        if (n == 4) {
            args.ints[0] = pure_int(L, 3);
            args.ints[1] = pure_int(L, 4);
            args.int_count = 2;
            return pure_invoke(L, FERROAN_PURE_IW_SUB_STRING_INDEX, args);
        }
        return pure_invoke(L, FERROAN_PURE_SUB_STRING_INDEX, args);
    }
    luaL_error(L, "SubStringIndex takes two or four arguments");
    return 0;
}