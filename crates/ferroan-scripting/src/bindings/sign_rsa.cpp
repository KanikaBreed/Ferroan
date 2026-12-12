// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llSignRSA (P4.F1.10, Q344): three string arguments and a string result, the
// base64 of the PKCS#1 v1.5 signature. Phlox at Pin10 7dbaf74dd6 declares it
// at LSLSystemAPI.cs 20749 as `llSignRSA(string data, string privateKeyPem,
// string algorithm)`. The pinned SLua compiler declares the SL order instead -
// builtins.txt 475 `llSignRSA(private_key, msg, algorithm)` - and every
// argument of both is a string, so the two orders compile to the same call and
// the trampoline reads them in the Phlox order D124 makes the reference;
// docs/found/Q344.md records the difference and the measurement behind it.
//
// The body does not throw: the pin catches every exception and answers `""`, so
// an unknown algorithm, a PEM `ImportFromPem` refuses and a signature that will
// not base64-decode all come back as an ordinary result and the script goes on.
// The Rust body is crate::functions::sign_rsa; the pin's line is cited there.
// The entry goes on the SLua `ll` table through the generated `register_pure`,
// which the marker below names; no other table declares it.
//
// A fragment of the shim's one translation unit, not a standalone source:
// the generated ferroan_bindings.inc includes it at the register_pure site
// in executor.cpp, where FerroanPureArgs, pure_string and pure_invoke are
// already defined and the FERROAN_PURE_* enum sits above. build.rs scans this
// directory and generates the enum, the registration and the Rust dispatch
// from the marker below, so no shared file lists this binding. The row that
// adds one edits no shared listing on that side; its Rust body still goes
// into the `mod` declaration and the `pub(crate) use` list of
// src/functions/mod.rs, the one shared file a row edits.

// ferroan-binding id=15 name=SIGN_RSA rust=sign_rsa args=sss result=str lsl=SignRSA cfn=ll_sign_rsa tables=ll

int ll_sign_rsa(lua_State *L) {
    FerroanPureArgs args{};
    size_t data_len = 0;
    args.str[0] = pure_string(L, 1, &data_len);
    args.str_len[0] = data_len;
    size_t key_len = 0;
    args.str[1] = pure_string(L, 2, &key_len);
    args.str_len[1] = key_len;
    size_t algorithm_len = 0;
    args.str[2] = pure_string(L, 3, &algorithm_len);
    args.str_len[2] = algorithm_len;
    args.str_count = 3;
    return pure_invoke(L, FERROAN_PURE_SIGN_RSA, args);
}