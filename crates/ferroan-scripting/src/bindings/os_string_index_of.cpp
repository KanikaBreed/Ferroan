// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// One entry for two LSL functions (P4.F1.12, Q346). `osStringIndexOf`
// imports `ossl.osStringIndexOf` (the compiler strips `os`, D167) and the
// builtins file declares both forms: three arguments are
// `osStringIndexOf(src, value, ignorecase)` and five are
// `osStringIndexOf(src, value, offset, count, ignorecase)`. The arity tells
// them apart, the way `llSubStringIndex`'s two and four arguments do, and a
// call with another count is not a call to either function.
//
// Both markers name one trampoline, one `lsl` name and one table, and build.rs
// registers the entry once; the two ids carry the two bodies, id 34602 for
// crate::functions::os_string_index_of_entry over os_string_index_of and id
// 34603 for crate::functions::os_string_index_of_range_entry. The name is
// gated: the pin's OsslCheck() is the function's first statement (12497 and
// 12505), and a pure marker runs the gate in its own Rust body — the generator
// refuses a `gate` key on one — so each entry makes the master-switch test
// first and a denial leaves as the kill the pure path raises, the route Q432d's
// draw and pen-colour bodies take. The arity check stays in the trampoline: it
// is not a call to either function and so never reaches the gate.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure site
// in executor.cpp, where FerroanPureArgs, pure_string, pure_int, pure_invoke
// are already declared and the FERROAN_PURE_* enum sits above. build.rs scans
// this directory and generates the enum, the
// registration and the Rust dispatch from the markers below, so no shared
// file lists this binding. The row that adds one edits no shared listing on
// that side; its Rust bodies still go into the `mod` declaration and the
// `pub(crate) use` list of src/functions/mod.rs, the one shared file a row
// edits.

// ferroan-binding id=34602 name=OS_STRING_INDEX_OF rust=os_string_index_of_entry args=ssi result=outcome lsl=osStringIndexOf cfn=ll_os_string_index_of tables=ossl
// ferroan-binding id=34603 name=OS_STRING_INDEX_OF_RANGE rust=os_string_index_of_range_entry args=ssiii result=outcome lsl=osStringIndexOf cfn=ll_os_string_index_of tables=ossl

int ll_os_string_index_of(lua_State *L) {
    int n = lua_gettop(L);
    if (n != 3 && n != 5) {
        luaL_error(L, "osStringIndexOf takes three or five arguments");
        return 0;
    }
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t value_len = 0;
    args.str[1] = pure_string(L, 2, &value_len);
    args.str_len[1] = value_len;
    args.str_count = 2;
    if (n == 5) {
        args.ints[0] = pure_int(L, 3);
        args.ints[1] = pure_int(L, 4);
        args.ints[2] = pure_int(L, 5);
        args.int_count = 3;
        return pure_invoke(L, FERROAN_PURE_OS_STRING_INDEX_OF_RANGE, args);
    }
    args.ints[0] = pure_int(L, 3);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_OS_STRING_INDEX_OF, args);
}