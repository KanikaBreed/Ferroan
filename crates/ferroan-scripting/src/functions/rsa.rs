// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The two RSA functions of P4.F1.10 follow llSignRSA (20749-20772) and
// llVerifyRSA (20775-20799). The C# source is not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The two RSA functions of P4.F1.10 (Q344).
//!
//! Each follows its Phlox body in `LSLSystemAPI.cs` at the pin in
//! [REFERENCES.md](../../../../docs/REFERENCES.md). The closing evidence is the
//! pin's own output through `tools/script-oracle` and not a Ferroan round trip:
//! `fixtures/script-oracle/rsa-colour.txt` carries the signatures .NET produced
//! over a fixed test key, and `crates/ferroan-scripting/tests/rsa_colour.rs`
//! replays every case through the engine and compares it byte for byte.
//!
//! Both bodies are a `try` whose catch logs and answers the type's zero, so
//! every failure the pin has — an algorithm its switch does not name, a PEM
//! `ImportFromPem` refuses, a signature that will not base64-decode, a hash the
//! runtime does not know — answers `""` and `0` and the script goes on. The one
//! path that answers without throwing is an algorithm the switch does not name,
//! which returns before the key is read.
//!
//! # Bounds
//!
//! The three or four string arguments arrive through `pure_string`'s cap
//! (`FERROAN_EXECUTOR_CHUNK_BYTES`, 1 MiB, `ferroan_executor.h` 28), the
//! base64 decode below produces at most three quarters of what it was given,
//! and a signature the key produces is the size of the key's modulus. Bytes are
//! not the only quantity worth bounding here, though. The exponentiation the
//! `rsa` crate runs is superlinear in the modulus, so an argument inside that
//! 1 MiB cap can name a multi-megabit key whose signature takes longer than the
//! script thread has — and one script thread serves every script in the region,
//! so the engine's quanta cannot interrupt it either. `RSA_KEY_MAX_BYTES`
//! refuses a key argument past 8,192 bytes before anything parses it, on
//! `script.rsa-key-bytes`, and answers the type's zero, which is what the pin's
//! own catch answers for a PEM it refuses: the pin caps nothing, and a refusal
//! that stopped the script would answer differently from the one it replaces.
//! The number is measured, not recalled — a 2,048-bit PKCS#8 PEM is 1,707 bytes
//! and a 4,096-bit one 3,271, both on .NET 10.0.15 — so the cap admits every
//! key size in use with room for a wider encoder's line breaks. The row is in
//! `docs/LIMITS.md` and the measurement in `docs/found/Q344.md`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroan_diag::{Kind, SCRIPT_RSA_KEY_BYTES, refuse};
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey};
use rsa::pkcs1v15::Pkcs1v15Sign;
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

/// The five algorithm names the two switches name between them. `SHA224` is in
/// `llVerifyRSA`'s switch only (20786), and the runtime then throws on it, so
/// it carries no digest and no padding here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Algorithm {
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

/// The names either switch accepts, in the order the two switches list them.
///
/// The pin upper-cases the argument with the culture-sensitive `String.ToUpper`
/// (20754, 20780) and this compares ASCII case-insensitively. The two agree on
/// every input: no name either switch accepts contains a letter whose simple
/// upper-case form is not itself, and no other input matches either way, which
/// `docs/found/Q344.md` records as a measurement rather than an assumption.
fn lookup_algorithm(name: &[u8]) -> Option<Algorithm> {
    if name.eq_ignore_ascii_case(b"SHA1") {
        return Some(Algorithm::Sha1);
    }
    if name.eq_ignore_ascii_case(b"SHA224") {
        return Some(Algorithm::Sha224);
    }
    if name.eq_ignore_ascii_case(b"SHA256") {
        return Some(Algorithm::Sha256);
    }
    if name.eq_ignore_ascii_case(b"SHA384") {
        return Some(Algorithm::Sha384);
    }
    if name.eq_ignore_ascii_case(b"SHA512") {
        return Some(Algorithm::Sha512);
    }
    None
}

