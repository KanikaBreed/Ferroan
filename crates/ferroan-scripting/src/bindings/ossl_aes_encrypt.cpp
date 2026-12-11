// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// osAESEncrypt (P4.F1.15, Q353): a secret and a plaintext, and an answer
// that is the ciphertext text, the pin's ShoutError shout or a
// TerminateWithError kill. The Rust body is
// crate::functions::ossl_aes_encrypt_entry, which maps the ported body onto
// the outcome and the marker's `result=outcome` lets it carry its own
// texts; the pin's lines are cited there. The entry lives on the `ossl`
// table under its full name: the patched compiler imports
// `ossl.osAESEncrypt` (D167's OSSL routing, `slua-patch/ossl-builtins.txt`),
// and each populate site calls `register_pure(L, "ossl")` after
// `register_ossl`, whose placeholder the entry replaces before any script
// runs. The four entries take Q353's id block, 35300-35303.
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

// ferroan-binding id=35300 name=OSSL_AES_ENCRYPT rust=ossl_aes_encrypt_entry args=ss result=outcome lsl=osAESEncrypt cfn=os_aes_encrypt tables=ossl

int os_aes_encrypt(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t plain_len = 0;
    args.str[1] = pure_string(L, 2, &plain_len);
    args.str_len[1] = plain_len;
    args.str_count = 2;
    return pure_invoke(L, FERROAN_PURE_OSSL_AES_ENCRYPT, args);
}