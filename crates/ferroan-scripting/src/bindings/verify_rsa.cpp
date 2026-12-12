// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// llVerifyRSA (P4.F1.10, Q344): four string arguments and an integer result.
// Phlox at Pin10 7dbaf74dd6 declares it at LSLSystemAPI.cs 20775 as
// `llVerifyRSA(string data, string signature, string publicKeyPem, string
// algorithm)`. The pinned SLua compiler declares the SL order instead -
// builtins.txt 520 `llVerifyRSA(public_key, msg, signature, algorithm)` - and
// every argument of both is a string, so the two orders compile to the same
// call and the trampoline reads them in the Phlox order D124 makes the
// reference; docs/found/Q344.md records the difference.
//
// **This is the binding that needs the argument block's fourth string slot.**
// Every other pure function takes at most three strings, and Q432b's generator
// bounds `args` at `MAX_STR_ARGS` for that reason; `llVerifyRSA` is the first
// entry in the engine to take four, so this row raises that bound and the two
// `FerroanPureArgs` mirrors in executor.cpp and executor.rs with it, and the
// generated dispatch's `checked(4, 0)` arm is what reads the fourth slot. The
// four arguments are four strings and no integer, so `args=ssss` and the block
// carries no integer at all for this id.
//
// The body does not throw: the pin catches every exception and answers `0`, so
// an unknown algorithm, a PEM the runtime refuses and a signature that will not
// decode all come back as an ordinary result and the script goes on. The Rust
// body is crate::functions::verify_rsa; the pin's line is cited there. The
// entry goes on the SLua `ll` table through the generated `register_pure`,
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

// ferroan-binding id=16 name=VERIFY_RSA rust=verify_rsa args=ssss result=int lsl=VerifyRSA cfn=ll_verify_rsa tables=ll

int ll_verify_rsa(lua_State *L) {
    FerroanPureArgs args{};
    size_t data_len = 0;
    args.str[0] = pure_string(L, 1, &data_len);
    args.str_len[0] = data_len;
    size_t signature_len = 0;
    args.str[1] = pure_string(L, 2, &signature_len);
    args.str_len[1] = signature_len;
    size_t key_len = 0;
    args.str[2] = pure_string(L, 3, &key_len);
    args.str_len[2] = key_len;
    size_t algorithm_len = 0;
    args.str[3] = pure_string(L, 4, &algorithm_len);
    args.str_len[3] = algorithm_len;
    args.str_count = 4;
    return pure_invoke(L, FERROAN_PURE_VERIFY_RSA, args);
}