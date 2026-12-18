// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osDrawFilledEllipse (P4.G16.1, Q522): the filled-ellipse command on the
// carried draw list. The pin's body is `osDrawFilledEllipse(string drawList,
// int width, int height)` (LSLSystemAPI.cs 13894 at Pin10
// 7dbaf74dd6, declaration ISystemAPI.cs 692, upstream OSSL_Api.cs
// 1310-1315): `drawList + "FillEllipse " + width + "," + height + "; "`
// behind the bare `OsslCheck()`. It is one of the four sized shapes with
// osDrawEllipse (13892), osDrawRectangle (13896) and osDrawFilledRectangle
// (13898), and the four share one Rust body behind one gate line
// (`ossl_shape` in crate::functions::ossl_draw), as the two polygon bodies
// share the polygon walk. The Rust body is
// crate::functions::os_draw_filled_ellipse.
//
// The entry lives on the `ossl` table under its full name (D167's OSSL
// routing); the patched compiler declares the form at
// `slua-patch/ossl-builtins.txt` 354, so the call compiles today and the
// placeholder `register_ossl` installs until this binding replaces it at the
// `register_pure(L, "ossl")` site. The id carries Q522's block,
// 52200-52299, and is this row's fourth.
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

// ferroan-binding id=52203 name=ODRAW_FILLED_ELLIPSE rust=os_draw_filled_ellipse args=sii result=outcome lsl=osDrawFilledEllipse cfn=os_draw_filled_ellipse tables=ossl

int os_draw_filled_ellipse(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return pure_invoke(L, FERROAN_PURE_ODRAW_FILLED_ELLIPSE, args);
}