// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osDrawText (P4.G16.1, Q522): the text command on the carried draw list.
// The pin's body is `osDrawText(string drawList, string text)`
// (LSLSystemAPI.cs 13890 at Pin10 7dbaf74dd6, declaration ISystemAPI.cs
// 690, upstream OSSL_Api.cs 1294-1299): `drawList + "Text " + text + "; "`
// behind the bare `OsslCheck()`. The text crosses as itself — the two string
// slots of the argument block, the pure grammar's narrowest two-string call.
// The Rust body is crate::functions::os_draw_text.
//
// The entry lives on the `ossl` table under its full name (D167's OSSL
// routing); the patched compiler declares the form at
// `slua-patch/ossl-builtins.txt` 352, so the call compiles today and the
// placeholder `register_ossl` installs until this binding replaces it at the
// `register_pure(L, "ossl")` site. The id carries Q522's block,
// 52200-52299, and is this row's second.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure site
// in executor.cpp, where FerroanPureArgs, pure_string, pure_int and
// pure_invoke are already defined and the FERROAN_PURE_* enum sits above.
// build.rs scans this directory and generates the enum, the registration
// and the Rust dispatch from the marker below, so no shared file lists this
// binding. The row that adds one edits no shared listing on that side; its
// Rust body still goes into the `mod` declaration and the
// `pub(crate) use` list of src/functions/mod.rs, the one shared file a row
// edits.

// ferroan-binding id=52201 name=ODRAW_TEXT rust=os_draw_text args=ss result=outcome lsl=osDrawText cfn=os_draw_text tables=ossl

int os_draw_text(lua_State *L) {
    FerroanPureArgs args{};
    size_t draw_len = 0;
    args.str[0] = pure_string(L, 1, &draw_len);
    args.str_len[0] = draw_len;
    size_t text_len = 0;
    args.str[1] = pure_string(L, 2, &text_len);
    args.str_len[1] = text_len;
    args.str_count = 2;
    return pure_invoke(L, FERROAN_PURE_ODRAW_TEXT, args);
}