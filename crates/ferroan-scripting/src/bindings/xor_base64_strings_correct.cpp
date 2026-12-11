// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llXorBase64StringsCorrect (P4.F1.8, Q342): two string arguments, a string
// result; the pin's IndexOutOfRangeException wording rides in the outcome.
// The Rust body is crate::functions::xor_base64_strings_correct_entry; the
// pin's line is cited there.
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

// ferroan-binding id=34205 name=XOR_BASE64_STRINGS_CORRECT rust=xor_base64_strings_correct_entry args=ss result=outcome lsl=XorBase64StringsCorrect cfn=ll_xor_base64_strings_correct tables=ll

int ll_xor_base64_strings_correct(lua_State *L) {
    FerroanPureArgs args{};
    size_t len1 = 0;
    size_t len2 = 0;
    args.str[0] = pure_string(L, 1, &len1);
    args.str_len[0] = len1;
    args.str[1] = pure_string(L, 2, &len2);
    args.str_len[1] = len2;
    args.str_count = 2;
    return pure_invoke(L, FERROAN_PURE_XOR_BASE64_STRINGS_CORRECT, args);
}