/// `llSignRSA`'s switch (20754-20761): four names and no `SHA224`, so an
/// argument of `SHA224` reaches the `default` arm and answers `""` before the
/// key is read.
fn sign_algorithm(name: &[u8]) -> Option<Algorithm> {
    let algorithm = lookup_algorithm(name)?;
    match algorithm {
        Algorithm::Sha1 | Algorithm::Sha256 | Algorithm::Sha384 | Algorithm::Sha512 => {
            Some(algorithm)
        }
        Algorithm::Sha224 => None,
    }
}

/// `llVerifyRSA`'s switch (20780-20788): the same four plus `SHA224`.
fn verify_algorithm(name: &[u8]) -> Option<Algorithm> {
    lookup_algorithm(name)
}

/// One digest over `data`. `Digest` has associated functions that return
/// `Self`, so it is not dyn compatible and the four digests cannot share a
/// boxed trait object; the generic call is the same code four times.
fn hash_with<D: Digest>(data: &[u8]) -> Vec<u8> {
    let mut hasher = D::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

/// The digest of `data` for one algorithm, or `None` for `SHA224`, which the
/// pin's runtime does not have.
fn digest_of(data: &[u8], algorithm: Algorithm) -> Option<Vec<u8>> {
    match algorithm {
        Algorithm::Sha1 => Some(hash_with::<Sha1>(data)),
        Algorithm::Sha224 => None,
        Algorithm::Sha256 => Some(hash_with::<Sha256>(data)),
        Algorithm::Sha384 => Some(hash_with::<Sha384>(data)),
        Algorithm::Sha512 => Some(hash_with::<Sha512>(data)),
    }
}

/// The PKCS#1 v1.5 padding for one algorithm. `Pkcs1v15Sign::new` derives the
/// DigestInfo prefix from the digest's own OID rather than from bytes written
/// here by hand, which is what the `oid` feature of `sha1` and `sha2` is for.
fn padding_of(algorithm: Algorithm) -> Option<Pkcs1v15Sign> {
    match algorithm {
        Algorithm::Sha1 => Some(Pkcs1v15Sign::new::<Sha1>()),
        Algorithm::Sha224 => None,
        Algorithm::Sha256 => Some(Pkcs1v15Sign::new::<Sha256>()),
        Algorithm::Sha384 => Some(Pkcs1v15Sign::new::<Sha384>()),
        Algorithm::Sha512 => Some(Pkcs1v15Sign::new::<Sha512>()),
    }
}

/// What `RSA.ImportFromPem` (20763, 20790) answers, as two functions and not one
/// enum: a private label gives a key with its public half, a public label gives
/// a public key only, and a PEM the runtime cannot read throws — which the
/// caller's catch turns into `""` or `0`. The four labels are the ones .NET's
/// `ImportFromPem` reads; an encrypted PKCS#8 is not among them and answers
/// `None`, as the pin's does.
///
/// The two are separate because `RsaPrivateKey` is 344 bytes here and
/// `RsaPublicKey` 96, and an enum holding both is 344 on every call whether the
/// key it carries is private or public. `clippy::large_enum_variant` is right
/// about that, and the fix is not to box a field but to stop carrying both.
fn import_private(pem: &[u8]) -> Option<RsaPrivateKey> {
    // A PEM is ASCII by construction; the bytes are not decoded here, so a
    // non-UTF-8 argument cannot be a PEM and answers `None` either way.
    let text = std::str::from_utf8(pem).ok()?;
    RsaPrivateKey::from_pkcs8_pem(text)
        .ok()
        .or_else(|| RsaPrivateKey::from_pkcs1_pem(text).ok())
}

/// The public half of what `ImportFromPem` read. `llVerifyRSA` imports the same
/// argument as `llSignRSA` does, so a private PEM verifies as well as signs;
/// the pin's `VerifyData` reads the imported key's public parameters either way.
/// The four labels are tried in the order `import_private` and then the two
/// public ones, which is the order the single import above tried them in.
fn import_public(pem: &[u8]) -> Option<RsaPublicKey> {
    if let Some(key) = import_private(pem) {
        return Some(key.to_public_key());
    }
    let text = std::str::from_utf8(pem).ok()?;
    RsaPublicKey::from_public_key_pem(text)
        .ok()
        .or_else(|| RsaPublicKey::from_pkcs1_pem(text).ok())
}

/// `Convert.FromBase64String` (20792). The pin's decoder skips a space, a tab
/// and the two line breaks wherever they sit and throws on everything else, an
/// incomplete group included; the four it skips and the two it refuses (a
/// vertical tab and a non-breaking space) are measured in `docs/found/Q344.md`.
/// The result is at most three quarters of the input, which `pure_string` has
/// already capped at 1 MiB.
fn decode_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut stripped = Vec::with_capacity(text.len());
    for &byte in text {
        if !matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
            stripped.push(byte);
        }
    }
    STANDARD.decode(&stripped).ok()
}

