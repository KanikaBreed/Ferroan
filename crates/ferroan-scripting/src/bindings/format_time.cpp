// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwFormatTime (P4.G27.11, Q567): an integer second, an integer isUTC flag
// and a string format, a string result the pin's DateTime.ToString writes —
// the .NET 10 format engine the Rust body crate::functions::format_time
// reproduces, with the pin's line cited there. An outcome, so the
// FormatException the runtime throws for a bad format stops the script the
// way the pin's does. The entry also goes on the SLua `iw` table through
// `register_iw` in executor.cpp, which creates that table (D124) and stays
// hand-written; the generated `register_pure` fills `ll`, the one table the
// marker names.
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

// ferroan-binding id=56702 name=IW_FORMAT_TIME rust=format_time args=iis result=outcome lsl=FormatTime cfn=ll_format_time tables=ll

int ll_format_time(lua_State *L) {
    FerroanPureArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.ints[1] = pure_int(L, 2);
    size_t len = 0;
    args.str[0] = pure_string(L, 3, &len);
    args.str_len[0] = len;
    args.int_count = 2;
    args.str_count = 1;
    return pure_invoke(L, FERROAN_PURE_IW_FORMAT_TIME, args);
}