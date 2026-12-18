// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// iwValidateURL (P4.F1.12, Q346): a string, an integer — `Convert.ToInt32` of
// the pin's `Uri.TryCreate(url, UriKind.Absolute)` under its `http`/`https`
// scheme check. The Rust body is crate::functions::iw_validate_url, which is
// not a URI parser but the accept matrix the probes recorded
// (docs/found/Q346.md, rounds 7-9); the pin's line is cited there.
//
// The `IW_` name is the convention the four P4.F1.7 entries follow: the
// generated registration puts the cut name on `ll`, the way `ll.ReverseString`
// and its three siblings sit there, and `register_iw` in executor.cpp binds
// the same trampoline on the `iw` table under both keys — the cut name SLua
// scripts call (`iw.ValidateURL`) and the full name the patched LSL compiler
// imports (`iw.iwValidateURL`, D167) — so an LSL call reaches the body and
// not register_ossl's placeholder. tests/bindings_generated.rs ties the two
// sides together.
//
// Not OSSL, so no master-switch stop: the pin's `iwValidateURL` (15423) makes
// no `OsslCheck()` call and answers with the switch off, the way the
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

// ferroan-binding id=34611 name=IW_VALIDATE_URL rust=iw_validate_url args=s result=int lsl=ValidateURL cfn=ll_iw_validate_url tables=ll

int ll_iw_validate_url(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    return pure_invoke(L, FERROAN_PURE_IW_VALIDATE_URL, args);
}