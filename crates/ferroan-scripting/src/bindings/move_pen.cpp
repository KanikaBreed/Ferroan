// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osMovePen (P4.G16.1, Q522): the pen's move on the carried draw list. The
// pin's body is `osMovePen(string drawList, int x, int y)`
// (LSLSystemAPI.cs 13884 at Pin10 7dbaf74dd6, declaration
// ISystemAPI.cs 687, upstream OSSL_Api.cs 1270-1275): `drawList + "MoveTo "
// + x + "," + y + ";"` behind the bare `OsslCheck()`. It is the one draw
// body whose answer carries no trailing space after its semicolon — the
// five-argument `osDrawLine` beside it (13886) ends the same move with
// `"; "` — and the recording's shapes section pins that byte. The Rust body
// is crate::functions::os_move_pen.
//
// The entry lives on the `ossl` table under its full name (D167's OSSL
// routing); the patched compiler declares the form at
// `slua-patch/ossl-builtins.txt` 349, so the call compiles today and the
// placeholder `register_ossl` installs until this binding replaces it at the
// `register_pure(L, "ossl")` site. The id carries Q522's block,
// 52200-52299, and this row's first of the seven.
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

// ferroan-binding id=52200 name=OMOVE_PEN rust=os_move_pen args=sii result=outcome lsl=osMovePen cfn=os_move_pen tables=ossl

int os_move_pen(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return pure_invoke(L, FERROAN_PURE_OMOVE_PEN, args);
}