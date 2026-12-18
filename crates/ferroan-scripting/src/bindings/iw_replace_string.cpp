// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwReplaceString (P4.F1.12, Q346): three strings (the string, the pattern
// and the replacement), a string result — every occurrence replaced, under
// the pin's own 1024-unit limit on the two arguments. The Rust body is
// crate::functions::iw_replace_string_entry, which maps
// crate::functions::iw_replace_string onto the outcome: the pin builds the
// result with no cap and Ferroan refuses past `script.replace-chars`
// (docs/LIMITS.md), the same limit id `llReplaceSubString` and
// `osStringReplace` carry, and the marker's `result=outcome` lets the body
// carry its own throw text. The pin's lines are cited there.
//
// The `IW_` name is the convention the four P4.F1.7 entries follow: the
// generated registration puts the cut name on `ll`, the way `ll.ReverseString`
// and its three siblings sit there, and `register_iw` in executor.cpp binds
// the same trampoline on the `iw` table under both keys — the cut name SLua
// scripts call (`iw.ReplaceString`) and the full name the patched LSL
// compiler imports (`iw.iwReplaceString`, D167) — so an LSL call reaches the
// body and not register_ossl's placeholder. tests/bindings_generated.rs ties
// the two sides together.
//
// Not OSSL, so no master-switch stop: the pin's `iwReplaceString` (15674)
// makes no `OsslCheck()` call and answers with the switch off, the way the
// recording's `denied` section pins.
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

// ferroan-binding id=34610 name=IW_REPLACE_STRING rust=iw_replace_string_entry args=sss result=outcome lsl=ReplaceString cfn=ll_iw_replace_string tables=ll

int ll_iw_replace_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t pattern_len = 0;
    args.str[1] = pure_string(L, 2, &pattern_len);
    args.str_len[1] = pattern_len;
    size_t replacement_len = 0;
    args.str[2] = pure_string(L, 3, &replacement_len);
    args.str_len[2] = replacement_len;
    args.str_count = 3;
    return pure_invoke(L, FERROAN_PURE_IW_REPLACE_STRING, args);
}