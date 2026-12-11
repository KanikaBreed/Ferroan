// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llXorBase64Strings (P4.F1.8, Q342): two string arguments, a string result,
// and the pin's 300 ms ScriptSleep recorded on the run's context before the
// body. The Rust body is crate::functions::xor_base64_strings_entry; the pin's
// lines are cited there.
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

// ferroan-binding id=34204 name=XOR_BASE64_STRINGS rust=xor_base64_strings_entry args=ss result=outcome lsl=XorBase64Strings cfn=ll_xor_base64_strings tables=ll

int ll_xor_base64_strings(lua_State *L) {
    // The pin sleeps 300 ms before the body (ScriptSleep at 15864, the
    // first statement of the call). The record keeps the last sleep the
    // run wrote; the sleep heap and the wake are P4.23's table, so the
    // trampoline records the number and does not park the script. Every
    // environment installs the binding — the generated `register_pure`
    // reaches populate_say, populate_start and populate_print — and the
    // host context is whichever record the environment runs, so the write
    // goes through the `HostRecord` base every context inherits and checks
    // its `kind` tag: the default-script and scheduled contexts (`Say`)
    // take it, the region-start context (a `Start`) keeps it out, and a
    // null script or a null context records nothing.
    Script *script = Script::fromLuaState(L);
    if (script != nullptr) {
        void *context = script->getHostContext();
        if (context != nullptr) {
            auto *record = static_cast<HostRecord *>(context);
            if (record->kind == HostRecordKind::Say) {
                record->sleep_ms = 300;
            }
        }
    }
    FerroanPureArgs args{};
    size_t len1 = 0;
    size_t len2 = 0;
    args.str[0] = pure_string(L, 1, &len1);
    args.str_len[0] = len1;
    args.str[1] = pure_string(L, 2, &len2);
    args.str_len[1] = len2;
    args.str_count = 2;
    return pure_invoke(L, FERROAN_PURE_XOR_BASE64_STRINGS, args);
}
