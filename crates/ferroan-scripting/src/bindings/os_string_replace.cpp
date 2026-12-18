// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osStringReplace (P4.F1.12, Q346): three strings (the source, the old value
// and the new one), a string result — every occurrence replaced, the way
// `String.Replace` answers it. The Rust body is
// crate::functions::os_string_replace_entry, which maps
// crate::functions::os_string_replace onto the outcome: the pin builds the
// result with no cap and Ferroan refuses past `script.replace-chars`
// (docs/LIMITS.md), the same limit id `llReplaceSubString` carries, and the
// marker's `result=outcome` lets the body carry its own throw text. The pin's
// lines are cited there.
//
// The name is ungated upstream (LSLSystemAPI.cs 12541 makes no OsslCheck()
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

// ferroan-binding id=34607 name=OS_STRING_REPLACE rust=os_string_replace_entry args=sss result=outcome lsl=osStringReplace cfn=ll_os_string_replace tables=ossl

int ll_os_string_replace(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t old_len = 0;
    args.str[1] = pure_string(L, 2, &old_len);
    args.str_len[1] = old_len;
    size_t new_len = 0;
    args.str[2] = pure_string(L, 3, &new_len);
    args.str_len[2] = new_len;
    args.str_count = 3;
    return pure_invoke(L, FERROAN_PURE_OS_STRING_REPLACE, args);
}