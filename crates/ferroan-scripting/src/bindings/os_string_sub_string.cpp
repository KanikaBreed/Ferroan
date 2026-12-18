// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// One entry for two LSL functions (P4.F1.12, Q346). `osStringSubString`
// imports `ossl.osStringSubString` (the compiler strips `os`, D167) and the
// builtins file declares both forms: two arguments are
// `osStringSubString(src, offset)` and three are
// `osStringSubString(src, offset, length)`. The arity tells them apart, the
// way `llSubStringIndex`'s two and four arguments do, and a call with another
// count is not a call to either function.
//
// Both markers name one trampoline, one `lsl` name and one table, and
// build.rs registers the entry once; the two ids carry the two bodies, id
// 34608 for crate::functions::os_string_sub_string_entry over
// os_string_sub_string and id 34609 for os_string_sub_string_len_entry. Both
// answer a string, which their `Outcome` carries, and neither carries a throw.
//
// Both names are gated: the pin's `OsslCheck()` is each function's first
// statement (12551 and 12560), and a pure marker runs the gate in its own Rust
// body — the generator refuses a `gate` key on one — so each entry makes the
// master-switch test first and a denial leaves as the kill the pure path
// raises, the route Q432d's draw and pen-colour bodies take. The arity check
// stays in the trampoline: it is not a call to either function and so never
// reaches the gate.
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

// ferroan-binding id=34608 name=OS_STRING_SUB_STRING rust=os_string_sub_string_entry args=si result=outcome lsl=osStringSubString cfn=ll_os_string_sub_string tables=ossl
// ferroan-binding id=34609 name=OS_STRING_SUB_STRING_LEN rust=os_string_sub_string_len_entry args=sii result=outcome lsl=osStringSubString cfn=ll_os_string_sub_string tables=ossl

int ll_os_string_sub_string(lua_State *L) {
    int n = lua_gettop(L);
    if (n != 2 && n != 3) {
        luaL_error(L, "osStringSubString takes two or three arguments");
        return 0;
    }
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    if (n == 3) {
        args.ints[1] = pure_int(L, 3);
        args.int_count = 2;
        return pure_invoke(L, FERROAN_PURE_OS_STRING_SUB_STRING_LEN, args);
    }
    return pure_invoke(L, FERROAN_PURE_OS_STRING_SUB_STRING, args);
}