/// The largest key PEM this port reads, in bytes. See the module's Bounds
/// section for why a byte bound is the bound that matters here, and
/// `docs/LIMITS.md` for the row.
const RSA_KEY_MAX_BYTES: usize = 8192;

/// False when `pem` is past [`RSA_KEY_MAX_BYTES`], reporting the bound hit.
/// Checked before anything parses the key: the parse is linear in its length
/// and the exponentiation after it is not.
fn key_within_bound(pem: &[u8]) -> bool {
    if pem.len() > RSA_KEY_MAX_BYTES {
        refuse(
            SCRIPT_RSA_KEY_BYTES,
            Kind::Hard,
            RSA_KEY_MAX_BYTES as u64,
            pem.len() as u64,
            "script.rsa",
        );
        return false;
    }
    true
}

/// `llSignRSA` (LSLSystemAPI.cs 20749-20772): the base64 of the PKCS#1 v1.5
/// signature over `data` with the key the PEM names, or the empty string for
/// every answer the pin's catch gives. `data` is the argument's UTF-8 bytes,
/// which is what `Encoding.UTF8.GetBytes` (20764) produces from the same LSL
/// string the shim handed over.
pub fn sign_rsa(data: &[u8], private_key_pem: &[u8], algorithm: &[u8]) -> Vec<u8> {
    let Some(alg) = sign_algorithm(algorithm) else {
        return Vec::new();
    };
    if !key_within_bound(private_key_pem) {
        return Vec::new();
    }
    let Some(key) = import_private(private_key_pem) else {
        return Vec::new();
    };
    let Some(hashed) = digest_of(data, alg) else {
        return Vec::new();
    };
    let Some(padding) = padding_of(alg) else {
        return Vec::new();
    };
    match key.sign(padding, &hashed) {
        Ok(signature) => STANDARD.encode(signature).into_bytes(),
        Err(_) => Vec::new(),
    }
}

