// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osAESDecryptFrom (P4.F1.15, Q353): a secret, an encrypted text and the
// fixed IV string it was encrypted under, and an answer that is the
// plaintext, the pin's ShoutError shout or one of the uncapped decryptor's
// .NET kills. The Rust body is crate::functions::ossl_aes_decrypt_from_entry,
// which maps the ported body onto the outcome and the marker's
// `result=outcome` lets it carry its own texts; the pin's lines are cited
// there. The entry lives on the `ossl` table under its full name: the
// patched compiler imports `ossl.osAESDecryptFrom` (D167's OSSL routing,
// `slua-patch/ossl-builtins.txt`), and each populate site calls
// `register_pure(L, "ossl")` after `register_ossl`, whose placeholder the
// entry replaces before any script runs. The four entries take Q353's id
// block, 35300-35303.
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

// ferroan-binding id=35303 name=OSSL_AES_DECRYPT_FROM rust=ossl_aes_decrypt_from_entry args=sss result=outcome lsl=osAESDecryptFrom cfn=os_aes_decrypt_from tables=ossl

int os_aes_decrypt_from(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t text_len = 0;
    args.str[1] = pure_string(L, 2, &text_len);
    args.str_len[1] = text_len;
    size_t iv_len = 0;
    args.str[2] = pure_string(L, 3, &iv_len);
    args.str_len[2] = iv_len;
    args.str_count = 3;
    return pure_invoke(L, FERROAN_PURE_OSSL_AES_DECRYPT_FROM, args);
}