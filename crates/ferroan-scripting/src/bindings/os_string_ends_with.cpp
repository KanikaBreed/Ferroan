// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osStringEndsWith (P4.F1.12, Q346): two strings and an integer (the
// case-insensitive flag), an integer result. The Rust body is
// crate::functions::os_string_ends_with_entry, which runs the gate and then
// crate::functions::os_string_ends_with; the pin's line is cited there.
//
// The name is gated: the pin's OsslCheck() is the function's first statement
// (LSLSystemAPI.cs 12489), and a pure marker runs the gate in its own Rust
// body — the generator refuses a `gate` key on one — so the entry makes the
// master-switch test first and a denial leaves as the kill the pure path
// raises, the route Q432d's draw and pen-colour bodies take. With the switch
// off the call stops the script with the gate's text.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure site
// in executor.cpp, where FerroanPureArgs, pure_string, pure_int, pure_invoke
// are already declared and the FERROAN_PURE_* enum sits above. build.rs scans
// this directory and generates the enum, the
// registration and the Rust dispatch from the marker below, so no shared
// file lists this binding. The row that adds one edits no shared listing on
// that side; its Rust body still goes into the `mod` declaration and the
// `pub(crate) use` list of src/functions/mod.rs, the one shared file a row
// edits.

// ferroan-binding id=34601 name=OS_STRING_ENDS_WITH rust=os_string_ends_with_entry args=ssi result=outcome lsl=osStringEndsWith cfn=ll_os_string_ends_with tables=ossl

int ll_os_string_ends_with(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t value_len = 0;
    args.str[1] = pure_string(L, 2, &value_len);
    args.str_len[1] = value_len;
    args.str_count = 2;
    args.ints[0] = pure_int(L, 3);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_OS_STRING_ENDS_WITH, args);
}