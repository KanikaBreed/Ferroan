// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osDrawImage (P4.G16.1, Q522): the image command on the carried draw list.
// The pin's body is `osDrawImage(string drawList, int width, int height,
// string imageUrl)` (LSLSystemAPI.cs 13934 at Pin10 7dbaf74dd6,
// declaration ISystemAPI.cs 706, upstream OSSL_Api.cs 1466-1471):
// `drawList + "Image " + width + "," + height + "," + imageUrl + "; "`
// behind the bare `OsslCheck()`. The URL crosses as itself — no validation
// or fetching is this row's: the renderer is Phase 5 (P5.60a), and the
// answer is the command string the pin builds. The Rust body is
// crate::functions::os_draw_image.
//
// The entry lives on the `ossl` table under its full name (D167's OSSL
// routing); the patched compiler declares the form at
// `slua-patch/ossl-builtins.txt` 366, so the call compiles today and the
// placeholder `register_ossl` installs until this binding replaces it at the
// `register_pure(L, "ossl")` site. The id carries Q522's block,
// 52200-52299, and is this row's seventh and last.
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

// ferroan-binding id=52206 name=ODRAW_IMAGE rust=os_draw_image args=siis result=outcome lsl=osDrawImage cfn=os_draw_image tables=ossl

int os_draw_image(lua_State *L) {
    FerroanPureArgs args{};
    size_t draw_len = 0;
    args.str[0] = pure_string(L, 1, &draw_len);
    args.str_len[0] = draw_len;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    size_t url_len = 0;
    args.str[1] = pure_string(L, 4, &url_len);
    args.str_len[1] = url_len;
    args.str_count = 2;
    return pure_invoke(L, FERROAN_PURE_ODRAW_IMAGE, args);
}