/// `llVerifyRSA` (LSLSystemAPI.cs 20775-20799): 1 when the pin's `VerifyData`
/// answers true, and 0 for a false answer and for every exception its catch
/// swallows — an algorithm the switch does not name, `SHA224`, a PEM it refuses,
/// a signature that will not base64-decode, or a signature the key rejects.
/// The script goes on after any of them.
pub fn verify_rsa(data: &[u8], signature: &[u8], public_key_pem: &[u8], algorithm: &[u8]) -> i32 {
    let Some(alg) = verify_algorithm(algorithm) else {
        return 0;
    };
    if !key_within_bound(public_key_pem) {
        return 0;
    }
    let Some(hashed) = digest_of(data, alg) else {
        return 0;
    };
    let Some(padding) = padding_of(alg) else {
        return 0;
    };
    let Some(decoded) = decode_base64(signature) else {
        return 0;
    };
    let Some(key) = import_public(public_key_pem) else {
        return 0;
    };
    match key.verify(padding, &hashed, &decoded) {
        Ok(()) => 1,
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bound refuses a key past `RSA_KEY_MAX_BYTES`, and the refusal is
    /// visible: `ferroan_diag::metrics` counts every hit by id, so the test
    /// asserts the counter for this id appears and that the answer is the type's
    /// zero, which is what the pin's catch answers for a PEM it refuses. Without
    /// the bound the counter never appears, so the assertion cannot pass by
    /// accident. The body is base64 that is not a key, so the answer would be
    /// the zero with or without the bound; the counter is what tells them apart.
    #[test]
    fn a_key_past_the_bound_is_refused_and_reported() {
        let before = ferroan_diag::metrics();
        assert!(
            !before.contains("script.rsa-key-bytes"),
            "the counter is process-global and another test raised it"
        );
        let over = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            "A".repeat(RSA_KEY_MAX_BYTES)
        );
        assert!(over.len() > RSA_KEY_MAX_BYTES, "the trip case is not over");
        assert!(sign_rsa(b"data", over.as_bytes(), b"SHA256").is_empty());
        assert_eq!(verify_rsa(b"data", b"", over.as_bytes(), b"SHA256"), 0);
        let after = ferroan_diag::metrics();
        assert!(
            after.contains("limit=\"script.rsa-key-bytes\""),
            "the bound reported nothing: {after}"
        );
        // Just inside the cap the bound does not fire, so the counter does not
        // climb again for the same call: one over-cap key, one hit.
        let under = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            "A".repeat(RSA_KEY_MAX_BYTES - 256)
        );
        assert!(under.len() <= RSA_KEY_MAX_BYTES, "the control is over");
        assert!(sign_rsa(b"data", under.as_bytes(), b"SHA256").is_empty());
        let hits = |text: &str| -> Option<u64> {
            text.lines()
                .find(|l| l.starts_with("ferroan_limit_hits_total{limit=\"script.rsa-key-bytes\""))
                .and_then(|l| l.rsplit(' ').next()?.parse().ok())
        };
        assert_eq!(hits(&after), hits(&ferroan_diag::metrics()));
    }

    // The byte-exact comparison against the pin is the recording replay in
    // `crates/ferroan-scripting/tests/rsa_colour.rs`, which needs the engine
    // and the fixture PEM the recording names. These are the unit facts that
    // need neither: every one of them is a path the pin answers without a key,
    // and each would go red on a wrong implementation.

    /// A PEM the runtime cannot read imports nowhere, whatever its bytes: the
    /// four labels are tried and all four refuse.
    #[test]
    fn a_pem_the_runtime_cannot_read_imports_nowhere() {
        for pem in [
            &b""[..],
            &b"not a pem"[..],
            &b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n"[..],
            &b"\xff\xfe\xfd"[..],
        ] {
            assert!(import_private(pem).is_none(), "{pem:?}");
            assert!(import_public(pem).is_none(), "{pem:?}");
        }
    }

    /// `SHA224` verifies nowhere: `llSignRSA`'s switch does not name it, and
    /// `llVerifyRSA`'s does but the runtime throws on the name it built, so
    /// there is no digest and no padding for it on either side.
    #[test]
    fn sha224_is_refused_by_both_sides() {
        assert_eq!(sign_algorithm(b"SHA224"), None);
        assert_eq!(verify_algorithm(b"SHA224"), Some(Algorithm::Sha224));
        assert_eq!(digest_of(b"data", Algorithm::Sha224), None);
        assert_eq!(padding_of(Algorithm::Sha224), None);
        assert_eq!(verify_rsa(b"data", b"", b"", b"SHA224"), 0);
        assert!(sign_rsa(b"data", b"", b"SHA224").is_empty());
    }

    /// The switch is case-insensitive on the ASCII name and nothing else
    /// matches, which is what the pin's `ToUpper` plus `default` arm does.
    #[test]
    fn the_switch_takes_case_and_nothing_else() {
        for spelling in [b"SHA256".as_slice(), b"sha256", b"Sha256", b"sHa256"] {
            assert_eq!(
                sign_algorithm(spelling),
                Some(Algorithm::Sha256),
                "{spelling:?}"
            );
        }
        for spelling in [
            b"SHA2244".as_slice(),
            b"SHA-256",
            b"",
            b"SHA3",
            b"md5",
            b"SHA256 ",
        ] {
            assert_eq!(sign_algorithm(spelling), None, "{spelling:?}");
        }
        assert_eq!(sign_algorithm(b"SHA1"), Some(Algorithm::Sha1));
        assert_eq!(sign_algorithm(b"SHA384"), Some(Algorithm::Sha384));
        assert_eq!(sign_algorithm(b"SHA512"), Some(Algorithm::Sha512));
        // An algorithm the sign switch does not name answers `""` before the
        // key is read, so a valid key changes nothing here.
        assert!(sign_rsa(b"data", b"not a pem", b"MD5").is_empty());
    }

    /// The base64 decoder skips the four characters the pin's skips and refuses
    /// every other whitespace, and an incomplete group throws on both sides.
    ///
    /// The six refusals are measured, not recalled: `Convert.FromBase64String`
    /// on .NET 10.0.15 accepts a space, a tab, an LF and a CR at the tail, the
    /// middle or the head of `YWJj` and throws a `FormatException` on a
    /// vertical tab, a form feed, a NBSP, an em space, a NEL and a line
    /// separator in all three positions (`docs/found/Q344.md`). A decoder that
    /// skipped "ASCII whitespace" instead would take the form feed, which is
    /// Rust's `u8::is_ascii_whitespace` and not the pin's set.
    #[test]
    fn base64_matches_what_the_pin_accepts() {
        assert_eq!(decode_base64(b"YWJj").as_deref(), Some(&b"abc"[..]));
        assert_eq!(decode_base64(b"YWJj\n").as_deref(), Some(&b"abc"[..]));
        assert_eq!(decode_base64(b"YW Jj").as_deref(), Some(&b"abc"[..]));
        assert_eq!(decode_base64(b"YWJj\r\n").as_deref(), Some(&b"abc"[..]));
        assert_eq!(decode_base64(b" YWJj\t").as_deref(), Some(&b"abc"[..]));
        assert_eq!(decode_base64(b"").as_deref(), Some(&[][..]));
        assert!(decode_base64(b"!!!").is_none());
        assert!(decode_base64(b"YQ").is_none());
        for refused in [
            b"YWJj\x0b".as_slice(),
            b"YW\x0bJj",
            b"\x0bYWJj",
            b"YWJj\x0c",
            b"YW\x0cJj",
            b"\x0cYWJj",
            "YWJj\u{a0}".as_bytes(),
            "YW\u{2000}Jj".as_bytes(),
            "\u{a0}YWJj".as_bytes(),
            "\u{2000}YWJj".as_bytes(),
            "\u{85}YWJj".as_bytes(),
            "\u{2028}YWJj".as_bytes(),
        ] {
            assert!(decode_base64(refused).is_none(), "{refused:?}");
        }
    }

    /// A bad signature, a bad PEM or a bad algorithm each answer 0 and the
    /// script goes on; none of them needs a key, which is why the pin's catch
    /// can swallow all three the same way.
    #[test]
    fn every_refusal_answers_zero_and_an_empty_signature() {
        assert_eq!(verify_rsa(b"data", b"!!!", b"", b"SHA256"), 0);
        assert_eq!(verify_rsa(b"data", b"YWJj", b"not a pem", b"SHA256"), 0);
        assert_eq!(verify_rsa(b"data", b"YWJj", b"", b"NOPE"), 0);
        assert!(sign_rsa(b"data", b"not a pem", b"SHA256").is_empty());
        assert!(sign_rsa(b"data", b"", b"SHA1").is_empty());
    }
}
