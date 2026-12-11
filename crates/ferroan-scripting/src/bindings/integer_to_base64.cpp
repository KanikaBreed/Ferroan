// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llIntegerToBase64 (P4.F1.8, Q342): one integer argument, a string result.
// The Rust body is crate::functions::integer_to_base64; the pin's line is cited
// there.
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

// ferroan-binding id=34202 name=INTEGER_TO_BASE64 rust=integer_to_base64 args=i result=str lsl=IntegerToBase64 cfn=ll_integer_to_base64 tables=ll

int ll_integer_to_base64(lua_State *L) {
    FerroanPureArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_INTEGER_TO_BASE64, args);
}
