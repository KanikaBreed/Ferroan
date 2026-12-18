// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osStringRemove (P4.F1.12, Q346): a string and two integers (the offset and
// the count), a string result — what is left once the window is cut out. The
// Rust body is crate::functions::os_string_remove; the pin's line is cited
// there.
//
// The name is ungated upstream (LSLSystemAPI.cs 12531 makes no OsslCheck()
// call), so this trampoline makes no master-switch stop and answers with the
// switch off, the way the recording's `denied` section pins.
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

// ferroan-binding id=34606 name=OS_STRING_REMOVE rust=os_string_remove args=sii result=str lsl=osStringRemove cfn=ll_os_string_remove tables=ossl

int ll_os_string_remove(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return pure_invoke(L, FERROAN_PURE_OS_STRING_REMOVE, args);
}